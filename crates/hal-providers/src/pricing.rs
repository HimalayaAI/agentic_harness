//! USD prices per million tokens (findings/05 §1.1, fetched 2026-12-01).
//! Local models cost $0 at the API layer; GPU amortization is reported separately.

use hal_proto::Usage;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
}

pub fn price_for(model: &str) -> Option<Price> {
    let p = |i: f64, o: f64, r: f64| Price {
        input: i,
        output: o,
        cache_read: r,
        cache_write_5m: i * 1.25,
        cache_write_1h: i * 2.0,
    };
    Some(match model {
        "claude-fable-5-2" | "claude-mythos-5-2" => p(8.0, 40.0, 0.20),
        "claude-opus-5-5" => p(4.0, 20.0, 0.20),
        "claude-sonnet-5-5" => p(2.0, 10.0, 0.10),
        "claude-haiku-5-5" => p(0.10, 0.50, 0.01),
        m if m.starts_with("claude-opus") => p(5.0, 25.0, 0.50),
        m if m.starts_with("claude-sonnet") => p(3.0, 15.0, 0.30),
        _ => return None,
    })
}

/// Cost of one request in USD. Unknown cache-write TTL split counts as 5m.
pub fn cost_usd(model: &str, u: &Usage) -> f64 {
    let Some(mut p) = price_for(model) else {
        return 0.0;
    };
    // Haiku 5.5: whole request repriced when the prompt exceeds 100K tokens.
    if model == "claude-haiku-5-5" && u.prompt_tokens() > 100_000 {
        p = Price {
            input: 0.50,
            output: 2.50,
            cache_read: 0.05,
            cache_write_5m: 0.625,
            cache_write_1h: 1.0,
        };
    }
    let (w5, w1) = match u.cache_creation {
        Some(c) => (c.ephemeral_5m_input_tokens, c.ephemeral_1h_input_tokens),
        None => (u.cache_creation_input_tokens, 0),
    };
    let m = 1_000_000.0;
    (u.input_tokens as f64 * p.input
        + u.output_tokens as f64 * p.output
        + u.cache_read_input_tokens as f64 * p.cache_read
        + w5 as f64 * p.cache_write_5m
        + w1 as f64 * p.cache_write_1h)
        / m
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal_proto::CacheCreation;

    #[test]
    fn opus_cost() {
        let u = Usage {
            input_tokens: 1_000_000,
            output_tokens: 100_000,
            cache_read_input_tokens: 1_000_000,
            cache_creation_input_tokens: 1_000_000,
            cache_creation: Some(CacheCreation {
                ephemeral_5m_input_tokens: 0,
                ephemeral_1h_input_tokens: 1_000_000,
            }),
        };
        let c = cost_usd("claude-opus-5-5", &u);
        assert!((c - (4.0 + 2.0 + 0.2 + 8.0)).abs() < 1e-9, "{c}");
        assert_eq!(cost_usd("gemma3:4b", &u), 0.0);
    }
}
