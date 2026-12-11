use super::*;
use std::collections::HashSet;

#[test]
fn all_tool_schemas_are_valid_and_unique() {
    let tools = all();
    assert_eq!(tools.len(), 56); // round 5 removed: lyrics, alarm song, playback speed, split routing, wiki, QR, network test, noise meter, login codes, price watch, email read, inbox triage
    let mut names = HashSet::new();
    for tool in tools {
        let spec = tool.spec();
        let name = spec.get("name").and_then(Value::as_str).expect("tool name");
        assert!(!name.is_empty());
        assert!(names.insert(name.to_string()), "duplicate tool name {name}");

        let desc = spec
            .get("description")
            .and_then(Value::as_str)
            .expect("tool description");
        assert!(!desc.is_empty(), "empty description for {name}");

        let schema = spec.get("input_schema").expect("input_schema");
        assert_eq!(
            schema.get("type").and_then(Value::as_str),
            Some("object"),
            "{name} schema type"
        );
        assert!(
            schema.get("properties").is_some_and(Value::is_object),
            "{name} properties"
        );
        assert!(
            schema.get("required").is_some_and(Value::is_array),
            "{name} required"
        );
    }
}

#[tokio::test]
async fn tools_end_to_end_and_system_context() {
    let dir = std::env::temp_dir().join(format!("homepod-tools-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::env::set_var("HOMEPOD_DATA", &dir);

    let bus = Bus::new();
    let cfg = Arc::new(Config::default());
    let ctx = ToolCtx { bus, config: cfg };
    let tools = all();
    let find = |name: &str| {
        tools
            .iter()
            .find(|t| t.spec()["name"] == name)
            .unwrap_or_else(|| panic!("missing tool {name}"))
            .clone()
    };

    // Memory tool
    let mem = find("memory");
    let res = mem
        .call(
            ctx.clone(),
            serde_json::json!({"action": "remember", "text": "Gate code is 4812"}),
        )
        .await
        .unwrap();
    assert!(res.contains("Gate code is 4812"));

    // Timer tool
    let timer = find("timer_alarm_reminder");
    let res = timer
        .call(
            ctx.clone(),
            serde_json::json!({"action": "set_timer", "duration_seconds": 120, "label": "Pasta"}),
        )
        .await
        .unwrap();
    assert!(res.contains("120s"));

    // Translator mode + caption
    let mode = find("translator_mode");
    let res = mode
        .call(ctx.clone(), serde_json::json!({"mode": "translator", "source_lang": "Czech", "target_lang": "English"}))
        .await
        .unwrap();
    assert!(res.contains("Live translator enabled"));

    let cap = find("show_caption");
    let res = cap
        .call(
            ctx.clone(),
            serde_json::json!({"original": "Ahoj", "translated": "Hello"}),
        )
        .await
        .unwrap();
    assert!(res.contains("Caption displayed"));

    // Shopping list & voice notes
    let shop = find("shopping_list");
    let res = shop
        .call(
            ctx.clone(),
            serde_json::json!({"action": "add", "item": "Oat milk"}),
        )
        .await
        .unwrap();
    assert!(res.contains("Oat milk"));

    let notes = find("voice_notes");
    let res = notes
        .call(
            ctx.clone(),
            serde_json::json!({"action": "add", "text": "Buy coffee beans"}),
        )
        .await
        .unwrap();
    assert!(res.contains("Buy coffee beans"));

    // Unit conversion tool
    let conv = find("convert_units");
    let res = conv
        .call(
            ctx.clone(),
            serde_json::json!({"value": 100.0, "from": "c", "to": "f"}),
        )
        .await
        .unwrap();
    assert!(res.contains("212.00 °F"));

    // System status tool
    let sys_stat = find("system_status");
    let res = sys_stat
        .call(ctx.clone(), serde_json::json!({}))
        .await
        .unwrap();
    assert!(!res.is_empty());

    // System context includes memory fact, active translator mode, and recipe ingredients
    services::state_or_init(&ctx)
        .recipe
        .open_recipe(crate::bus::Recipe {
            title: "Pancakes".into(),
            source: "test".into(),
            image_url: String::new(),
            servings: "4".into(),
            total_time: "15m".into(),
            ingredients: vec!["200g flour".into(), "2 eggs".into()],
            steps: vec![crate::bus::RecipeStep {
                text: "Mix batter".into(),
                timer_s: None,
            }],
        });
    let sys = system_context(&ctx).await;
    assert!(sys.contains("Gate code is 4812"));
    assert!(sys.contains("LIVE TRANSLATOR"));
    assert!(sys.contains("200g flour"));
    assert!(sys.contains("2 eggs"));

    let _ = std::fs::remove_dir_all(&dir);
}
