//! Per-model defaults for local agent loops: whether to think, and the
//! vendor's sampling settings for that mode. Ollama otherwise uses the
//! Modelfile's defaults, which for Qwen3 are the thinking-mode settings
//! even when thinking is off.

/// Sampling options sent as Ollama `options`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sampling {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: u32,
    pub min_p: f32,
    pub repeat_penalty: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Recipe {
    /// `think` to send when the user hasn't set one. None = model default.
    pub think: Option<bool>,
    pub thinking: Option<Sampling>,
    pub plain: Option<Sampling>,
}

impl Recipe {
    pub const NONE: Recipe = Recipe {
        think: None,
        thinking: None,
        plain: None,
    };

    /// Sampling for a request that will (or won't) think.
    pub fn sampling(&self, thinks: bool) -> Option<Sampling> {
        if thinks { self.thinking } else { self.plain }
    }
}

// Qwen3 model card (huggingface.co/Qwen/Qwen3-8B, "Best Practices"):
// thinking 0.6/0.95/20/0, non-thinking 0.7/0.8/20/0; never greedy.
const QWEN_THINK: Sampling = Sampling {
    temperature: 0.6,
    top_p: 0.95,
    top_k: 20,
    min_p: 0.0,
    repeat_penalty: None,
};
const QWEN_PLAIN: Sampling = Sampling {
    temperature: 0.7,
    top_p: 0.8,
    top_k: 20,
    min_p: 0.0,
    repeat_penalty: None,
};
// Qwen3-Coder card: non-thinking only, repetition_penalty 1.05.
const QWEN_CODER: Sampling = Sampling {
    repeat_penalty: Some(1.05),
    ..QWEN_PLAIN
};

/// Defaults for `model` (an Ollama tag such as `qwen3:8b`).
///
/// Thinking is off by default for thinking-capable models in the agent loop:
/// on 8 GB GPUs it spends the reply budget before any tool call (seen in
/// HAL's evals, and in public 8 GB agentic-coding tests). `local.think =
/// true` turns it back on. gpt-oss takes effort levels rather than a
/// boolean, so it keeps its own default.
pub fn for_model(model: &str, thinking_capable: bool) -> Recipe {
    let m = model.to_ascii_lowercase();
    let base = m.rsplit('/').next().unwrap_or(&m);
    if base.starts_with("qwen3-coder") || base.starts_with("qwen3.5-coder") {
        return Recipe {
            think: None,
            thinking: None,
            plain: Some(QWEN_CODER),
        };
    }
    if base.starts_with("qwen3") {
        return Recipe {
            think: thinking_capable.then_some(false),
            thinking: Some(QWEN_THINK),
            plain: Some(QWEN_PLAIN),
        };
    }
    if base.starts_with("gpt-oss") {
        return Recipe::NONE;
    }
    Recipe {
        think: thinking_capable.then_some(false),
        ..Recipe::NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qwen_defaults_to_no_think_with_plain_sampling() {
        let r = for_model("qwen3:8b", true);
        assert_eq!(r.think, Some(false));
        assert_eq!(r.sampling(false).unwrap().top_p, 0.8);
        assert_eq!(r.sampling(true).unwrap().temperature, 0.6);
        assert_eq!(for_model("hf.co/Qwen/qwen3.5:9b", true).think, Some(false));
        let c = for_model("qwen3-coder:30b", false);
        assert_eq!(c.think, None);
        assert_eq!(c.sampling(false).unwrap().repeat_penalty, Some(1.05));
    }

    #[test]
    fn others_keep_their_own_sampling() {
        assert_eq!(for_model("gpt-oss:20b", true), Recipe::NONE);
        let r = for_model("deepseek-r1:8b", true);
        assert_eq!((r.think, r.plain), (Some(false), None));
        assert_eq!(for_model("gemma3:4b", false), Recipe::NONE);
    }
}
