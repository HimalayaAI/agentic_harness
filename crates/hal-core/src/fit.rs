//! Fit a transcript into a fixed context budget (local models).
//!
//! The stored transcript is never changed; only the copy sent to the model
//! is trimmed, in this order (findings/05 §2: observation masking works about
//! as well as summarization and costs nothing):
//! 1. Mask old tool outputs, oldest first, keeping the most recent rounds.
//! 2. Drop whole old exchanges after the first user message (the goal and
//!    environment), never splitting a tool_use from its tool_result.
//! 3. Truncate the largest remaining tool output.
//!
//! Trimming targets 80% of the budget so the window slides in steps, which
//! keeps the server's prefix cache useful between calls.

use hal_proto::{Block, KnownBlock, Message, Role};

/// ≈3.5 chars/token: conservative for code-heavy prompts on local tokenizers.
pub fn est_tokens_str(s: &str) -> u64 {
    (s.len() as f64 / 3.5).ceil() as u64
}

pub fn est_message(m: &Message) -> u64 {
    8 + m
        .content
        .iter()
        .map(|b| match b {
            Block::Known(KnownBlock::Text { text, .. }) => est_tokens_str(text),
            Block::Known(KnownBlock::ToolResult { content, .. }) => est_tokens_str(content) + 8,
            Block::Known(KnownBlock::ToolUse { input, name, .. }) => {
                est_tokens_str(&input.to_string()) + est_tokens_str(name) + 8
            }
            Block::Known(KnownBlock::Thinking { .. })
            | Block::Known(KnownBlock::RedactedThinking { .. }) => 0, // not sent to local models
            Block::Raw(v) => est_tokens_str(&v.to_string()),
        })
        .sum::<u64>()
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct FitReport {
    pub before: u64,
    pub after: u64,
    pub masked: usize,
    pub dropped: usize,
    pub truncated: usize,
}

impl FitReport {
    pub fn trimmed(&self) -> bool {
        self.masked + self.dropped + self.truncated > 0
    }
}

const KEEP_RECENT_RESULTS: usize = 2;

pub fn fit(messages: &[Message], fixed_tokens: u64, budget: u64) -> (Vec<Message>, FitReport) {
    let mut msgs = messages.to_vec();
    let total = |ms: &[Message]| fixed_tokens + ms.iter().map(est_message).sum::<u64>();
    let mut rep = FitReport {
        before: total(&msgs),
        ..Default::default()
    };
    if rep.before <= budget {
        rep.after = rep.before;
        return (msgs, rep);
    }
    let target = budget * 8 / 10;

    // 1. Mask tool outputs, oldest first, sparing the last few result messages.
    let result_msgs: Vec<usize> = msgs
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == Role::User && m.content.iter().any(is_result))
        .map(|(i, _)| i)
        .collect();
    let maskable = result_msgs.len().saturating_sub(KEEP_RECENT_RESULTS);
    'mask: for &i in &result_msgs[..maskable] {
        for b in msgs[i].content.iter_mut() {
            if let Block::Known(KnownBlock::ToolResult { content, .. }) = b
                && content.len() > 200
            {
                let n = est_tokens_str(content);
                *content = format!(
                    "[older tool output elided to fit the local model's context (~{n} tokens); re-run the tool if you need it]"
                );
                rep.masked += 1;
            }
        }
        if total(&msgs) <= target {
            break 'mask;
        }
    }

    // 2. Drop old exchanges: remove [assistant, user] pairs right after the
    //    first message until it fits, keeping at least the last 2 pairs.
    while total(&msgs) > target && msgs.len() > 5 {
        // msgs[1] is an assistant turn, msgs[2] the user turn answering it.
        if msgs[1].role != Role::Assistant || msgs[2].role != Role::User {
            break;
        }
        msgs.drain(1..3);
        rep.dropped += 2;
    }
    if rep.dropped > 0 {
        msgs[0].content.push(Block::text(format!(
            "[{} earlier messages were omitted to fit the local model's context window; key facts may need re-checking]",
            rep.dropped
        )));
    }

    // 3. Truncate the largest tool output if one result still overflows.
    let mut guard = 0;
    while total(&msgs) > budget && guard < 8 {
        guard += 1;
        let over = total(&msgs) - budget;
        let mut best: Option<(usize, usize, usize)> = None;
        for (i, m) in msgs.iter().enumerate() {
            for (j, b) in m.content.iter().enumerate() {
                let len = match b {
                    Block::Known(KnownBlock::ToolResult { content, .. }) => content.len(),
                    Block::Known(KnownBlock::Text { text, .. }) if m.role == Role::User => {
                        text.len()
                    }
                    _ => 0,
                };
                if best.is_none_or(|(_, _, l)| len > l) {
                    best = Some((i, j, len));
                }
            }
        }
        let Some((i, j, len)) = best else { break };
        let keep = len
            .saturating_sub((over as f64 * 3.5) as usize + 200)
            .max(200);
        if keep >= len {
            break;
        }
        let (Block::Known(KnownBlock::ToolResult { content: s, .. })
        | Block::Known(KnownBlock::Text { text: s, .. })) = &mut msgs[i].content[j]
        else {
            break;
        };
        let head = s.floor_char_boundary(keep * 2 / 3);
        let tail = s.ceil_char_boundary(len - keep / 3);
        *s = format!(
            "{}\n[… {} chars cut to fit context …]\n{}",
            &s[..head],
            tail - head,
            &s[tail..]
        );
        rep.truncated += 1;
    }
    rep.after = total(&msgs);
    (msgs, rep)
}

fn is_result(b: &Block) -> bool {
    matches!(b, Block::Known(KnownBlock::ToolResult { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn round(i: usize, out_len: usize) -> [Message; 2] {
        [
            Message {
                role: Role::Assistant,
                content: vec![Block::Known(KnownBlock::ToolUse {
                    id: format!("t{i}"),
                    name: "bash".into(),
                    input: json!({"command": "ls"}),
                })],
            },
            Message {
                role: Role::User,
                content: vec![Block::tool_result(
                    format!("t{i}"),
                    "x".repeat(out_len),
                    false,
                )],
            },
        ]
    }

    fn convo(rounds: usize, out_len: usize) -> Vec<Message> {
        let mut v = vec![Message::user_text("<env>…</env> fix the bug")];
        for i in 0..rounds {
            v.extend(round(i, out_len));
        }
        v
    }

    fn valid_pairs(ms: &[Message]) -> bool {
        // Every tool_use is answered in the next message.
        ms.windows(2).all(|w| {
            let uses: Vec<String> = w[0].tool_calls().into_iter().map(|c| c.id).collect();
            uses.iter().all(|id| {
                w[1].content.iter().any(|b| matches!(b, Block::Known(KnownBlock::ToolResult { tool_use_id, .. }) if tool_use_id == id))
            })
        }) && ms.first().is_some_and(|m| m.role == Role::User)
    }

    #[test]
    fn under_budget_is_untouched() {
        let c = convo(3, 100);
        let (out, rep) = fit(&c, 1000, 100_000);
        assert_eq!(out, c);
        assert!(!rep.trimmed());
    }

    #[test]
    fn masks_old_outputs_first_and_keeps_recent() {
        let c = convo(10, 7_000); // ~2000 tokens each
        let (out, rep) = fit(&c, 3_000, 16_000);
        assert!(rep.masked > 0 && rep.dropped == 0, "{rep:?}");
        assert!(rep.after <= 16_000);
        let last = out.last().unwrap();
        assert!(
            matches!(&last.content[0], Block::Known(KnownBlock::ToolResult { content, .. }) if content.starts_with("xxx"))
        );
        assert!(valid_pairs(&out));
        assert_eq!(out.len(), c.len());
    }

    #[test]
    fn drops_old_exchanges_when_masking_is_not_enough() {
        let c = convo(60, 300);
        let (out, rep) = fit(&c, 3_000, 6_000);
        assert!(rep.dropped > 0, "{rep:?}");
        assert!(rep.after <= 6_000, "{rep:?}");
        assert!(valid_pairs(&out));
        assert!(out[0].text().contains("fix the bug") && out[0].text().contains("omitted"));
        assert_eq!(
            out.last().unwrap(),
            c.last().unwrap(),
            "latest result intact"
        );
    }

    #[test]
    fn truncates_a_single_huge_result() {
        let c = convo(1, 200_000);
        let (out, rep) = fit(&c, 3_000, 12_000);
        assert!(rep.truncated > 0 && rep.after <= 12_000, "{rep:?}");
        assert!(valid_pairs(&out));
    }
}
