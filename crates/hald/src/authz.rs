//! Authorization decisions in Cedar (findings/00 §9).
//!
//! The gateway asks one question per request: may this principal take this
//! action? Handlers never check roles themselves. The policies live in
//! `policies/hal.cedar` (built in) or the file named by `HALD_POLICY`, so a
//! org can tighten them without a rebuild. Cedar is deny-by-default, and a
//! `forbid` always beats a `permit`.

use crate::db::Principal;
use cedar_policy::{
    Authorizer, Context, Decision, Entities, EntityUid, PolicySet, Request, RestrictedExpression,
};
use std::str::FromStr;

/// The built-in policy set.
pub const DEFAULT_POLICY: &str = include_str!("../policies/hal.cedar");

/// What a request wants to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Call Claude through the gateway (`/v1/messages`, `count_tokens`).
    UseClaude,
    /// The admin API and the console's admin pages.
    Admin,
    /// Upload session logs to the session store.
    SyncSession,
    /// Search and read the Commons (RLS decides which findings).
    CommonsRead,
    /// Save to the Commons.
    CommonsWrite,
    /// Create, list and trigger jobs; follow runs.
    UseJobs,
    /// Claim and execute job runs (runner machines).
    RunJobs,
}

impl Action {
    /// The function (hal_proto::functions) an org role must grant.
    pub fn function(self) -> &'static str {
        match self {
            Action::UseClaude => "claude",
            Action::Admin => "admin",
            Action::SyncSession => "sessions.sync",
            Action::CommonsRead => "commons.read",
            Action::CommonsWrite => "commons.write",
            Action::UseJobs => "jobs",
            Action::RunJobs => "jobs.run",
        }
    }

    fn uid(self) -> EntityUid {
        let name = match self {
            Action::UseClaude => "use_claude",
            Action::Admin => "admin",
            Action::SyncSession => "sync_session",
            Action::CommonsRead => "commons_read",
            Action::CommonsWrite => "commons_write",
            Action::UseJobs => "use_jobs",
            Action::RunJobs => "run_jobs",
        };
        EntityUid::from_str(&format!(r#"Hal::Action::"{name}""#)).expect("action uid")
    }
}

pub struct Authz {
    policies: PolicySet,
}

impl Authz {
    /// The policy from `HALD_POLICY`, or the built-in one.
    pub fn from_env() -> anyhow::Result<Self> {
        match std::env::var("HALD_POLICY") {
            Ok(path) => {
                let src = std::fs::read_to_string(&path)
                    .map_err(|e| anyhow::anyhow!("HALD_POLICY {path}: {e}"))?;
                Self::new(&src)
            }
            Err(_) => Self::new(DEFAULT_POLICY),
        }
    }

    pub fn new(src: &str) -> anyhow::Result<Self> {
        let policies =
            PolicySet::from_str(src).map_err(|e| anyhow::anyhow!("cedar policy: {e}"))?;
        Ok(Self { policies })
    }

    /// Decide. Any error building the request counts as a deny.
    pub fn allows(&self, p: &Principal, action: Action) -> bool {
        let Ok(user) = EntityUid::from_str(&format!(r#"Hal::User::"{}""#, p.user_id)) else {
            return false;
        };
        let Ok(team) = EntityUid::from_str(&format!(r#"Hal::Team::"{}""#, p.team_id)) else {
            return false;
        };
        let allowed = p
            .grants
            .iter()
            .filter(|(_, g)| g.allowed())
            .map(|(f, _)| RestrictedExpression::new_string(f.clone()));
        let attrs = [
            ("role", RestrictedExpression::new_string(p.role.clone())),
            ("functions", RestrictedExpression::new_set(allowed)),
            (
                "claude_access",
                RestrictedExpression::new_bool(p.claude_access),
            ),
        ];
        let Ok(entity) = cedar_policy::Entity::new(
            user.clone(),
            attrs.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            [team.clone()].into_iter().collect(),
        ) else {
            return false;
        };
        let team_entity = cedar_policy::Entity::new_no_attrs(team.clone(), Default::default());
        let Ok(entities) = Entities::from_entities([entity, team_entity], None) else {
            return false;
        };
        let Ok(ctx) = Context::from_pairs([(
            "function".to_string(),
            RestrictedExpression::new_string(action.function().to_string()),
        )]) else {
            return false;
        };
        let Ok(req) = Request::new(user, action.uid(), team, ctx, None) else {
            return false;
        };
        Authorizer::new()
            .is_authorized(&req, &self.policies, &entities)
            .decision()
            == Decision::Allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn who(role: &str, claude: bool) -> Principal {
        Principal {
            grants: hal_proto::functions::effective(role, &Default::default()),
            user_id: Uuid::new_v4(),
            email: format!("{role}@lab"),
            role: role.into(),
            team_id: Uuid::new_v4(),
            team: "nlp".into(),
            token_id: Uuid::new_v4(),
            claude_access: claude,
            account_expires_at: None,
            team_sealed: false,
        }
    }

    /// The policy matrix (findings/00 §12 week 3 exit: 100% of cells).
    #[test]
    fn policy_matrix() {
        let a = Authz::new(DEFAULT_POLICY).unwrap();
        use Action::*;
        // (role, claude_access, action, allowed)
        let cells = [
            ("admin", true, UseClaude, true),
            ("admin", true, Admin, true),
            ("admin", true, SyncSession, true),
            ("member", true, UseClaude, true),
            ("member", true, Admin, false),
            ("member", true, SyncSession, true),
            ("member", false, UseClaude, false),
            ("guest", false, UseClaude, false),
            ("guest", true, UseClaude, true),
            ("guest", true, Admin, false),
            ("guest", false, SyncSession, false),
            ("guest", true, SyncSession, false),
            ("member", false, CommonsRead, true),
            ("member", false, CommonsWrite, true),
            ("admin", false, CommonsWrite, true),
            // Guests read the org-wide shelf (RLS), never write.
            ("guest", false, CommonsRead, true),
            ("guest", true, CommonsWrite, false),
            ("intern?", true, CommonsRead, false),
            ("member", false, UseJobs, true),
            ("member", true, RunJobs, false),
            ("guest", true, UseJobs, false),
            ("runner", false, RunJobs, true),
            // A runner token can't do anything else, not even spend: runs
            // use the token minted for the job's owner.
            ("runner", true, UseClaude, false),
            ("runner", false, Admin, false),
            ("runner", false, UseJobs, false),
            ("runner", false, CommonsRead, false),
            ("runner", false, SyncSession, false),
            // A role the policy doesn't know gets nothing.
            ("intern?", true, Admin, false),
            ("intern?", false, SyncSession, false),
        ];
        for (role, claude, act, want) in cells {
            assert_eq!(
                a.allows(&who(role, claude), act),
                want,
                "{role} claude={claude} {act:?}"
            );
        }
    }

    #[test]
    fn a_tightened_policy_takes_effect_without_code_changes() {
        let src = format!(
            "{DEFAULT_POLICY}\nforbid(principal, action == Hal::Action::\"use_claude\", resource) when {{ principal.role == \"member\" }};"
        );
        let a = Authz::new(&src).unwrap();
        assert!(!a.allows(&who("member", true), Action::UseClaude));
        assert!(a.allows(&who("admin", true), Action::UseClaude));
    }

    /// Org roles: a custom role gets exactly what the org granted it, and
    /// the guest and runner floors hold whatever a role says.
    #[test]
    fn custom_roles_and_floors() {
        use hal_proto::functions::{Grant, effective, parse_overrides};
        let a = Authz::new(DEFAULT_POLICY).unwrap();
        let mut intern = who("intern", true);
        intern.grants = effective("intern", &parse_overrides(["claude=on", "commons.read=on"]));
        assert!(a.allows(&intern, Action::UseClaude));
        assert!(a.allows(&intern, Action::CommonsRead));
        assert!(!a.allows(&intern, Action::CommonsWrite));
        assert!(!a.allows(&intern, Action::Admin));
        // Claude still needs the account's own Claude access.
        intern.claude_access = false;
        assert!(!a.allows(&intern, Action::UseClaude));
        // An org admin can't grant a guest administration or Commons writes.
        let mut g = who("guest", true);
        g.grants.insert("admin".into(), Grant::On);
        g.grants.insert("commons.write".into(), Grant::On);
        assert!(!a.allows(&g, Action::Admin));
        assert!(!a.allows(&g, Action::CommonsWrite));
        // A role that turns a built-in default off takes effect.
        let mut m = who("member", true);
        m.grants.insert("jobs".into(), Grant::Off);
        assert!(!a.allows(&m, Action::UseJobs));
        // A custom admin role administers.
        let mut ops = who("ops-admin", false);
        ops.grants = effective("ops-admin", &parse_overrides(["admin=on"]));
        assert!(a.allows(&ops, Action::Admin));
    }

    #[test]
    fn a_broken_policy_is_refused_at_startup() {
        assert!(Authz::new("permit(principal, action, resource) when { nope").is_err());
    }
}
