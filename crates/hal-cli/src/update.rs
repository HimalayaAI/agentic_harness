//! `hal update`: self-update from signed releases (findings/00 §14:
//! dist + self-update + minisign).
//!
//! The release manifest (`latest.json`) lists one binary per target with its
//! sha256 and a minisign signature. An update is installed only if the
//! hash matches *and* the signature verifies against the public key the
//! user pinned (`[update] pubkey`): without a pinned key HAL refuses to
//! update itself. The new binary replaces the running one atomically.
//!
//! HAL runs on your own machines, so there is no built-in release server:
//! updating is opt-in and only happens from the source you configure
//! (`[update] url`, or `HAL_UPDATE_URL`, e.g. your org's mirror).

use anyhow::{Context, Result, bail};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// This build's target, as release assets name it.
pub fn target() -> String {
    format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
}

/// "0.10.2" > "0.9.9": numeric, dot-separated (pre-release tags sort low).
pub fn newer(candidate: &str, current: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim_start_matches('v')
            .split(['.', '-', '+'])
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    parse(candidate) > parse(current)
}

/// Check the downloaded bytes against the manifest's sha256 and the
/// minisign signature. Returns why it fails, if it does.
pub fn verify(bytes: &[u8], sha256_hex: &str, minisig: &str, pubkey: &str) -> Result<()> {
    let got: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !got.eq_ignore_ascii_case(sha256_hex.trim()) {
        bail!("sha256 mismatch: the download isn't the file the release describes");
    }
    let pk = minisign_verify::PublicKey::from_base64(pubkey.trim())
        .or_else(|_| minisign_verify::PublicKey::decode(pubkey.trim()))
        .map_err(|e| anyhow::anyhow!("the pinned update key is not a minisign public key: {e}"))?;
    let sig = minisign_verify::Signature::decode(minisig)
        .map_err(|e| anyhow::anyhow!("the release signature is malformed: {e}"))?;
    pk.verify(bytes, &sig, false)
        .map_err(|_| anyhow::anyhow!("signature check failed: not signed by the pinned key"))?;
    Ok(())
}

/// Replace `exe` with `bytes` atomically (write beside it, then rename).
pub fn install(exe: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = exe.parent().context("binary has no directory")?;
    let tmp = dir.join(format!(".hal-update-{}", std::process::id()));
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&tmp, exe).with_context(|| format!("replacing {}", exe.display()))?;
    Ok(())
}

pub async fn run(check_only: bool, url: Option<String>, pubkey: Option<String>) -> Result<i32> {
    let Some(url) = url else {
        bail!(
            "no update source configured: HAL never phones home. Set [update] url = \"https://…/latest.json\" in ~/.config/hal/config.toml (or HAL_UPDATE_URL), or rebuild from source"
        );
    };
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()?;
    let get = |u: String| {
        let http = http.clone();
        async move {
            let mut r = http.get(&u).header("user-agent", "hal-update");
            if let Ok(t) = std::env::var("HAL_UPDATE_TOKEN") {
                r = r.bearer_auth(t);
            }
            r.send()
                .await
                .with_context(|| format!("reaching {u}"))?
                .error_for_status()
                .with_context(|| format!("fetching {u}"))
        }
    };
    let m: Value = get(url.clone())
        .await?
        .json()
        .await
        .context("the manifest isn't JSON")?;
    let latest = m["version"].as_str().context("manifest has no version")?;
    let current = env!("CARGO_PKG_VERSION");
    if !newer(latest, current) {
        println!("hal {current} is up to date");
        return Ok(0);
    }
    let t = target();
    let a = &m["targets"][&t];
    let (Some(bin_url), Some(sha), Some(sig)) = (
        a["url"].as_str(),
        a["sha256"].as_str(),
        a["minisig"].as_str(),
    ) else {
        bail!("release {latest} has no build for {t}");
    };
    if check_only {
        println!("hal {latest} is available (you have {current}); run `hal update` to install it");
        return Ok(0);
    }
    let Some(pubkey) = pubkey else {
        bail!(
            "refusing to update without a pinned release key: add [update] pubkey = \"RW…\" (your release signer's minisign public key) to ~/.config/hal/config.toml"
        );
    };
    let bytes = get(bin_url.to_string()).await?.bytes().await?;
    verify(&bytes, sha, sig, &pubkey)?;
    let exe = std::env::current_exe()?.canonicalize()?;
    install(&exe, &bytes)?;
    println!("updated hal {current} → {latest} ({})", exe.display());
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("v1.0.0", "0.99.0"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn only_signed_matching_bytes_are_accepted() {
        let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let pk = kp.pk.to_base64();
        let bin = b"\x7fELF new hal";
        let sig = minisign::sign(
            Some(&kp.pk),
            &kp.sk,
            std::io::Cursor::new(&bin[..]),
            None,
            None,
        )
        .unwrap()
        .into_string();
        let sha: String = Sha256::digest(bin)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        verify(bin, &sha, &sig, &pk).unwrap();
        // Tampered bytes, a wrong hash, or another key: refused.
        assert!(verify(b"\x7fELF evil", &sha, &sig, &pk).is_err());
        let evil_sha: String = Sha256::digest(b"x")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(verify(b"x", &evil_sha, &sig, &pk).is_err());
        let other = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        assert!(verify(bin, &sha, &sig, &other.pk.to_base64()).is_err());
    }

    #[test]
    fn install_replaces_the_binary_atomically() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("hal");
        std::fs::write(&exe, b"old").unwrap();
        install(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&exe).unwrap().permissions().mode() & 0o111,
            0o111
        );
        assert_eq!(
            std::fs::read_dir(d.path()).unwrap().count(),
            1,
            "no temp file left"
        );
    }
}
