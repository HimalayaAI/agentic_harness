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
        name: "model",
        args: "",
        desc: "model, effort, thinking, fast mode",
        choices: &[],
    },
    SlashCmd {
        name: "effort",
        args: "<level>",
        desc: "how hard Claude thinks",
        choices: &[
            ("low", "fast, light reasoning"),
            ("medium", "the default"),
            ("high", "more reasoning"),
            ("xhigh", "much more reasoning"),
            ("max", "as much as it takes"),
        ],
    },
    SlashCmd {
        name: "backend",
        args: "",
        desc: "managed key, own key, local or hybrid",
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
        desc: "your and your team's spend",
        choices: &[],
    },
    SlashCmd {
        name: "diff",
        args: "",
        desc: "what changed since the last commit",
        choices: &[],
    },
    SlashCmd {
        name: "commons",
        args: "",
        desc: "browse what teammates found",
        choices: &[],
    },
    SlashCmd {
        name: "claude",
        args: "",
        desc: "hand the task to Claude Code",
        choices: &[],
    },
    SlashCmd {
        name: "mcp",
        args: "",
        desc: "MCP servers and tools",
        choices: &[],
    },
    SlashCmd {
        name: "research",
        args: "<goal>",
        desc: "improve a score over many tries, unattended",
        choices: &[],
    },
    SlashCmd {
        name: "study",
        args: "<question>",
        desc: "answer a question from checked sources",
        choices: &[],
    },
    SlashCmd {
        name: "improve",
        args: "",
        desc: "practise on test cases to get better on this model",
        choices: &[],
    },
    SlashCmd {
        name: "case",
        args: "",
        desc: "keep the last turn that taught HAL something as a test case",
        choices: &[],
    },
    SlashCmd {
        name: "eco",
        args: "",
        desc: "connections: model servers, agents, data",
        choices: &[],
    },
    SlashCmd {
        name: "skills",
        args: "",
        desc: "team skills and slash commands",
        choices: &[],
    },
    SlashCmd {
        name: "batch",
        args: "<task>",
        desc: "split a task across helpers in parallel",
        choices: &[],
    },
    SlashCmd {
        name: "chiya",
        args: "",
        desc: "background jobs",
        choices: &[],
    },
    SlashCmd {
        name: "summit",
        args: "<task>",
        desc: "same as /batch",
        choices: &[],
    },
    SlashCmd {
        name: "plan",
        args: "",
        desc: "plan first, then build (prayer flags)",
        choices: &[],
    },
    SlashCmd {
        name: "pack",
        args: "",
        desc: "compact the context",
        choices: &[],
    },
    SlashCmd {
        name: "settings",
        args: "",
        desc: "sharing and preferences",
        choices: &[],
    },
    SlashCmd {
        name: "yeti",
        args: "<on|off>",
        desc: "the mascot, or plain output",
        choices: &[
            ("on", "the yeti animates the work"),
            ("off", "a one-line spinner instead"),
        ],
    },
    SlashCmd {
        name: "admin",
        args: "",
        desc: "members, roles, keys, spend",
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
        desc: "model, mode, context, cost",
        choices: &[],
    },
    SlashCmd {
        name: "todos",
        args: "",
        desc: "the current plan",
        choices: &[],
    },
    SlashCmd {
        name: "expand",
        args: "",
        desc: "toggle thoughts and tool output (ctrl+o)",
        choices: &[],
    },
    SlashCmd {
        name: "clear",
        args: "",
        desc: "start a fresh conversation",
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

/// The org function (hal_proto::functions) a command belongs to; hidden
/// functions hide their commands.
pub fn function_for(cmd: &str) -> Option<&'static str> {
    match cmd {
        "commons" => Some("commons.read"),
        "claude" => Some("claude"),
        "mcp" => Some("mcp"),
        "eco" => Some("eco"),
        "research" | "improve" | "case" => Some("research"),
        "study" => Some("study"),
        "batch" | "summit" => Some("agents"),
        "admin" => Some("admin"),
        _ => None,
    }
}

/// Drop items whose command's function is in `hidden`.
pub fn without_hidden(mut v: Vec<Item>, hidden: &[String]) -> Vec<Item> {
    if hidden.is_empty() {
        return v;
    }
    v.retain(|i| {
        let name = i
            .label
            .trim_start_matches('/')
            .split(' ')
            .next()
            .unwrap_or("");
        !function_for(name).is_some_and(|f| hidden.iter().any(|h| h == f))
    });
    v
}

/// Palette items for the current input, or None when it shouldn't show.
#[cfg(test)]
pub fn items(input: &str) -> Option<Vec<Item>> {
    items_for(input, true)
}

/// As `items`, hiding `/admin` from people who aren't admins or team leads.
pub fn items_for(input: &str, admin: bool) -> Option<Vec<Item>> {
    let mut v = items_inner(input)?;
    if !admin {
        v.retain(|i| !i.label.starts_with("/admin"));
    }
    Some(v)
}

fn items_inner(input: &str) -> Option<Vec<Item>> {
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
        let all = items("/").unwrap();
        let v = without_hidden(all.clone(), &["mcp".into(), "admin".into()]);
        assert_eq!(v.len(), all.len() - 2);
        assert!(!v.iter().any(|i| i.label == "/mcp" || i.label == "/admin"));
    }
}
