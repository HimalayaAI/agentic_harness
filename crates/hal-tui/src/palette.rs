//! Slash-command palette: opens as soon as the input starts with `/`.
//! Prefix matches rank first, then substring, then fuzzy (subsequence).
//! After a command that takes an argument, its choices are offered too.

pub struct SlashCmd {
    pub name: &'static str,
    pub args: &'static str,
    pub desc: &'static str,
    /// Fixed argument choices, shown after `/name `.
    pub choices: &'static [(&'static str, &'static str)],
}

pub const COMMANDS: &[SlashCmd] = &[
    SlashCmd {
        name: "help",
        args: "",
        desc: "commands and keys",
        choices: &[],
    },
    SlashCmd {
        name: "diff",
        args: "",
        desc: "what changed since the last commit",
        choices: &[],
    },
    SlashCmd {
        name: "context",
        args: "",
        desc: "how full the context window is",
        choices: &[],
    },
    SlashCmd {
        name: "budget",
        args: "",
        desc: "gateway budget for you and your team",
        choices: &[],
    },
    SlashCmd {
        name: "clear",
        args: "",
        desc: "start a fresh conversation",
        choices: &[],
    },
    SlashCmd {
        name: "mode",
        args: "<mode>",
        desc: "how much HAL may do without asking",
        choices: &[
            ("ask", "ask before edits and unsandboxed commands"),
            ("accept-edits", "edits in the workspace run without asking"),
            ("plan", "read-only: explore and propose a plan"),
            ("auto", "no prompts; sandbox and hard limits still apply"),
        ],
    },
    SlashCmd {
        name: "status",
        args: "",
        desc: "model, mode, context, cost, session",
        choices: &[],
    },
    SlashCmd {
        name: "todos",
        args: "",
        desc: "show the current plan",
        choices: &[],
    },
    SlashCmd {
        name: "expand",
        args: "",
        desc: "toggle tool output and thinking (ctrl+o)",
        choices: &[],
    },
    SlashCmd {
        name: "exit",
        args: "",
        desc: "quit HAL",
        choices: &[],
    },
];

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// What the row shows, e.g. `/mode`.
    pub label: String,
    pub hint: String,
    pub desc: String,
    /// Input text after accepting this item.
    pub completion: String,
    /// Accepting should run immediately (no further argument needed).
    pub runnable: bool,
}

/// Palette items for the current input, or None when it shouldn't show.
pub fn items(input: &str) -> Option<Vec<Item>> {
    let rest = input.strip_prefix('/')?;
    if input.contains('\n') {
        return None;
    }
    match rest.split_once(' ') {
        // Typing the command name.
        None => {
            let q = rest.to_lowercase();
            let mut scored: Vec<(u8, &SlashCmd)> = COMMANDS
                .iter()
                .filter_map(|c| score(c.name, &q).map(|s| (s, c)))
                .collect();
            scored.sort_by_key(|(s, c)| (*s, c.name));
            let v: Vec<Item> = scored
                .into_iter()
                .map(|(_, c)| Item {
                    label: format!("/{}", c.name),
                    hint: c.args.into(),
                    desc: c.desc.into(),
                    completion: if c.args.is_empty() {
                        format!("/{}", c.name)
                    } else {
                        format!("/{} ", c.name)
                    },
                    runnable: c.args.is_empty(),
                })
                .collect();
            Some(v)
        }
        // Typing an argument: offer the command's fixed choices.
        Some((name, arg)) => {
            let c = COMMANDS.iter().find(|c| c.name == name)?;
            if c.choices.is_empty() || arg.contains(' ') {
                return None;
            }
            let q = arg.to_lowercase();
            let v: Vec<Item> = c
                .choices
                .iter()
                .filter(|(ch, _)| score(ch, &q).is_some())
                .map(|(ch, d)| Item {
                    label: ch.to_string(),
                    hint: String::new(),
                    desc: d.to_string(),
                    completion: format!("/{} {}", c.name, ch),
                    runnable: true,
                })
                .collect();
            Some(v)
        }
    }
}

/// 0 = prefix, 1 = substring, 2 = subsequence; None = no match.
fn score(name: &str, q: &str) -> Option<u8> {
    if q.is_empty() || name.starts_with(q) {
        return Some(0);
    }
    if name.contains(q) {
        return Some(1);
    }
    let mut it = name.chars();
    q.chars().all(|qc| it.any(|nc| nc == qc)).then_some(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_all_on_slash_and_filters() {
        assert_eq!(items("/").unwrap().len(), COMMANDS.len());
        let v = items("/st").unwrap();
        assert_eq!(v[0].label, "/status");
        let v = items("/xp").unwrap(); // fuzzy: e(x)(p)and, e(x)it? no p
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].label, "/expand");
        assert!(items("/zzz").unwrap().is_empty());
        assert!(items("hello").is_none());
    }

    #[test]
    fn mode_offers_choices_and_completion_is_runnable() {
        let v = items("/mode ").unwrap();
        assert_eq!(v.len(), 4);
        let v = items("/mode pl").unwrap();
        assert_eq!(v[0].completion, "/mode plan");
        assert!(v[0].runnable);
        let m = &items("/mo").unwrap()[0];
        assert_eq!(m.completion, "/mode ");
        assert!(!m.runnable);
        assert!(items("/status x").is_none());
    }
}
