//! Standard text API prices, USD per million tokens. Unknown versions stay unpriced.
//! https://developers.openai.com/api/docs/pricing/  https://ai.google.dev/gemini-api/docs/pricing
//! https://platform.claude.com/docs/en/about-claude/pricing  https://console.groq.com/docs/models

use crate::util::rx;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rate {
    pub input: f64,
    pub output: f64,
    pub cached: f64,
}

impl Rate {
    /// What these tokens cost, in USD (a short cache write costs 1.25× the input price, a long one 2×).
    pub fn price(&self, input: i64, output: i64, read: i64, short_write: i64, long_write: i64) -> f64 {
        (self.input * (input as f64 + 1.25 * short_write as f64 + 2.0 * long_write as f64) + self.output * output as f64 + self.cached * read as f64) / 1_000_000.0
    }
}

/// The price of a model at a provider ("claude", "chatgpt", "gemini", "groq"); `input`: the prompt's size (some
/// prices step up for long prompts). `None`: not known. Instant.
pub fn lookup(source: &str, model: &str, input: i64) -> Option<Rate> {
    let r = |input: f64, output: f64, cached: f64| Some(Rate { input, output, cached });
    let m = rx!(r"-(?:\d{8}|\d{4}-\d{2}-\d{2})$", "").replace(&model.to_lowercase(), "");
    match source {
        "claude" => match m.as_str() {
            "claude-fable-5-2" => r(8.0, 40.0, 0.20),
            "claude-opus-5-5" => r(4.0, 20.0, 0.20),
            "claude-sonnet-5-5" => r(2.0, 10.0, 0.10),
            "claude-opus-5" | "claude-opus-4-8" | "claude-opus-4-7" | "claude-opus-4-6" | "claude-opus-4-5" => r(5.0, 25.0, 0.50),
            "claude-3-opus" | "claude-opus-4" | "claude-opus-4-0" | "claude-opus-4-1" => r(15.0, 75.0, 1.50),
            "claude-sonnet-5" => r(2.0, 10.0, 0.20),
            "claude-sonnet-4" | "claude-sonnet-4-0" | "claude-sonnet-4-6" | "claude-sonnet-4-5" | "claude-3-7-sonnet" | "claude-3-5-sonnet" | "claude-3-sonnet" => r(3.0, 15.0, 0.30),
            "claude-haiku-4-5" => r(1.0, 5.0, 0.10),
            "claude-3-5-haiku" => r(0.80, 4.0, 0.08),
            "claude-3-haiku" => r(0.25, 1.25, 0.025),
            _ => None,
        },
        "chatgpt" => match m.as_str() {
            "gpt-6.3-astra" => r(8.0, 40.0, 0.40),
            "gpt-6.2-sol" | "gpt-6.1-sol" => r(2.0, 10.0, 0.10),
            "gpt-6.1-terra" => r(1.0, 5.0, 0.05),
            "gpt-6-luna" => r(0.10, 0.50, 0.01),
            "gpt-6-astra" => r(10.0, 50.0, 1.0),
            "gpt-5.6-sol" => r(5.0, 30.0, 0.50),
            "gpt-5.5" => r(5.0, 30.0, 0.50),
            "gpt-5.4" => r(2.50, 15.0, 0.25),
            "gpt-5.4-mini" => r(0.75, 4.50, 0.075),
            "gpt-5.4-nano" => r(0.20, 1.25, 0.02),
            "gpt-5.3-codex" | "gpt-5.2-codex" | "gpt-5.2" => r(1.75, 14.0, 0.175),
            "gpt-5.1-codex" | "gpt-5.1-codex-max" | "gpt-5.1" | "gpt-5-codex" | "gpt-5" => r(1.25, 10.0, 0.125),
            "gpt-5-mini" | "gpt-5.1-codex-mini" => r(0.25, 2.0, 0.025),
            "gpt-4o" => r(2.50, 10.0, 1.25),
            "gpt-4o-mini" => r(0.15, 0.6, 0.075),
            _ => None,
        },
        "gemini" => match m.replace("models/", "").as_str() {
            "gemini-4-carbon" => r(4.0, 20.0, 0.20),
            "gemini-3.1-pro-preview" | "gemini-3-pro-preview" => {
                if input > 200_000 {
                    r(4.0, 18.0, 0.40)
                } else {
                    r(2.0, 12.0, 0.20)
                }
            }
            "gemini-3.5-flash" => r(1.50, 9.0, 0.15),
            "gemini-3-flash-preview" => r(0.50, 3.0, 0.05),
            "gemini-3.1-flash-lite" | "gemini-3.1-flash-lite-preview" => r(0.25, 1.50, 0.025),
            "gemini-2.5-pro" => {
                if input > 200_000 {
                    r(2.50, 15.0, 0.25)
                } else {
                    r(1.25, 10.0, 0.125)
                }
            }
            "gemini-2.5-flash" => r(0.30, 2.50, 0.03),
            "gemini-2.5-flash-lite" => r(0.10, 0.40, 0.01),
            _ => None,
        },
        "groq" => match m.as_str() {
            "openai/gpt-oss-120b" => r(0.33, 0.71, 0.33),
            "openai/gpt-oss-20b" => r(0.17, 0.36, 0.17),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices() {
        let sonnet = lookup("claude", "claude-sonnet-4-5-20250929", 0).expect("known");
        assert_eq!(sonnet, Rate { input: 3.0, output: 15.0, cached: 0.30 });
        // 1M in, 1M out, 1M read, 1M short write, 1M long write
        assert!((sonnet.price(1_000_000, 1_000_000, 1_000_000, 1_000_000, 1_000_000) - (3.0 + 15.0 + 0.30 + 3.75 + 6.0)).abs() < 1e-9);
        assert_eq!(lookup("gemini", "models/gemini-2.5-pro", 250_000).map(|r| r.input), Some(2.50));
        assert_eq!(lookup("gemini", "Gemini-2.5-Pro", 10).map(|r| r.input), Some(1.25));
        assert_eq!(lookup("chatgpt", "gpt-5.1-codex-2025-11-13", 0).map(|r| r.output), Some(10.0));
        assert_eq!(lookup("groq", "openai/gpt-oss-20b", 0).map(|r| r.cached), Some(0.17));
        assert_eq!(lookup("claude", "claude-next", 0), None);
        assert_eq!(lookup("openrouter", "gpt-4o", 0), None);
    }
}
