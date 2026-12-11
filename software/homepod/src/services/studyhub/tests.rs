//! Tests of `studyhub`.

use super::*;
use crate::bus::{Command, Event};
use crate::config::Config;
use crate::services::lectures::{self, BundleMaterial};
use crate::services::schooltypes::{ClassContext, ExamBundle, NoteBrief};
use crate::services::ServiceState;
use std::time::Duration;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("homepod-hub-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn fixed(answer: &'static str) -> LlmFn {
    Arc::new(move |_s, _u| {
        Box::pin(async move {
            Ok::<_, anyhow::Error>(LlmAnswer {
                text: answer.into(),
                offline: false,
            })
        })
    })
}

async fn wait_for(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    pred: impl Fn(&HubScreen) -> bool,
) -> HubScreen {
    let fut = async {
        loop {
            if let Ok(Event::StudyHub(s)) = events.recv().await {
                if pred(&s) {
                    return s;
                }
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .expect("a matching StudyHub screen")
}

#[test]
fn the_knob_is_captured_only_by_tools_with_a_knob_job() {
    let mut s = HubScreen {
        open: true,
        knob: "pick".into(),
        ..Default::default()
    };
    assert!(captures_knob(&s));
    s.knob = "wpm".into();
    assert!(captures_knob(&s));
    s.knob.clear();
    assert!(!captures_knob(&s));
    s.knob = "pick".into();
    s.open = false;
    assert!(!captures_knob(&s));
}

#[test]
fn the_launcher_lists_the_tools_in_spec_order() {
    let t = tile_list();
    assert_eq!(t.len(), 20);
    let ids: Vec<&str> = t.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(&ids[..4], ["ask", "search", "feynman", "mistakes"]);
    assert_eq!(&ids[16..], ["reference", "algo", "vocab", "rsvp"]);
    assert!(t.iter().all(|x| !x.label.is_empty() && !x.hint.is_empty()));
}

#[test]
fn the_ask_prompt_always_carries_the_class_context() {
    let ctx = ClassContext {
        subject: "Physics".into(),
        live: true,
        transcript: vec![
            "So the current splits at the node".into(),
            "Remember the sign convention".into(),
        ],
        notes: vec!["Kirchhoff: sum of currents is zero".into()],
        exam_topics: vec!["Physics exam 2026-12-14: Kirchhoff, RC circuits".into()],
    };
    let p = assemble_ask_prompt("Why did the sign flip here?", &ctx);
    assert!(p.contains("Why did the sign flip here?"));
    assert!(
        p.contains("So the current splits at the node")
            && p.contains("Remember the sign convention")
    );
    assert!(p.contains("Kirchhoff: sum of currents is zero"));
    assert!(p.contains("RC circuits"));
    assert!(p.contains("Physics"));
    // No context: just the question.
    assert_eq!(
        assemble_ask_prompt("Hi", &ClassContext::default()),
        lectures::ask_prompt("Hi", &ClassContext::default())
    );
}

#[tokio::test]
async fn the_model_gets_the_class_context_through_the_hub() {
    let dir = temp("ctx");
    let st = ServiceState::new_for_test(Bus::new(), Arc::new(Config::default()), dir.clone());
    let seen = Arc::new(Mutex::new(String::new()));
    let seen2 = seen.clone();
    st.hub.set_llm(Some(Arc::new(move |system, user| {
        *seen2.lock().unwrap() = format!("{system}\n---\n{user}");
        Box::pin(async {
            Ok::<_, anyhow::Error>(LlmAnswer {
                text: "{\"answer\":\"ok\"}".into(),
                offline: false,
            })
        })
    })));
    let ctx = ClassContext {
        subject: "Math".into(),
        live: true,
        transcript: vec!["the derivative of sin is cos".into()],
        notes: vec!["Chain rule note".into()],
        exam_topics: vec!["Math exam: integrals".into()],
    };
    let r = st
        .hub
        .ask_answer(&st, "Explain that formula again", &ctx)
        .await
        .unwrap();
    assert_eq!(r.0, "{\"answer\":\"ok\"}");
    let p = seen.lock().unwrap().clone();
    assert!(
        p.contains("Explain that formula again")
            && p.contains("the derivative of sin is cos")
            && p.contains("Chain rule note")
            && p.contains("Math exam: integrals")
    );
    assert!(p.contains("JSON"), "the system prompt asks for JSON");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_typed_question_is_answered_on_screen_and_never_spoken() {
    let dir = temp("silent");
    let bus = Bus::new();
    let mut events = bus.subscribe();
    let mut commands = bus.subscribe_commands();
    let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
    st.hub.set_llm(Some(fixed("{\"answer\":\"Because the loop direction flips the sign.\",\"follow_ups\":[\"Show an example\",\"Why is that?\"]}")));
    st.hub
        .handle(&st, Command::AskDexa("Why did the sign flip?".into()));
    let screen = wait_for(&mut events, |s| {
        s.tool == "ask" && !s.busy && s.blocks.iter().any(|b| b.text.contains("loop direction"))
    })
    .await;
    assert_eq!(screen.chips.len(), 2);
    assert_eq!(screen.chips[0].id, "ask:Show an example");
    // A follow-up chip asks again, still silent.
    st.hub
        .handle(&st, Command::HubChip("ask:Show an example".into()));
    wait_for(&mut events, |s| {
        s.tool == "ask" && !s.busy && s.blocks.iter().any(|b| b.text.contains("loop direction"))
    })
    .await;
    // A word lookup is saved without a sound.
    st.hub
        .handle(&st, Command::AskDexa("was heißt Fernweh".into()));
    wait_for(&mut events, |s| {
        s.tool == "ask" && !s.busy && !s.blocks.is_empty() && s.subtitle.len() > 0
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    while let Ok(c) = commands.try_recv() {
        assert!(
            !matches!(c, Command::Speak(_) | Command::PlayChime),
            "a typed Ask Dexa turn made a sound: {c:?}"
        );
    }
    assert_eq!(st.hub.vocab().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn commands_open_close_and_re_emit_the_screen() {
    let dir = temp("cmds");
    let bus = Bus::new();
    let mut events = bus.subscribe();
    let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
    st.hub.handle(
        &st,
        Command::HubOpen {
            tool: "reference".into(),
            arg: String::new(),
        },
    );
    let s = wait_for(&mut events, |s| s.tool == "reference").await;
    assert!(s.open && !s.blocks.is_empty());
    st.hub.handle(&st, Command::HubChip("sec:trig".into()));
    let s = wait_for(&mut events, |s| {
        s.tool == "reference" && s.blocks.iter().any(|b| b.kind == "formula")
    })
    .await;
    assert!(s.open);
    st.hub.handle(&st, Command::UiReady);
    wait_for(&mut events, |s| s.tool == "reference").await;
    // The drill is driven by the knob and the clock from outside.
    st.hub.handle(
        &st,
        Command::HubOpen {
            tool: "drill".into(),
            arg: String::new(),
        },
    );
    let s = wait_for(&mut events, |s| s.tool == "drill").await;
    assert_eq!((s.knob.as_str(), s.timer_s), ("pick", 120));
    st.hub.handle(&st, Command::HubKnob(1));
    let s = wait_for(&mut events, |s| {
        s.tool == "drill" && s.blocks.iter().any(|b| b.text.starts_with("▶ 2)"))
    })
    .await;
    assert_eq!(s.blocks.len(), 4);
    st.hub.on_second(&st);
    wait_for(&mut events, |s| s.tool == "drill" && s.timer_s == 119).await;
    st.hub.handle(&st, Command::HubClose);
    let s = wait_for(&mut events, |s| !s.open).await;
    assert!(!s.open);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_speed_reader_ticks_by_itself() {
    let dir = temp("rsvp");
    let bus = Bus::new();
    let mut events = bus.subscribe();
    let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
    st.hub.set_llm(Some(fixed("{\"questions\":[{\"q\":\"What is it?\",\"a\":\"text\"},{\"q\":\"Why?\",\"a\":\"because\"}]}")));
    st.hub.handle(
        &st,
        Command::HubOpen {
            tool: "rsvp".into(),
            arg: String::new(),
        },
    );
    st.hub.handle(
        &st,
        Command::HubInput(
            "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu".into(),
        ),
    );
    let first = wait_for(&mut events, |s| {
        s.tool == "rsvp" && s.big_text == "alpha beta gamma"
    })
    .await;
    assert_eq!(
        (first.knob.as_str(), first.score.as_str()),
        ("wpm", "300 WPM")
    );
    st.hub.handle(&st, Command::HubKnob(10));
    wait_for(&mut events, |s| s.tool == "rsvp" && s.score == "500 WPM").await;
    // Four phrases at 500 WPM take about 1.5 s: then the questions come, from the model.
    let q = wait_for(&mut events, |s| {
        s.tool == "rsvp"
            && s.subtitle.starts_with("Question")
            && s.blocks.iter().any(|b| b.text == "What is it?")
    })
    .await;
    assert!(q.input);
    st.hub.handle(&st, Command::HubClose);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_note_chain_flashcards_and_the_exam_material() {
    let dir = temp("chain");
    let st = ServiceState::new_for_test(Bus::new(), Arc::new(Config::default()), dir.clone());
    // Material text of an exam bundle, built by hand.
    let m = BundleMaterial {
        bundle: ExamBundle {
            uid: "u1".into(),
            title: "Physics exam".into(),
            date: "2026-12-14".into(),
            ..Default::default()
        },
        notes: vec![(
            NoteBrief {
                topic: "Kirchhoff".into(),
                date: "2026-12-01".into(),
                ..Default::default()
            },
            "# K\nLoops sum to zero.".into(),
        )],
        exam_hints: vec!["loop rule".into()],
        formulas: vec!["U = R I".into()],
    };
    let t = material_text(&m);
    assert!(t.contains("loop rule") && t.contains("U = R I") && t.contains("Loops sum to zero"));
    let mut store = Store::default();
    assert!(mistakes_material(&store, "").is_empty());
    store.mistakes.push(Mistake {
        subject: "Math".into(),
        category: "sign error".into(),
        problem: "x-3=5".into(),
        ..Default::default()
    });
    assert!(mistakes_material(&store, "Math").contains("sign error"));
    assert!(mistakes_material(&store, "Physics").is_empty());
    let _ = st;
    let _ = std::fs::remove_dir_all(&dir);
    // Mistakes and the balance are reachable for the front page.
    let dir = temp("front");
    let hub = StudyHub::new_in(Bus::new(), &Config::default(), &dir);
    assert!(hub.mistakes_for("").is_empty());
    assert_eq!(hub.balance_minutes().len(), 4);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn persisted_data_survives_a_restart() {
    let dir = temp("persist");
    {
        let bus = Bus::new();
        let mut events = bus.subscribe();
        let st = ServiceState::new_for_test(bus.clone(), Arc::new(Config::default()), dir.clone());
        st.hub.handle(
            &st,
            Command::HubOpen {
                tool: "vocab".into(),
                arg: String::new(),
            },
        );
        st.hub.handle(&st, Command::HubInput("Haus = house".into()));
        wait_for(&mut events, |s| {
            s.tool == "vocab" && s.blocks.iter().any(|b| b.text.contains("Saved"))
        })
        .await;
    }
    let hub = StudyHub::new_in(Bus::new(), &Config::default(), &dir);
    assert_eq!(hub.vocab().len(), 1);
    assert_eq!(hub.vocab()[0].word, "Haus");
    let _ = std::fs::remove_dir_all(&dir);
}
