//! Tests of `recipe`.

use super::page::MAX_STRIPPED_BYTES;
use super::*;
use crate::services::ServiceState;

#[test]
fn html_stripper_removes_scripts_styles_and_caps_12kb() {
    let html = format!(
        "<html><head><style>body{{color:red}}</style><script>alert('ads');</script></head>\
         <body><!-- comment --><h1>Pasta &amp; Sauce</h1><p>{}</p></body></html>",
        "word ".repeat(4000)
    );
    let out = strip_html(&html);
    assert!(!out.contains("alert"));
    assert!(!out.contains("color:red"));
    assert!(!out.contains("comment"));
    assert!(out.starts_with("Pasta & Sauce"));
    assert!(out.len() <= MAX_STRIPPED_BYTES);
}

#[test]
fn extracts_og_image_and_fallback_img_resolved_against_base() {
    let html_og = r#"<html><head>
        <meta property="og:image" content="/images/pasta.jpg?w=800&amp;q=80">
    </head><body><img src="/tiny.png" width="16" height="16"></body></html>"#;
    assert_eq!(
        extract_recipe_image_url(html_og, "https://cooking.example.com/recipes/pasta"),
        "https://cooking.example.com/images/pasta.jpg?w=800&q=80"
    );

    let html_img = r#"<html><body>
        <img src="/logo.png" width="32" height="32">
        <img src="../photos/soup.webp" width="600" height="400">
    </body></html>"#;
    assert_eq!(
        extract_recipe_image_url(html_img, "https://example.com/posts/soup/index.html"),
        "https://example.com/posts/photos/soup.webp"
    );
}

#[test]
fn scales_integers_decimals_fractions_unicode_and_ranges() {
    assert_eq!(
        scale_quantities_in_text("200g flour", 1.5, false),
        "300g flour"
    );
    assert_eq!(
        scale_quantities_in_text("1/2 cup sugar", 2.0, false),
        "1 cup sugar"
    );
    assert_eq!(
        scale_quantities_in_text("1 1/2 tsp salt", 2.0, false),
        "3 tsp salt"
    );
    assert_eq!(
        scale_quantities_in_text("½ cup milk", 0.5, false),
        "1/4 cup milk"
    );
    assert_eq!(
        scale_quantities_in_text("2-3 cloves garlic", 2.0, false),
        "4-6 cloves garlic"
    );
    assert_eq!(
        scale_quantities_in_text("1.5 kg potatoes", 2.0, false),
        "3 kg potatoes"
    );

    // Steps preserve temperatures and cooking durations
    assert_eq!(
        scale_quantities_in_text(
            "Bake at 180°C for 25 minutes, then add 200g cheese and 1/2 cup cream.",
            2.0,
            true
        ),
        "Bake at 180°C for 25 minutes, then add 400g cheese and 1 cup cream."
    );
}

#[test]
fn toggles_recipe_units_between_metric_and_imperial() {
    assert_eq!(
        convert_units_in_text("283 g flour, 240 ml milk, bake at 180°C", true),
        "10 oz flour, 1 cup milk, bake at 356°F"
    );
    assert_eq!(
        convert_units_in_text("10 oz flour, 1 cup milk, bake at 356°F", false),
        "283 g flour, 240 ml milk, bake at 180°C"
    );
    // Does not corrupt words starting with 'g' like garlic
    assert_eq!(
        convert_units_in_text("2 green onions and 3 garlic cloves", true),
        "2 green onions and 3 garlic cloves"
    );
}

#[test]
fn parses_fenced_recipe_json() {
    let raw = "```json\n{\
        \"title\": \"Garlic Pasta\",\
        \"source\": \"example.com\",\
        \"image_url\": \"\",\
        \"servings\": \"2\",\
        \"total_time\": \"20 min\",\
        \"ingredients\": [\"200g spaghetti\", \"3 cloves garlic\"],\
        \"steps\": [{\"text\": \"Boil pasta\", \"timer_s\": 480}]\
    }\n```";
    let r = parse_recipe_json(raw).unwrap();
    assert_eq!(r.title, "Garlic Pasta");
    assert_eq!(r.steps[0].timer_s, Some(480));
}

#[tokio::test]
async fn goto_step_and_saved_recipes_and_scale_units() {
    let dir = std::env::temp_dir().join(format!("homepod-recipe-step-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let bus = Bus::new();
    let cfg = Arc::new(Config::default());
    let st = ServiceState::new_for_test(bus, cfg, dir.clone());
    st.recipe.set_for_test(Recipe {
        title: "Tea".into(),
        source: "test".into(),
        image_url: String::new(),
        servings: "1 serving".into(),
        total_time: "5 min".into(),
        ingredients: vec!["240 ml water".into(), "1 tsp honey".into()],
        steps: vec![
            crate::bus::RecipeStep {
                text: "Boil 240 ml water".into(),
                timer_s: None,
            },
            crate::bus::RecipeStep {
                text: "Steep tea".into(),
                timer_s: Some(180),
            },
        ],
    });

    let msg = goto_step(&st, 1).unwrap();
    assert!(msg.contains("180-second timer"));
    let (timers, _, _) = st.timers.list_all();
    assert_eq!(timers.len(), 1);
    assert_eq!(timers[0].total_s, 180);

    let scaled = scale_current_recipe(&st, 2.0).unwrap();
    assert_eq!(scaled.ingredients[0], "480 ml water");
    assert_eq!(scaled.servings, "2 servings");

    let (toggled, to_imp) = toggle_recipe_units(&st).unwrap();
    assert!(to_imp);
    assert_eq!(toggled.ingredients[0], "2 cups water");

    st.recipe.save_current_recipe().unwrap();
    assert_eq!(st.recipe.list_saved_recipes().len(), 1);
    st.recipe.close();
    assert!(st.recipe.current().is_none());
    let reopened = st.recipe.open_saved_recipe("tea").unwrap();
    assert_eq!(reopened.title, "Tea");
    assert!(st.recipe.delete_saved_recipe("1").unwrap());
    assert!(st.recipe.list_saved_recipes().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}
