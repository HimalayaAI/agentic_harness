//! The `[helpers]` section: another model for `/batch` helpers that only
//! read. It decides where code is sent, so only the user's own config sets
//! it, and with a backend or connection of its own nothing about that server
//! comes from the repo's config either.

use crate::access::Access;
use crate::config::{self, FileConfig, HelpersCfg};
use crate::{RunArgs, build_provider, require_provider};
use anyhow::{Context, Result};
use hal_core::delegate::HelperLane;
use std::time::Duration;

/// A server that doesn't answer must not hold up the start of a session.
const CONNECT: Duration = Duration::from_secs(10);

/// The lane `[helpers]` asks for: None when it's unset, or a note saying why
/// helpers stay on the main model.
pub async fn connect(
    args: &RunArgs,
    cfg: &FileConfig,
    access: &Access,
) -> Result<Option<HelperLane>, String> {
    let h = &cfg.helpers;
    if h.is_empty() {
        return Ok(None);
    }
    let built = tokio::time::timeout(CONNECT, build(args, cfg, access))
        .await
        .unwrap_or_else(|_| Err(anyhow::anyhow!("no answer in {}s", CONNECT.as_secs())));
    built.map(Some).map_err(|e| {
        format!(
            "helpers use the main model: couldn't use {} from [helpers] ({e:#})",
            describe(h)
        )
    })
}

async fn build(args: &RunArgs, cfg: &FileConfig, access: &Access) -> Result<HelperLane> {
    let h = &cfg.helpers;
    let follows_main = h.follows_main();
    let mut a = args.clone();
    let user;
    let cfg = if follows_main {
        a.model = h.model.clone();
        cfg
    } else {
        a.provider = h.provider.clone();
        a.backend = h.backend.clone();
        a.model = h.model.clone();
        a.base_url = None;
        user = config::load_user().context("reading your config")?;
        &user
    };
    if a.provider.is_some() {
        require_provider(access, true, None)?;
    }
    let (provider, model) = build_provider(&a, cfg, false).await?;
    require_provider(access, a.provider.is_some(), Some(provider.kind()))?;
    let effort = args
        .effort
        .clone()
        .or_else(|| cfg.anthropic.effort.clone())
        .or(Some("medium".into()));
    Ok(HelperLane::new(provider, model, effort, follows_main))
}

fn describe(h: &HelpersCfg) -> String {
    let server = h.provider.as_ref().or(h.backend.as_ref());
    match (server, &h.model) {
        (Some(s), Some(m)) => format!("{m} on {s}"),
        (Some(s), None) => s.clone(),
        (None, m) => m.clone().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hal_proto::functions::Grant;

    fn cfg(backend: Option<&str>, provider: Option<&str>, model: Option<&str>) -> FileConfig {
        let s = |v: Option<&str>| v.map(str::to_string);
        FileConfig {
            helpers: HelpersCfg {
                backend: s(backend),
                provider: s(provider),
                model: s(model),
            },
            ..Default::default()
        }
    }

    /// The main model's server, which nothing listens on.
    fn args() -> RunArgs {
        RunArgs {
            backend: Some("local".into()),
            base_url: Some("http://127.0.0.1:9/v1".into()),
            model: Some("big".into()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn off_unless_configured_and_a_model_alone_stays_on_the_main_server() {
        let me = Access::individual();
        assert!(
            connect(&args(), &cfg(None, None, None), &me)
                .await
                .unwrap()
                .is_none()
        );
        let l = connect(&args(), &cfg(None, None, Some("small")), &me)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((l.model.as_str(), l.follows_main), ("small", true));
        assert!(l.provider.label().contains("127.0.0.1:9"));
    }

    #[tokio::test]
    async fn role_rules_and_bad_settings_fall_back_with_a_note() {
        let mut org = Access::individual();
        org.org = true;
        org.role = Some("intern".into());
        org.grants.insert("local_models".into(), Grant::Off);
        org.grants.insert("eco".into(), Grant::Off);
        for (c, why) in [
            (cfg(None, None, Some("small")), "`local_models`"),
            (cfg(None, Some("lab"), None), "`eco`"),
        ] {
            let e = connect(&args(), &c, &org).await.err().unwrap();
            assert!(e.starts_with("helpers use the main model"), "{e}");
            assert!(e.contains(why), "{e}");
        }
        let c = cfg(Some("nope"), None, Some("m"));
        let e = connect(&args(), &c, &Access::individual()).await;
        assert!(e.err().unwrap().contains("m on nope"));
    }
}
