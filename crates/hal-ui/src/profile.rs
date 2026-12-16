//! The user's profile, chosen at first boot and changed any time with
//! `hal setup`: which plan is active (individual or organization) and how HAL
//! looks. Stored by `hal-cli` in `~/.config/hal/profile.toml`; this module
//! only parses and prints it, so the rest of HAL gets typed values
//! (findings/10 R8).
//!
//! Individual and organization each keep their own connection and their own
//! database: switching changes which one is active, never mixes them, and
//! the org connection is remembered while you work alone.
//!
//! ```toml
//! mode = "organization"                     # the active plan: individual | organization
//! theme = "light"                           # dark | light
//! accent = "violet"                         # a preset name or "#RRGGBB"
//! [organization]
//! server = "https://hal.acme.internal"      # your org's HAL server (hald)
//! ```

use crate::theme::{Shade, Theme, accent_label, parse_accent};
use serde::Deserialize;

/// Which plan is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Plan {
    /// One person, one machine: local database, no restrictions.
    #[default]
    Individual,
    /// A member of an organization whose HAL server (`hald`) runs on the
    /// org's own machines. Roles and visibility come from that server.
    Organization,
}

impl Plan {
    pub fn parse(s: &str) -> Option<Plan> {
        match s.trim().to_ascii_lowercase().as_str() {
            "individual" | "solo" | "personal" => Some(Plan::Individual),
            "organization" | "organisation" | "org" => Some(Plan::Organization),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Plan::Individual => "individual",
            Plan::Organization => "organization",
        }
    }
}

/// The active plan with what it connects to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deployment {
    Individual,
    /// `server` is None until the user joins (`hal login` / an invite).
    Organization {
        server: Option<String>,
    },
}

impl Deployment {
    pub fn is_org(&self) -> bool {
        matches!(self, Deployment::Organization { .. })
    }

    /// This plan's own data folder under HAL's data dir: `individual/`, or
    /// `orgs/<server host>/` (one per org, so two orgs never share data).
    pub fn data_subdir(&self) -> String {
        match self {
            Deployment::Individual => "individual".into(),
            Deployment::Organization { server: None } => "orgs/unjoined".into(),
            Deployment::Organization { server: Some(u) } => {
                let host = u.split("://").nth(1).unwrap_or(u);
                let safe: String = host
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                format!("orgs/{safe}")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub plan: Plan,
    /// The org connection, kept while the individual plan is active.
    pub org_server: Option<String>,
    pub theme: Theme,
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            plan: Plan::Individual,
            org_server: None,
            theme: Theme::default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    mode: String,
    theme: Option<String>,
    accent: Option<String>,
    #[serde(default)]
    organization: RawOrg,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RawOrg {
    server: Option<String>,
}

impl Profile {
    pub fn deployment(&self) -> Deployment {
        match self.plan {
            Plan::Individual => Deployment::Individual,
            Plan::Organization => Deployment::Organization {
                server: self.org_server.clone(),
            },
        }
    }

    pub fn from_toml(s: &str) -> Result<Profile, String> {
        let r: Raw = toml::from_str(s).map_err(|e| e.to_string())?;
        let plan = Plan::parse(&r.mode).ok_or(format!(
            "mode must be \"individual\" or \"organization\", not {:?}",
            r.mode
        ))?;
        let org_server = match r.organization.server {
            Some(u) => Some(
                parse_invite(&u)
                    .map(|(srv, _)| srv)
                    .ok_or(format!("[organization] server {u:?} isn't an http(s) URL"))?,
            ),
            None => None,
        };
        let shade = match r.theme.as_deref() {
            None => Shade::Dark,
            Some(t) => Shade::parse(t).ok_or(format!("theme must be dark or light, not {t:?}"))?,
        };
        let accent = match r.accent.as_deref() {
            None => Theme::default().accent,
            Some(a) => {
                parse_accent(a).ok_or(format!("accent {a:?} isn't a preset name or #RRGGBB"))?
            }
        };
        Ok(Profile {
            plan,
            org_server,
            theme: Theme { shade, accent },
        })
    }

    pub fn to_toml(&self) -> String {
        let mut s = String::from("# Written by `hal setup`; run it again to change these.\n");
        s.push_str(&format!("mode = \"{}\"\n", self.plan.label()));
        s.push_str(&format!("theme = \"{}\"\n", self.theme.shade.label()));
        s.push_str(&format!(
            "accent = \"{}\"\n",
            accent_label(self.theme.accent)
        ));
        if let Some(u) = &self.org_server {
            s.push_str(&format!("\n[organization]\nserver = {}\n", toml_str(u)));
        }
        s
    }

    /// The status-bar badge.
    pub fn badge(&self) -> String {
        match self.plan {
            Plan::Individual => "HAL".into(),
            Plan::Organization => "HAL org".into(),
        }
    }
}

fn toml_str(s: &str) -> String {
    let esc: String = s
        .chars()
        .flat_map(|c| match c {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if c.is_control() => vec![],
            c => vec![c],
        })
        .collect();
    format!("\"{esc}\"")
}

/// An invite link from an org admin: `https://hal.acme.internal/join/CODE`.
/// Returns (server, code). A bare server URL gives (server, None): the user
/// then signs in with device login.
pub fn parse_invite(s: &str) -> Option<(String, Option<String>)> {
    let s = s.trim();
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))?;
    let scheme = &s[..s.len() - rest.len()];
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    let server = format!("{scheme}{host}");
    let path = path.trim_end_matches('/');
    match path.strip_prefix("join/") {
        Some(code) if is_code(code) => Some((server, Some(code.to_ascii_uppercase()))),
        Some(_) => None,
        None if path.is_empty() => Some((server, None)),
        None => None,
    }
}

fn is_code(c: &str) -> bool {
    !c.is_empty() && c.len() <= 64 && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ACCENTS;

    #[test]
    fn round_trip() {
        for p in [
            Profile::default(),
            Profile {
                plan: Plan::Organization,
                org_server: Some("https://hal.acme.internal".into()),
                theme: Theme {
                    shade: Shade::Light,
                    accent: ACCENTS[2].1,
                },
            },
            // Individual active, org connection remembered.
            Profile {
                plan: Plan::Individual,
                org_server: Some("http://10.0.0.5:8787".into()),
                theme: Theme {
                    shade: Shade::Dark,
                    accent: crate::term::Rgb(1, 2, 3),
                },
            },
        ] {
            assert_eq!(Profile::from_toml(&p.to_toml()), Ok(p));
        }
    }

    #[test]
    fn rejects_bad_profiles() {
        assert!(Profile::from_toml("mode = \"team\"").is_err());
        assert!(Profile::from_toml("mode = \"individual\"\ntheme = \"blue\"").is_err());
        assert!(Profile::from_toml("mode = \"individual\"\naccent = \"#12\"").is_err());
        assert!(Profile::from_toml("mode = \"individual\"\ncolour = \"x\"").is_err());
        assert!(
            Profile::from_toml("mode = \"org\"\n[organization]\nserver = \"ftp://x\"").is_err()
        );
    }

    #[test]
    fn each_plan_has_its_own_data() {
        let mut p = Profile {
            plan: Plan::Organization,
            org_server: Some("https://hal.acme.internal:8443".into()),
            theme: Theme::default(),
        };
        assert_eq!(p.deployment().data_subdir(), "orgs/hal.acme.internal_8443");
        p.plan = Plan::Individual;
        assert_eq!(p.deployment().data_subdir(), "individual");
        assert_eq!(p.badge(), "HAL");
    }

    #[test]
    fn invites() {
        assert_eq!(
            parse_invite("https://hal.acme.internal/join/abcd-efgh-jklm"),
            Some((
                "https://hal.acme.internal".into(),
                Some("ABCD-EFGH-JKLM".into())
            ))
        );
        assert_eq!(
            parse_invite(" http://10.0.0.5:8787/ "),
            Some(("http://10.0.0.5:8787".into(), None))
        );
        assert_eq!(parse_invite("hal.acme.internal/join/X"), None);
        assert_eq!(parse_invite("https://h/join/a b"), None);
        assert_eq!(parse_invite("https://h/other"), None);
    }
}
