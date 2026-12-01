//! The one place that decides what a viewer may see (screens 14, 35, 37–39).
//! Screens never filter on their own: they ask this layer, so a sealed or
//! unshared team cannot leak into a list, a search or a switcher.
//!
//! Policy is TOML shaped like the "policy as code" blocks on screens 14 and
//! 37: `[role.<name>]` for what a member may use, `[team.<id>]` for who sees
//! whose findings, `[defaults]` with cross-team sharing denied.

use crate::kit::Role;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub defaults: Defaults,
    pub role: BTreeMap<String, RolePolicy>,
    pub team: BTreeMap<String, TeamPolicy>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Defaults {
    pub findings: String,
    pub cross_team: String,
}

impl Default for Defaults {
    fn default() -> Self {
        Defaults {
            findings: "team".into(),
            cross_team: "deny".into(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RolePolicy {
    pub models: Vec<String>,
    pub tools: BTreeMap<String, String>,
    /// none | public | read | read_write | moderate
    pub commons: String,
    pub admin: bool,
    /// Permission modes this role may use (⇧tab cycles through them in
    /// this order). Empty means all.
    pub modes: Vec<String>,
    pub billing: Option<String>,
    pub expires_days: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TeamPolicy {
    /// Display name, when it differs from the key ("Safety & Align").
    pub name: Option<String>,
    pub lead: Option<String>,
    /// reader team id → "both" | "share" | "request"
    pub share: BTreeMap<String, String>,
    pub share_all: bool,
    pub sealed: bool,
    pub approve: Vec<String>,
}

/// What a reader gets of another team's findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    /// Invisible: not in lists, search, counts or switchers.
    None,
    /// The title only, with a way to request access.
    TitleOnly,
    /// Appears in search, full content.
    Shared,
    Own,
}

/// Where a finding was shared (screen 38/39).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Team,
    Teams(Vec<String>),
    AllHal,
    Public,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub id: String,
    /// Owner team id.
    pub team: String,
    pub title: String,
    pub body: String,
    pub scope: Scope,
}

/// A finding as a viewer may see it.
#[derive(Debug, Clone, PartialEq)]
pub struct FindingView {
    pub id: String,
    pub team: String,
    pub title: String,
    /// None when only the title may be shown.
    pub body: Option<String>,
    pub access: Access,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Viewer {
    pub user: String,
    pub role: Role,
    /// Team ids the viewer belongs to.
    pub teams: Vec<String>,
    /// The team the session is scoped to (ctrl+g switches).
    pub active: String,
}

/// Team ids are lower-case with underscores: "Safety & Align" → "safety".
pub fn team_id(name: &str) -> String {
    let n = name.to_lowercase();
    match n.as_str() {
        "safety & align" | "safety & alignment" | "safety" => "safety".into(),
        _ => n.replace([' ', '-'], "_"),
    }
}

impl Policy {
    pub fn from_toml(s: &str) -> Result<Policy, String> {
        toml::from_str(s).map_err(|e| e.to_string())
    }

    /// The org policy that ships as an example (screens 14 and 37).
    pub fn example() -> Policy {
        Policy::from_toml(include_str!("../assets/policy.example.toml"))
            .expect("example policy parses")
    }

    fn role(&self, r: Role) -> RolePolicy {
        self.role
            .get(&r.label().to_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    pub fn is_sealed(&self, team: &str) -> bool {
        self.team.get(team).is_some_and(|t| t.sealed)
    }

    pub fn is_lead(&self, user: &str) -> bool {
        self.team.values().any(|t| t.lead.as_deref() == Some(user))
    }

    /// Owner → reader access between two teams.
    pub fn access(&self, owner: &str, reader: &str) -> Access {
        if owner == reader {
            return Access::Own;
        }
        // Sealed content never leaves its team; nothing comes back either.
        if self.is_sealed(owner) {
            return Access::None;
        }
        let o = self.team.get(owner);
        if o.is_some_and(|t| t.share_all) {
            return Access::Shared;
        }
        let link = |a: &str, b: &str| {
            self.team
                .get(a)
                .and_then(|t| t.share.get(b))
                .map(String::as_str)
        };
        match (link(owner, reader), link(reader, owner)) {
            (Some("both") | Some("share"), _) | (_, Some("both")) => Access::Shared,
            (Some("request"), _) => Access::TitleOnly,
            _ if self.defaults.cross_team == "allow" => Access::Shared,
            _ => Access::None,
        }
    }

    /// How a viewer sees one finding. Guests only ever see the public shelf.
    pub fn view(&self, v: &Viewer, f: &Finding) -> Access {
        if v.role == Role::Guest {
            return if f.scope == Scope::Public && !self.is_sealed(&f.team) {
                Access::Shared
            } else {
                Access::None
            };
        }
        if self.role(v.role).commons == "none" {
            return Access::None;
        }
        if self.is_sealed(&f.team) {
            // Members of the sealed team see it; nobody else, admins included.
            return if v.teams.contains(&f.team) {
                Access::Own
            } else {
                Access::None
            };
        }
        let scoped = match &f.scope {
            Scope::Public | Scope::AllHal => Access::Shared,
            Scope::Teams(ts) if ts.contains(&v.active) => Access::Shared,
            _ => Access::None,
        };
        // Team-scoped search: what the active team may read.
        self.access(&f.team, &v.active).max(scoped)
    }

    /// Team-scoped search. Hidden findings are dropped entirely, not counted;
    /// title-only ones lose their body.
    pub fn search(&self, v: &Viewer, findings: &[Finding], query: &str) -> Vec<FindingView> {
        let q = query.to_lowercase();
        findings
            .iter()
            .filter_map(|f| {
                let a = self.view(v, f);
                if a == Access::None {
                    return None;
                }
                // Matching on the body of a title-only finding would leak it.
                let hay = if a >= Access::Shared {
                    format!("{} {}", f.title, f.body)
                } else {
                    f.title.clone()
                };
                if !q.is_empty() && !hay.to_lowercase().contains(&q) {
                    return None;
                }
                Some(FindingView {
                    id: f.id.clone(),
                    team: f.team.clone(),
                    title: f.title.clone(),
                    body: (a >= Access::Shared).then(|| f.body.clone()),
                    access: a,
                })
            })
            .collect()
    }

    /// Teams the viewer can switch to (ctrl+g): only their own.
    pub fn switcher(&self, v: &Viewer) -> Vec<String> {
        v.teams.clone()
    }

    /// Teams a viewer may know exist (lists, sharing pickers). Sealed teams
    /// appear by name only to admins and their own members (screen 37:
    /// "admins see the team, not the content").
    pub fn listed_teams(&self, v: &Viewer) -> Vec<String> {
        self.team
            .keys()
            .filter(|t| !self.is_sealed(t) || v.role == Role::Admin || v.teams.contains(t))
            .cloned()
            .collect()
    }

    /// Modes a role may use, in cycle order. A role the policy doesn't name
    /// gets every mode.
    pub fn allowed_modes(&self, r: Role) -> Vec<String> {
        let m = self.role(r).modes;
        if m.is_empty() {
            ["ask", "accept-edits", "plan", "auto"]
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            m
        }
    }

    /// `/admin` is for admins and team leads.
    pub fn can_admin(&self, v: &Viewer) -> bool {
        self.role(v.role).admin || self.is_lead(&v.user)
    }

    /// A tool's rule for this role: allow | ask | deny | sandbox | auto | …
    pub fn tool_rule(&self, r: Role, tool: &str) -> String {
        self.role(r)
            .tools
            .get(tool)
            .cloned()
            .unwrap_or_else(|| "ask".into())
    }

    pub fn model_allowed(&self, r: Role, model: &str) -> bool {
        self.role(r).models.iter().any(|m| {
            m == "*" || m == model || m.strip_suffix('*').is_some_and(|p| model.starts_with(p))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewer(role: Role, teams: &[&str]) -> Viewer {
        Viewer {
            user: "anisha".into(),
            role,
            teams: teams.iter().map(|s| s.to_string()).collect(),
            active: teams.first().map(|s| s.to_string()).unwrap_or_default(),
        }
    }

    fn finding(id: &str, team: &str, scope: Scope) -> Finding {
        Finding {
            id: id.into(),
            team: team.into(),
            title: format!("{team} finding {id}"),
            body: format!("secret details of {id}"),
            scope,
        }
    }

    fn corpus() -> Vec<Finding> {
        vec![
            finding("tok1", "tokenizer", Scope::Team),
            finding("ben1", "benchmark", Scope::Team),
            finding("saf1", "safety", Scope::Team),
            finding("saf2", "safety", Scope::AllHal), // even if mis-scoped: sealed wins
            finding("voi1", "voice", Scope::Team),
            finding("vis1", "vision", Scope::Team),
            finding("pub1", "voice", Scope::Public),
            finding("emb1", "embedding", Scope::Teams(vec!["tokenizer".into()])),
        ]
    }

    #[test]
    fn example_policy_parses_and_matches_screen_37() {
        let p = Policy::example();
        assert_eq!(p.access("tokenizer", "benchmark"), Access::Shared);
        assert_eq!(
            p.access("benchmark", "voice"),
            Access::Shared,
            "Benchmark shares with all"
        );
        assert_eq!(p.access("vision", "voice"), Access::TitleOnly);
        assert_eq!(p.access("agentic", "embedding"), Access::TitleOnly);
        assert_eq!(p.access("embedding", "agentic"), Access::Shared);
        assert_eq!(p.access("voice", "tokenizer"), Access::None, "default deny");
        assert_eq!(p.access("safety", "benchmark"), Access::None, "sealed");
        assert_eq!(p.access("tokenizer", "tokenizer"), Access::Own);
    }

    #[test]
    fn sealed_and_unshared_teams_never_appear_in_search() {
        let p = Policy::example();
        let v = viewer(Role::Researcher, &["tokenizer"]);
        let ids: Vec<String> = p
            .search(&v, &corpus(), "")
            .into_iter()
            .map(|f| f.id)
            .collect();
        assert!(ids.contains(&"tok1".into()) && ids.contains(&"ben1".into()));
        assert!(
            ids.contains(&"emb1".into()),
            "explicitly shared to tokenizer"
        );
        assert!(ids.contains(&"pub1".into()), "public shelf");
        for hidden in ["saf1", "saf2", "voi1", "vis1"] {
            assert!(
                !ids.contains(&hidden.to_string()),
                "{hidden} leaked: {ids:?}"
            );
        }
        // Searching for words from a hidden body finds nothing.
        assert!(p.search(&v, &corpus(), "secret details of saf1").is_empty());
    }

    #[test]
    fn admins_see_the_sealed_team_not_its_content() {
        let p = Policy::example();
        let admin = viewer(Role::Admin, &["platform"]);
        assert!(
            p.search(&admin, &corpus(), "")
                .iter()
                .all(|f| f.team != "safety")
        );
        assert!(p.listed_teams(&admin).contains(&"safety".to_string()));
        let member = viewer(Role::Researcher, &["tokenizer"]);
        assert!(!p.listed_teams(&member).contains(&"safety".to_string()));
        // Safety's own members do see it.
        let safety = viewer(Role::Researcher, &["safety"]);
        assert!(
            p.search(&safety, &corpus(), "")
                .iter()
                .any(|f| f.id == "saf1")
        );
    }

    #[test]
    fn title_only_hides_the_body() {
        let p = Policy::example();
        let v = viewer(Role::Researcher, &["voice"]);
        let r = p.search(&v, &corpus(), "");
        let vis = r
            .iter()
            .find(|f| f.id == "vis1")
            .expect("vision is on request for voice");
        assert_eq!(vis.access, Access::TitleOnly);
        assert_eq!(vis.body, None);
        // A title-only finding can't be found by its body text.
        assert!(p.search(&v, &corpus(), "secret details of vis1").is_empty());
    }

    #[test]
    fn guests_only_see_the_public_shelf() {
        let p = Policy::example();
        let g = viewer(Role::Guest, &["tokenizer"]);
        let ids: Vec<String> = p
            .search(&g, &corpus(), "")
            .into_iter()
            .map(|f| f.id)
            .collect();
        assert_eq!(ids, vec!["pub1".to_string()]);
    }

    #[test]
    fn interns_only_ask_and_seniors_get_auto() {
        let p = Policy::example();
        assert_eq!(p.allowed_modes(Role::Intern), vec!["ask".to_string()]);
        for r in [Role::Researcher, Role::Engineer, Role::Admin] {
            assert!(p.allowed_modes(r).contains(&"auto".to_string()), "{r:?}");
        }
        assert_eq!(
            p.allowed_modes(Role::Guest)[0],
            "auto",
            "guests start in auto"
        );
        assert_eq!(
            Policy::default().allowed_modes(Role::Intern).len(),
            4,
            "no policy, no limits"
        );
    }

    #[test]
    fn roles_gate_tools_models_and_admin() {
        let p = Policy::example();
        assert_eq!(p.tool_rule(Role::Intern, "bash"), "ask");
        assert_eq!(p.tool_rule(Role::Intern, "computer_use"), "deny");
        assert!(p.model_allowed(Role::Intern, "claude-haiku-5-5"));
        assert!(!p.model_allowed(Role::Intern, "claude-opus-5-5"));
        assert!(p.model_allowed(Role::Intern, "local:gemma"));
        assert!(p.model_allowed(Role::Admin, "anything"));
        assert!(p.can_admin(&viewer(Role::Admin, &["platform"])));
        assert!(!p.can_admin(&viewer(Role::Researcher, &["nlp"])));
        let mut lead = viewer(Role::Engineer, &["tokenizer"]);
        lead.user = "kiran".into();
        assert!(p.can_admin(&lead), "team leads get /admin");
        assert_eq!(p.switcher(&lead), vec!["tokenizer".to_string()]);
        assert_eq!(team_id("Safety & Align"), "safety");
        assert_eq!(team_id("Project Dev"), "project_dev");
    }
}
