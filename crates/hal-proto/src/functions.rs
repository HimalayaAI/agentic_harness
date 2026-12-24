//! HAL's functions: the one list that org roles grant, shared by the server
//! (`hald` enforces it) and the client (`hal` hides what a role can't see).
//!
//! Each function is `on` (usable), `off` (shown, but disabled with the
//! reason), or `hidden` (not shown, not usable) for a role. Built-in roles
//! get the defaults below; an org admin can change any of them and create or
//! remove their own roles (`hal admin role …`, the console's Roles page).
//! The server stores only those changes, so functions added by a newer
//! release get their defaults without a migration. Custom roles start with
//! everything hidden unless copied from another role.
//!
//! The individual plan has no roles: everything is `on`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Grant {
    On,
    Off,
    Hidden,
}

impl Grant {
    pub fn parse(s: &str) -> Option<Grant> {
        match s.trim().to_ascii_lowercase().as_str() {
            "on" | "allow" => Some(Grant::On),
            "off" | "deny" => Some(Grant::Off),
            "hidden" | "hide" => Some(Grant::Hidden),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Grant::On => "on",
            Grant::Off => "off",
            Grant::Hidden => "hidden",
        }
    }
    pub fn allowed(self) -> bool {
        self == Grant::On
    }
    pub fn visible(self) -> bool {
        self != Grant::Hidden
    }
}

/// Where a function is enforced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Enforced {
    /// By `hald` on every request (and hidden in the client).
    Server,
    /// By `hal` on the member's machine (tools it registers, flags it accepts).
    Client,
}

#[derive(Debug, Clone, Serialize)]
pub struct Function {
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub enforced: Enforced,
    /// Defaults for the built-in roles: admin, member, guest, runner.
    #[serde(skip)]
    defaults: [Grant; 4],
}

use Enforced::{Client, Server};
use Grant::{Hidden as H, Off as F, On as O};

const fn f(
    id: &'static str,
    group: &'static str,
    label: &'static str,
    description: &'static str,
    enforced: Enforced,
    defaults: [Grant; 4],
) -> Function {
    Function {
        id,
        group,
        label,
        description,
        enforced,
        defaults,
    }
}

/// Every function, in display order. Defaults are [admin, member, guest, runner].
pub const FUNCTIONS: &[Function] = &[
    f(
        "claude",
        "models",
        "Org's Claude",
        "Call Claude through the org's gateway (also needs the account's Claude access)",
        Server,
        [O, O, O, H],
    ),
    f(
        "local_models",
        "models",
        "Local models",
        "Run models on this machine or the org's model servers",
        Client,
        [O, O, O, H],
    ),
    f(
        "tools.shell",
        "tools",
        "Shell commands",
        "Run commands in the sandbox (the bash tool)",
        Client,
        [O, O, O, H],
    ),
    f(
        "tools.edit",
        "tools",
        "Edit files",
        "Write and edit files in the workspace",
        Client,
        [O, O, O, H],
    ),
    f(
        "tools.web",
        "tools",
        "Network access",
        "Let sandboxed commands reach allowlisted domains, and read web pages and search papers and the web when you approve (web_read, paper_search, web_search)",
        Client,
        [O, O, F, H],
    ),
    f(
        "agents",
        "tools",
        "Helper agents",
        "Split a task across helper agents that run in parallel (/batch, the delegate tool)",
        Client,
        [O, O, F, H],
    ),
    f(
        "research",
        "tools",
        "Research runs",
        "Improve something with a score over many unattended attempts (/research, /improve)",
        Client,
        [O, O, F, H],
    ),
    f(
        "study",
        "tools",
        "Studies",
        "Answer an open question from checked sources, unattended (/study)",
        Client,
        [O, O, F, H],
    ),
    f(
        "mcp",
        "tools",
        "MCP servers",
        "Use tools from MCP servers in the user's config",
        Client,
        [O, O, F, H],
    ),
    f(
        "eco",
        "ecosystem",
        "Ecosystem adapters",
        "Use connected harnesses, agents, model servers and data services",
        Client,
        [O, O, F, H],
    ),
    f(
        "eco.manage",
        "ecosystem",
        "Manage adapters",
        "Add, test and remove ecosystem adapters",
        Client,
        [O, O, H, H],
    ),
    f(
        "bridge.claude_code",
        "ecosystem",
        "Claude Code engine",
        "Run turns on the Claude Code CLI (--engine claude-code)",
        Client,
        [O, O, F, H],
    ),
    f(
        "commons.read",
        "research",
        "Read findings",
        "Search and read the org's findings (the Commons)",
        Server,
        [O, O, O, H],
    ),
    f(
        "commons.write",
        "research",
        "Save findings",
        "Save findings to the Commons",
        Server,
        [O, O, F, H],
    ),
    f(
        "sessions.sync",
        "research",
        "Sync sessions",
        "Upload session logs to the org's session store",
        Server,
        [O, O, F, H],
    ),
    f(
        "eval",
        "research",
        "Evals",
        "Run eval suites (hal eval)",
        Client,
        [O, O, F, H],
    ),
    f(
        "jobs",
        "automation",
        "Jobs",
        "Define, trigger and follow scheduled jobs",
        Server,
        [O, O, F, H],
    ),
    f(
        "jobs.run",
        "automation",
        "Run jobs",
        "Claim and execute job runs (runner machines)",
        Server,
        [H, H, H, O],
    ),
    f(
        "admin",
        "admin",
        "Administer",
        "Members, teams, roles, budgets, invites and the console",
        Server,
        [O, H, H, H],
    ),
];

pub const BUILTIN_ROLES: [&str; 4] = ["admin", "member", "guest", "runner"];

pub fn get(id: &str) -> Option<&'static Function> {
    FUNCTIONS.iter().find(|f| f.id == id)
}

/// The default grant of `id` for a role (`hidden` for custom roles).
pub fn default_grant(role: &str, id: &str) -> Grant {
    let Some(f) = get(id) else {
        return Grant::Hidden;
    };
    match BUILTIN_ROLES.iter().position(|r| *r == role) {
        Some(i) => f.defaults[i],
        None => Grant::Hidden,
    }
}

/// A role's effective grants: its defaults, then the org's changes
/// (`overrides`: function id → grant). Unknown ids are ignored.
pub fn effective(role: &str, overrides: &BTreeMap<String, Grant>) -> BTreeMap<String, Grant> {
    FUNCTIONS
        .iter()
        .map(|f| {
            let g = overrides
                .get(f.id)
                .copied()
                .unwrap_or_else(|| default_grant(role, f.id));
            (f.id.to_string(), g)
        })
        .collect()
}

/// The individual plan: everything on.
pub fn all_on() -> BTreeMap<String, Grant> {
    FUNCTIONS
        .iter()
        .map(|f| (f.id.to_string(), Grant::On))
        .collect()
}

/// "claude=on" strings (how the server reads stored changes) → map.
pub fn parse_overrides<'a>(rows: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, Grant> {
    rows.into_iter()
        .filter_map(|r| {
            let (id, g) = r.split_once('=')?;
            Some((id.to_string(), Grant::parse(g)?))
        })
        .collect()
}

/// A valid custom role name: lowercase, starts with a letter, ≤ 32 chars.
pub fn valid_role_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_well_formed() {
        let mut seen = std::collections::HashSet::new();
        for f in FUNCTIONS {
            assert!(seen.insert(f.id), "duplicate {}", f.id);
            assert!(
                f.id.bytes()
                    .all(|c| c.is_ascii_lowercase() || c == b'.' || c == b'_'),
                "{}",
                f.id
            );
        }
    }

    #[test]
    fn defaults_and_overrides() {
        assert_eq!(default_grant("member", "admin"), Grant::Hidden);
        assert_eq!(default_grant("admin", "admin"), Grant::On);
        assert_eq!(default_grant("guest", "tools.web"), Grant::Off);
        assert_eq!(default_grant("intern", "claude"), Grant::Hidden);
        let o = parse_overrides(["claude=on", "tools.shell=off", "nope=on", "eval=maybe"]);
        let e = effective("intern", &o);
        assert_eq!(e["claude"], Grant::On);
        assert_eq!(e["tools.shell"], Grant::Off);
        assert_eq!(e["eval"], Grant::Hidden);
        assert!(!e.contains_key("nope"));
        assert!(all_on().values().all(|g| *g == Grant::On));
    }

    #[test]
    fn role_names() {
        assert!(valid_role_name("intern"));
        assert!(valid_role_name("ml-lead_2"));
        assert!(!valid_role_name("Intern"));
        assert!(!valid_role_name("2nd"));
        assert!(!valid_role_name(""));
        assert!(!valid_role_name("a b"));
    }
}
