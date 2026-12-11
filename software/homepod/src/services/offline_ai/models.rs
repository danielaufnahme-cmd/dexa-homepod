//! Model tiers (off / 2B / 3B), the built-in model list and size and RAM texts.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Off,
    #[serde(rename = "2b")]
    Fast,
    #[serde(rename = "3b")]
    Smart,
}

impl Mode {
    pub fn parse(raw: &str) -> Option<Mode> {
        match raw.trim().to_lowercase().as_str() {
            "off" | "" => Some(Mode::Off),
            "2b" | "fast" | "2b fast" => Some(Mode::Fast),
            "3b" | "smart" | "smarter" | "3b smarter" => Some(Mode::Smart),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Fast => "2b",
            Mode::Smart => "3b",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSpec {
    pub key: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub file: &'static str,
    /// Size seen on Hugging Face (the HEAD at the moment of asking replaces it).
    pub approx_bytes: u64,
}

pub const QWEN_1_5B: ModelSpec = ModelSpec {
    key: "qwen2.5-1.5b",
    name: "Qwen2.5-1.5B-Instruct Q4_K_M",
    url: "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf",
    file: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
    approx_bytes: 1_117_320_736,
};
pub const GEMMA_2B: ModelSpec = ModelSpec {
    key: "gemma-2-2b",
    name: "Gemma-2-2B-it Q4_K_M",
    url:
        "https://huggingface.co/bartowski/gemma-2-2b-it-GGUF/resolve/main/gemma-2-2b-it-Q4_K_M.gguf",
    file: "gemma-2-2b-it-Q4_K_M.gguf",
    approx_bytes: 1_708_582_752,
};
pub const QWEN_3B: ModelSpec = ModelSpec {
    key: "qwen2.5-3b",
    name: "Qwen2.5-3B-Instruct Q4_K_M",
    url: "https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF/resolve/main/qwen2.5-3b-instruct-q4_k_m.gguf",
    file: "qwen2.5-3b-instruct-q4_k_m.gguf",
    approx_bytes: 2_104_932_768,
};
pub const LLAMA_3B: ModelSpec = ModelSpec {
    key: "llama-3.2-3b",
    name: "Llama-3.2-3B-Instruct Q4_K_M",
    url: "https://huggingface.co/bartowski/Llama-3.2-3B-Instruct-GGUF/resolve/main/Llama-3.2-3B-Instruct-Q4_K_M.gguf",
    file: "Llama-3.2-3B-Instruct-Q4_K_M.gguf",
    approx_bytes: 2_019_377_696,
};

/// The model of a tier. `choice` is `[offline_ai] model_2b` / `model_3b` ("gemma", "llama", else the Qwen default).
pub fn model_for(mode: Mode, choice_2b: &str, choice_3b: &str) -> Option<ModelSpec> {
    match mode {
        Mode::Off => None,
        Mode::Fast => Some(if choice_2b.eq_ignore_ascii_case("gemma") {
            GEMMA_2B
        } else {
            QWEN_1_5B
        }),
        Mode::Smart => Some(if choice_3b.eq_ignore_ascii_case("llama") {
            LLAMA_3B
        } else {
            QWEN_3B
        }),
    }
}

/// Memory the loaded model needs: the file, the context cache and some working space.
pub fn ram_estimate_mb(file_bytes: u64, ctx: u32) -> u32 {
    ((file_bytes as f64 * 1.08) / 1e6 + ctx as f64 * 0.11 + 120.0) as u32
}

/// "about 1.1 GB" / "1.12 GB".
pub fn size_text(bytes: u64, exact: bool) -> String {
    let gb = bytes as f64 / 1e9;
    let n = if gb >= 1.0 {
        format!("{gb:.2} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    };
    if exact {
        n
    } else {
        format!("about {gb:.1} GB")
    }
}
