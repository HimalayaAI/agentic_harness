//! What this session may use (findings/10 R2: enforced in code).
//!
//! - Individual plan (or no profile yet): every function is on.
//! - Organization plan: the role's grants from the org server
//!   (`/v1/hal/me`), cached in the org's data dir so work continues offline.
//!   With no server reply and no cache, a built-in role (from the login) gets
//!   its defaults; a custom role can't start until the server is reachable,
//!   because we don't guess what an org granted.
//!
//! `hald` enforces the server functions on every request. Client functions
//! (shell, edits, network, MCP, adapters, the Claude Code engine, evals) are
//! enforced here: tools a role can't use are never registered, so the model
//! never sees them. That is policy on the member's own machine, not a
//! security boundary against its owner.

use anyhow::{Result, bail};
use hal_proto::functions::{self, Grant};
use hal_ui::profile::Deployment;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct Access {
    pub org: bool,
    pub role: Option<String>,
    pub grants: BTreeMap<String, Grant>,
    /// "individual" | "server" | "cache" | "defaults"
    pub source: &'static str,
}

impl Access {
    pub fn individual() -> Self {
        Access {
            org: false,
            role: None,
            grants: functions::all_on(),
            source: "individual",
        }
    }

    pub fn can(&self, f: &str) -> bool {
        self.grants.get(f).is_some_and(|g| g.allowed())
    }

    pub fn visible(&self, f: &str) -> bool {
        self.grants.get(f).is_some_and(|g| g.visible())
    }

    /// Function ids the role hides (the TUI hides their commands).
    pub fn hidden(&self) -> Vec<String> {
        functions::FUNCTIONS
            .iter()
            .filter(|f| !self.visible(f.id))
            .map(|f| f.id.to_string())
            .collect()
    }

    /// Refuse a whole command a role can't use.
    pub fn require(&self, f: &str, what: &str) -> Result<()> {
        if self.can(f) {
            return Ok(());
        }
        let role = self.role.as_deref().unwrap_or("?");
        bail!("{what} is turned off for your org role ({role}); ask an org admin (function `{f}`)")
    }

    /// Visible-but-off functions, for a startup note.
    pub fn off_list(&self) -> Vec<&'static str> {
        functions::FUNCTIONS
            .iter()
            .filter(|f| self.grants.get(f.id) == Some(&Grant::Off))
            .map(|f| f.label)
            .collect()
    }
}

fn cache_path(d: &Deployment) -> Option<std::path::PathBuf> {
    crate::profile::data_dir(d).map(|p| p.join("grants.json"))
}

static LAST: std::sync::Mutex<Option<Access>> = std::sync::Mutex::new(None);

/// The access the last `resolve` produced (so the TUI needn't ask again).
pub fn last() -> Option<Access> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Resolve access for this session (and remember it for `last`).
pub async fn resolve(team: Option<&crate::gateway::TeamState>) -> Result<Access> {
    let a = resolve_inner(team).await?;
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(a.clone());
    Ok(a)
}

/// Resolve access for this session. `team` is the `/v1/hal/me` reply when
/// the caller already has it (job runs fetch it as the job's owner).
async fn resolve_inner(team: Option<&crate::gateway::TeamState>) -> Result<Access> {
    let d = match crate::profile::load()? {
        None => return Ok(Access::individual()),
        Some(p) => p.deployment(),
    };
    if !d.is_org() {
        return Ok(Access::individual());
    }
    let fetched;
    let team = match team {
        Some(t) => Some(t),
        None => {
            fetched = crate::gateway::team_state().await;
            fetched.as_ref()
        }
    };
    let cache = cache_path(&d);
    if let Some(t) = team
        && let Some(g) = &t.grants
    {
        if let Some(c) = &cache {
            let _ = std::fs::create_dir_all(c.parent().unwrap());
            let _ = std::fs::write(
                c,
                serde_json::to_vec(&serde_json::json!({"role": t.role, "grants": g}))
                    .unwrap_or_default(),
            );
        }
        return Ok(Access {
            org: true,
            role: t.role.clone(),
            grants: complete(g, t.role.as_deref()),
            source: "server",
        });
    }
    if let Some(v) = cache
        .and_then(|c| std::fs::read(c).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        && let Ok(g) = serde_json::from_value::<BTreeMap<String, Grant>>(v["grants"].clone())
    {
        let role = v["role"].as_str().map(str::to_string);
        return Ok(Access {
            org: true,
            grants: complete(&g, role.as_deref()),
            role,
            source: "cache",
        });
    }
    let role = crate::gateway::load_credentials().map(|c| c.role);
    match role.as_deref() {
        Some(r) if functions::BUILTIN_ROLES.contains(&r) => Ok(Access {
            org: true,
            grants: functions::effective(r, &Default::default()),
            role,
            source: "defaults",
        }),
        Some(r) => bail!(
            "can't reach your org's server to load what role {r} may use; try again when it's reachable, or work alone with `hal setup --mode individual`"
        ),
        // Org plan but not signed in yet: nothing org-side works anyway; the
        // member role's defaults keep local work possible.
        None => Ok(Access {
            org: true,
            grants: functions::effective("member", &Default::default()),
            role: None,
            source: "defaults",
        }),
    }
}

/// Fill in functions the server didn't send (an older server) with the
/// role's defaults, so every known function has a grant.
fn complete(g: &BTreeMap<String, Grant>, role: Option<&str>) -> BTreeMap<String, Grant> {
    functions::effective(role.unwrap_or(""), g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn individual_can_do_everything_and_require_explains() {
        let a = Access::individual();
        assert!(functions::FUNCTIONS.iter().all(|f| a.can(f.id)));
        let mut org = Access {
            org: true,
            role: Some("intern".into()),
            grants: functions::effective("intern", &functions::parse_overrides(["eval=off"])),
            source: "server",
        };
        let e = org.require("eval", "hal eval").unwrap_err().to_string();
        assert!(e.contains("intern") && e.contains("`eval`"), "{e}");
        assert_eq!(org.off_list(), ["Evals"]);
        org.grants.insert("eval".into(), Grant::On);
        assert!(org.require("eval", "hal eval").is_ok());
    }
}
