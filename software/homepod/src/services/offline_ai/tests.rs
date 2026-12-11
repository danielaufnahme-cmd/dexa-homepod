//! Tests of `offline_ai`.

use super::*;
use serde_json::json;
use std::path::Path;

#[test]
fn modes_and_models() {
    assert_eq!(Mode::parse("2B"), Some(Mode::Fast));
    assert_eq!(Mode::parse("smarter"), Some(Mode::Smart));
    assert_eq!(Mode::parse("off"), Some(Mode::Off));
    assert_eq!(Mode::parse("7b"), None);
    assert_eq!(model_for(Mode::Off, "", ""), None);
    assert_eq!(
        model_for(Mode::Fast, "qwen", "").unwrap().key,
        "qwen2.5-1.5b"
    );
    assert_eq!(
        model_for(Mode::Fast, "Gemma", "").unwrap().key,
        "gemma-2-2b"
    );
    assert_eq!(
        model_for(Mode::Smart, "", "llama").unwrap().key,
        "llama-3.2-3b"
    );
    assert_eq!(model_for(Mode::Smart, "", "").unwrap().key, "qwen2.5-3b");
    for m in [QWEN_1_5B, GEMMA_2B, QWEN_3B, LLAMA_3B] {
        assert!(
            m.url.starts_with("https://huggingface.co/")
                && m.url.contains("/resolve/main/")
                && m.url.ends_with(".gguf")
        );
        assert!(m.url.ends_with(m.file));
        assert!(m.file.to_lowercase().contains("q4_k_m"));
    }
}

#[test]
fn size_text_says_about_until_exact() {
    assert_eq!(size_text(1_117_320_736, false), "about 1.1 GB");
    assert_eq!(size_text(1_117_320_736, true), "1.12 GB");
    assert_eq!(size_text(640_000_000, true), "640 MB");
    let ram = ram_estimate_mb(2_104_932_768, 2048);
    assert!((2400..3000).contains(&ram), "{ram}");
}

#[test]
fn idle_timer_unloads_after_the_timeout_only_when_in_use() {
    let mut t = IdleTimer::new(300);
    assert!(!t.should_unload(10_000), "never used: nothing to unload");
    t.used(1_000);
    assert!(!t.should_unload(1_299));
    assert!(t.should_unload(1_300));
    t.used(1_250);
    assert!(!t.should_unload(1_300), "use resets the clock");
    t.stopped();
    assert!(!t.should_unload(999_999));
}

#[test]
fn download_state_machine() {
    let s = Dl::Idle;
    let s = s.start().unwrap();
    assert!(s.start().is_err(), "one download at a time");
    let s = s.progress(10, 100);
    assert_eq!(
        s,
        Dl::Downloading {
            done: 10,
            total: 100
        }
    );
    assert_eq!(s.cancel(), Dl::Idle);
    assert_eq!(s.fail("net"), Dl::Failed("net".into()));
    assert_eq!(s.complete(), Dl::Done);
    // Only a running download changes state.
    assert_eq!(Dl::Done.cancel(), Dl::Done);
    assert_eq!(Dl::Idle.progress(1, 2), Dl::Idle);
    assert!(
        Dl::Failed("x".into()).start().is_ok(),
        "retry after failure"
    );
}

#[test]
fn free_space_and_resume() {
    let gb = 1024 * 1024 * 1024u64;
    assert!(check_free_space(2 * gb, 0, 3 * gb).is_ok());
    assert!(
        check_free_space(2 * gb, 0, 2 * gb).is_err(),
        "no room for the margin"
    );
    assert!(
        check_free_space(2 * gb, 1_900_000_000, gb).is_ok(),
        "only the rest counts"
    );
    assert_eq!(resume_from(500, 1000), 500);
    assert_eq!(resume_from(1500, 1000), 0);
    assert_eq!(resume_from(500, 0), 500);
}

#[test]
fn head_size_reads_the_headers() {
    let mut h = reqwest::header::HeaderMap::new();
    assert_eq!(head_size(&h), None);
    h.insert("x-linked-size", "1117320736".parse().unwrap());
    assert_eq!(head_size(&h), Some(1_117_320_736));
    h.insert("content-length", "1114".parse().unwrap()); // a redirect page: too small to be a model
    assert_eq!(head_size(&h), Some(1_117_320_736));
    h.insert("content-length", "2104932768".parse().unwrap());
    assert_eq!(head_size(&h), Some(2_104_932_768));
}

#[test]
fn fallback_decision() {
    assert!(use_offline_ai(Mode::Fast, true, true));
    assert!(!use_offline_ai(Mode::Off, true, true));
    assert!(!use_offline_ai(Mode::Smart, false, true), "no model file");
    assert!(
        !use_offline_ai(Mode::Smart, true, false),
        "cloud answered or failed for another reason"
    );
}

#[test]
fn request_and_response_shaping() {
    let r = chat_request("qwen2.5-3b", "What is the capital of Spain?", 160);
    assert_eq!(r["messages"][0]["role"], "system");
    assert_eq!(r["messages"][1]["content"], "What is the capital of Spain?");
    assert_eq!(r["stream"], false);
    assert!(r.get("tools").is_none(), "no tools offline");
    let long = "x".repeat(5000);
    assert_eq!(
        chat_request("m", &long, 10)["messages"][1]["content"]
            .as_str()
            .unwrap()
            .len(),
        1500
    );
    let ok = json!({"choices": [{"message": {"role": "assistant", "content": " Madrid. "}}]});
    assert_eq!(parse_chat_response(&ok).as_deref(), Some("Madrid."));
    assert_eq!(parse_chat_response(&json!({"choices": []})), None);
    assert_eq!(
        parse_chat_response(&json!({"choices": [{"message": {"content": "  "}}]})),
        None
    );
}

#[test]
fn server_listens_on_localhost_only() {
    let a = server_argv("llama-server", Path::new("/m/x.gguf"), 18090, 2048, 4);
    let h = a.iter().position(|x| x == "--host").unwrap();
    assert_eq!(a[h + 1], "127.0.0.1");
    assert_eq!(&a[1..3], ["-m", "/m/x.gguf"]);
}

#[tokio::test]
async fn mode_choice_is_saved_and_downloaded_is_false_without_the_file() {
    let dir = std::env::temp_dir().join(format!("homepod-oai-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let ai = OfflineAi::new_in(&dir, OfflineAiConfig::default());
    let bus = crate::bus::Bus::new();
    assert!(!ai.ready());
    ai.set_mode(Mode::Fast, &bus).await;
    let i = ai.info();
    assert_eq!(
        (i.mode.as_str(), i.downloaded, i.size_exact),
        ("2b", false, false)
    );
    assert!(i.size_text.starts_with("about"));
    assert!(!ai.ready(), "mode on but no file");
    std::fs::create_dir_all(&ai.dir).unwrap();
    std::fs::write(ai.dir.join(QWEN_1_5B.file), b"gguf").unwrap();
    assert!(ai.ready());
    assert!(
        ai.ask("hi").await.is_err(),
        "no llama-server here: an error, not a hang or a panic"
    );
    let again = OfflineAi::new_in(&dir, OfflineAiConfig::default());
    assert_eq!(again.mode(), Mode::Fast);
    let _ = std::fs::remove_dir_all(&dir);
}
