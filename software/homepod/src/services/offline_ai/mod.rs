//! Offline local AI (llama.cpp): a small model on the NVMe answers when the cloud cannot be reached.
//!
//! - `[offline_ai] mode = "off" | "2b" | "3b"`; the choice made in the panel or by `Command::SetOfflineAi` is kept
//!   in `<data_dir>/state/offline_ai.toml` and wins over config.toml.
//! - Models are Q4_K_M GGUF files from Hugging Face (`resolve/main/...gguf`). The exact size comes from an HTTP HEAD at the
//!   moment of asking; until then the built-in "about X GB" is shown. Downloads check free space, resume (`.part` + Range) and cancel.
//! - `llama-server` runs as a child on 127.0.0.1 only when needed and is stopped after `idle_unload_secs` (RAM is zero when idle).
//! - Replies come from `/v1/chat/completions`. No tools offline. The caller marks the answer as "offline answer".
//!
//! Idles without the model file, without `llama-server`, or with mode "off".
mod chat;
mod download;
mod models;
mod server;
mod service;

// Every public name of the former single-file module stays reachable as `offline_ai::<name>`; some are only used by tests.
#[allow(unused_imports)]
pub use chat::{chat_request, parse_chat_response, server_argv, use_offline_ai};
#[allow(unused_imports)]
pub use download::{check_free_space, free_bytes, head_size, resume_from, Dl};
#[allow(unused_imports)]
pub use models::{
    model_for, ram_estimate_mb, size_text, Mode, ModelSpec, GEMMA_2B, LLAMA_3B, QWEN_1_5B, QWEN_3B,
};
#[allow(unused_imports)]
pub use server::IdleTimer;
#[allow(unused_imports)]
pub use service::{global, spawn, OfflineAi, OfflineAiConfig, OfflineAiInfo};

#[cfg(test)]
mod tests;
