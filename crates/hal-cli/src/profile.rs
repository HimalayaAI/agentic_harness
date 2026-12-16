//! The profile file (`~/.config/hal/profile.toml`) and `hal setup`.
//!
//! Individual and organization each keep their own connection and data:
//! - individual: no server; data in `<data dir>/hal/individual/`;
//! - organization: credentials in `~/.config/hal/orgs/<host>/credentials`
//!   (one per org server), data in `<data dir>/hal/orgs/<host>/`.
//!
//! Switching plans changes which one is active and never mixes them.

use anyhow::{Context, Result, bail};
use clap::Args;
use hal_ui::profile::{Deployment, Plan, Profile, parse_invite};
use hal_ui::theme::{Shade, parse_accent};
use std::path::PathBuf;

pub fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("hal").join("profile.toml"))
}

/// The saved profile, or None before first boot. A broken file is an error
/// (we never silently fall back to a different plan).
pub fn load() -> Result<Option<Profile>> {
    let Some(p) = path() else { return Ok(None) };
    match std::fs::read_to_string(&p) {
        Ok(s) => Profile::from_toml(&s)
            .map(Some)
            .map_err(|e| anyhow::anyhow!("{}: {e} (fix it, or run `hal setup`)", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn save(p: &Profile) -> Result<PathBuf> {
    let f = path().context("no config directory")?;
    std::fs::create_dir_all(f.parent().unwrap())?;
    let tmp = f.with_extension("toml.tmp");
    std::fs::write(&tmp, p.to_toml())?;
    std::fs::rename(&tmp, &f)?;
    Ok(f)
}

/// This plan's own data folder (created on demand by its users).
pub fn data_dir(d: &Deployment) -> Option<PathBuf> {
    dirs::data_dir().map(|b| b.join("hal").join(d.data_subdir()))
}

/// A plan's own config dir (its connections and their keys live here).
pub fn config_dir(d: &Deployment) -> Option<PathBuf> {
    dirs::config_dir().map(|b| b.join("hal").join(d.data_subdir()))
}

/// The current plan (individual when there's no profile yet).
pub fn current() -> Deployment {
    load()
        .ok()
        .flatten()
        .map(|p| p.deployment())
        .unwrap_or(Deployment::Individual)
}

/// Where an org server's credentials live.
pub fn org_credentials_path(server: &str) -> Option<PathBuf> {
    let sub = Deployment::Organization {
        server: Some(server.trim_end_matches('/').to_string()),
    }
    .data_subdir();
    dirs::config_dir().map(|d| d.join("hal").join(sub).join("credentials"))
}

/// Apply the saved theme for this process (no-op before first boot).
pub fn apply_theme() {
    if let Ok(Some(p)) = load() {
        hal_ui::theme::set(p.theme);
    }
}

/// After `hal login` to `server`: make the organization plan active with
/// that server, keeping the theme. Returns a note when the plan changed.
pub fn joined(server: &str) -> Result<Option<String>> {
    let before = load()?;
    let mut p = before.clone().unwrap_or_default();
    p.plan = Plan::Organization;
    p.org_server = Some(server.trim_end_matches('/').to_string());
    if before.as_ref() == Some(&p) {
        return Ok(None);
    }
    save(&p)?;
    Ok(Some(match before.map(|b| b.plan) {
        Some(Plan::Individual) => format!(
            "switched to the organization plan ({server}); your individual data is kept: `hal setup --mode individual` switches back"
        ),
        _ => format!("organization plan: {server}"),
    }))
}

#[derive(Args, Debug, Default)]
pub struct SetupArgs {
    /// individual | organization. Without any flag, setup is interactive.
    #[arg(long)]
    pub mode: Option<String>,
    /// An invite link from your admin: https://<server>/join/<CODE>.
    #[arg(long, conflicts_with = "server")]
    pub invite: Option<String>,
    /// Your org's HAL server, to sign in later with `hal login`.
    #[arg(long)]
    pub server: Option<String>,
    /// dark | light
    #[arg(long)]
    pub theme: Option<String>,
    /// turquoise | blue | violet | green | amber | rose | #RRGGBB
    #[arg(long)]
    pub accent: Option<String>,
    /// Skip the boot logo before the interactive setup.
    #[arg(long)]
    pub no_intro: bool,
}

impl SetupArgs {
    fn any(&self) -> bool {
        self.mode.is_some()
            || self.invite.is_some()
            || self.server.is_some()
            || self.theme.is_some()
            || self.accent.is_some()
    }
}

/// Apply flags to `base`. Returns the profile and an invite code to redeem.
pub fn from_flags(base: Profile, a: &SetupArgs) -> Result<(Profile, Option<String>)> {
    let mut p = base;
    let mut code = None;
    if let Some(m) = &a.mode {
        p.plan = Plan::parse(m)
            .with_context(|| format!("--mode {m}: use individual or organization"))?;
    }
    if let Some(link) = a.invite.as_deref().or(a.server.as_deref()) {
        let (server, c) = parse_invite(link)
            .with_context(|| format!("{link}: not an invite link or http(s) server address"))?;
        if a.mode.is_none() {
            p.plan = Plan::Organization;
        } else if p.plan == Plan::Individual {
            bail!("--invite/--server only make sense with --mode organization");
        }
        if a.server.is_some() && c.is_some() {
            bail!("that's an invite link: pass it with --invite");
        }
        p.org_server = Some(server);
        code = c;
    }
    if let Some(t) = &a.theme {
        p.theme.shade =
            Shade::parse(t).with_context(|| format!("--theme {t}: use dark or light"))?;
    }
    if let Some(c) = &a.accent {
        p.theme.accent =
            parse_accent(c).with_context(|| format!("--accent {c}: a preset name or #RRGGBB"))?;
    }
    Ok((p, code))
}

/// `hal setup`: interactive on a terminal with no flags, else from flags.
pub async fn setup(a: SetupArgs) -> Result<i32> {
    use std::io::IsTerminal;
    let current = load().unwrap_or(None);
    let (profile, code) = if a.any() {
        from_flags(current.clone().unwrap_or_default(), &a)?
    } else if std::io::stdout().is_terminal() && std::io::stdin().is_terminal() {
        match hal_tui::showcase::setup(current.clone(), !a.no_intro, "").await? {
            Some(r) => r,
            None => {
                println!("setup cancelled; nothing changed");
                return Ok(0);
            }
        }
    } else {
        bail!("not a terminal: pass flags, e.g. `hal setup --mode individual --theme dark`");
    };
    finish(current, profile, code).await
}

/// Save the profile and, for an invite, join the org.
pub async fn finish(before: Option<Profile>, p: Profile, code: Option<String>) -> Result<i32> {
    let f = save(&p)?;
    hal_ui::theme::set(p.theme);
    println!(
        "{} plan · {} theme · {} accent · saved to {}",
        p.plan.label(),
        p.theme.shade.label(),
        hal_ui::theme::accent_label(p.theme.accent),
        f.display()
    );
    if let Some(d) = data_dir(&p.deployment()) {
        println!("this plan's data: {}", d.display());
    }
    if before.as_ref().is_some_and(|b| b.plan != p.plan) {
        println!("each plan keeps its own connection and data; switching back restores it");
    }
    match (&p.deployment(), code) {
        (Deployment::Organization { server: Some(s) }, Some(code)) => {
            crate::gateway::login_invite(s, &code).await
        }
        (Deployment::Organization { server: Some(s) }, None) => {
            if crate::gateway::load_credentials().is_none() {
                println!("sign in to your org: hal login {s}");
            }
            Ok(0)
        }
        (Deployment::Organization { server: None }, _) => {
            println!(
                "join your org later: hal login <server> --invite <code>, or hal setup --invite <link>"
            );
            Ok(0)
        }
        (Deployment::Individual, _) => Ok(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags() {
        let a = SetupArgs {
            invite: Some("https://hal.acme.internal/join/ABCD".into()),
            theme: Some("light".into()),
            ..Default::default()
        };
        let (p, code) = from_flags(Profile::default(), &a).unwrap();
        assert_eq!(p.plan, Plan::Organization);
        assert_eq!(p.org_server.as_deref(), Some("https://hal.acme.internal"));
        assert_eq!(code.as_deref(), Some("ABCD"));
        assert_eq!(p.theme.shade, Shade::Light);
        // Switching back keeps the org server for later.
        let back = SetupArgs {
            mode: Some("individual".into()),
            ..Default::default()
        };
        let (q, _) = from_flags(p, &back).unwrap();
        assert_eq!(q.plan, Plan::Individual);
        assert_eq!(q.org_server.as_deref(), Some("https://hal.acme.internal"));
        // Contradictions are refused.
        let bad = SetupArgs {
            mode: Some("individual".into()),
            server: Some("https://x".into()),
            ..Default::default()
        };
        assert!(from_flags(Profile::default(), &bad).is_err());
    }
}
