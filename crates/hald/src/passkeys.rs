//! Passkeys for the console (findings/00 §9): sign in with a WebAuthn
//! passkey instead of pasting a token into the browser.
//!
//! Registration needs a signed-in console session (CSRF-checked); sign-in
//! is email → passkey. Challenges are single-use, expire after 5 minutes,
//! and are bound to the user they were issued for. The relying party is
//! `HALD_PUBLIC_URL` (its host is the RP id); without it, passkeys are off.

use crate::{AppState, db};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;
use sqlx::{PgPool, Row};
use uuid::Uuid;
use webauthn_rs::prelude::*;

pub fn from_env() -> Option<std::sync::Arc<Webauthn>> {
    let url = Url::parse(&std::env::var("HALD_PUBLIC_URL").ok()?).ok()?;
    build(&url)
}

pub fn build(origin: &Url) -> Option<std::sync::Arc<Webauthn>> {
    let rp_id = origin.host_str()?.to_string();
    WebauthnBuilder::new(&rp_id, origin)
        .ok()?
        .rp_name("HAL")
        .build()
        .ok()
        .map(std::sync::Arc::new)
}

fn err(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({"error": msg}))).into_response()
}

fn wa(s: &AppState) -> Result<&Webauthn, Response> {
    s.webauthn.as_deref().ok_or_else(|| {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "passkeys are off: set HALD_PUBLIC_URL to this console's https URL",
        )
    })
}

async fn user_passkeys(db: &PgPool, user: Uuid) -> sqlx::Result<Vec<(Uuid, Passkey)>> {
    let rows = sqlx::query("SELECT id, passkey FROM passkeys WHERE user_id = $1")
        .bind(user)
        .fetch_all(db)
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            Some((
                r.get("id"),
                serde_json::from_value(r.get::<serde_json::Value, _>("passkey")).ok()?,
            ))
        })
        .collect())
}

async fn save_challenge(
    db: &PgPool,
    kind: &str,
    user: Uuid,
    state: serde_json::Value,
) -> sqlx::Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO webauthn_challenges (id, kind, user_id, state, expires_at)
         VALUES ($1, $2, $3, $4, now() + interval '5 minutes')",
    )
    .bind(id)
    .bind(kind)
    .bind(user)
    .bind(state)
    .execute(db)
    .await?;
    Ok(id)
}

/// Take a challenge once: (user, state), or None if missing, used, or expired.
async fn take_challenge(
    db: &PgPool,
    id: Uuid,
    kind: &str,
) -> sqlx::Result<Option<(Uuid, serde_json::Value)>> {
    let r = sqlx::query(
        "DELETE FROM webauthn_challenges WHERE id = $1 AND kind = $2 RETURNING user_id, state, expires_at > now() AS live",
    )
    .bind(id)
    .bind(kind)
    .fetch_optional(db)
    .await?;
    Ok(r.filter(|r| r.get::<bool, _>("live"))
        .map(|r| (r.get("user_id"), r.get("state"))))
}

// ------------------------------------------------------------ register

/// Start registering a passkey for the signed-in console user.
pub async fn register_start(State(s): State<AppState>, h: HeaderMap) -> Response {
    let u = match crate::console::signed_in_any(&s, &h, true).await {
        Ok(u) => u,
        Err(r) => return r,
    };
    let w = match wa(&s) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let existing: Vec<CredentialID> = user_passkeys(&s.db, u.user_id)
        .await
        .unwrap_or_default()
        .iter()
        .map(|(_, p)| p.cred_id().clone())
        .collect();
    match w.start_passkey_registration(u.user_id, &u.email, &u.email, Some(existing)) {
        Ok((options, state)) => {
            let Ok(sv) = serde_json::to_value(&state) else {
                return err(StatusCode::INTERNAL_SERVER_ERROR, "state");
            };
            match save_challenge(&s.db, "register", u.user_id, sv).await {
                Ok(id) => Json(json!({"challenge_id": id, "options": options})).into_response(),
                Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }
        Err(e) => err(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct RegisterFinish {
    challenge_id: Uuid,
    #[serde(default)]
    name: String,
    credential: RegisterPublicKeyCredential,
}

pub async fn register_finish(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<RegisterFinish>,
) -> Response {
    let u = match crate::console::signed_in_any(&s, &h, true).await {
        Ok(u) => u,
        Err(r) => return r,
    };
    let w = match wa(&s) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(Some((uid, sv))) = take_challenge(&s.db, b.challenge_id, "register").await else {
        return err(
            StatusCode::BAD_REQUEST,
            "that registration expired or was already used; start again",
        );
    };
    if uid != u.user_id {
        return err(
            StatusCode::FORBIDDEN,
            "that challenge belongs to someone else",
        );
    }
    let Ok(state) = serde_json::from_value::<PasskeyRegistration>(sv) else {
        return err(StatusCode::BAD_REQUEST, "bad challenge state");
    };
    let pk = match w.finish_passkey_registration(&b.credential, &state) {
        Ok(p) => p,
        Err(e) => {
            return err(
                StatusCode::BAD_REQUEST,
                &format!("the passkey couldn't be verified: {e}"),
            );
        }
    };
    let r = sqlx::query(
        "INSERT INTO passkeys (id, user_id, cred_id, passkey, name) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(u.user_id)
    // The credential id's raw bytes, hex: unique and unambiguous.
    .bind({
        let raw: &[u8] = pk.cred_id().as_ref();
        raw.iter().map(|b| format!("{b:02x}")).collect::<String>()
    })
    .bind(serde_json::to_value(&pk).unwrap_or_default())
    .bind(b.name.chars().take(64).collect::<String>())
    .execute(&s.db)
    .await;
    match r {
        Ok(_) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(
            StatusCode::CONFLICT,
            &format!("couldn't save the passkey: {e}"),
        ),
    }
}

// --------------------------------------------------------------- sign in

#[derive(Deserialize)]
pub struct LoginStart {
    email: String,
}

/// Public: start signing in as `email` with one of its passkeys.
pub async fn login_start(State(s): State<AppState>, Json(b): Json<LoginStart>) -> Response {
    let w = match wa(&s) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let none = || {
        err(
            StatusCode::BAD_REQUEST,
            "no passkey is registered for that account",
        )
    };
    let Ok(Some(user)) = db::user_id(&s.db, b.email.trim()).await else {
        return none();
    };
    let keys: Vec<Passkey> = user_passkeys(&s.db, user)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|k| k.1)
        .collect();
    if keys.is_empty() {
        return none();
    }
    match w.start_passkey_authentication(&keys) {
        Ok((options, state)) => {
            let Ok(sv) = serde_json::to_value(&state) else {
                return err(StatusCode::INTERNAL_SERVER_ERROR, "state");
            };
            match save_challenge(&s.db, "login", user, sv).await {
                Ok(id) => Json(json!({"challenge_id": id, "options": options})).into_response(),
                Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
            }
        }
        Err(e) => err(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

#[derive(Deserialize)]
pub struct LoginFinish {
    challenge_id: Uuid,
    credential: PublicKeyCredential,
}

/// Public: finish signing in; on success, a console session like the token
/// login gives (admins to the console, members to the device page).
pub async fn login_finish(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(b): Json<LoginFinish>,
) -> Response {
    let w = match wa(&s) {
        Ok(w) => w,
        Err(r) => return r,
    };
    let Ok(Some((user, sv))) = take_challenge(&s.db, b.challenge_id, "login").await else {
        return err(
            StatusCode::BAD_REQUEST,
            "that sign-in expired or was already used; start again",
        );
    };
    let Ok(state) = serde_json::from_value::<PasskeyAuthentication>(sv) else {
        return err(StatusCode::BAD_REQUEST, "bad challenge state");
    };
    let res = match w.finish_passkey_authentication(&b.credential, &state) {
        Ok(r) => r,
        Err(_) => return err(StatusCode::UNAUTHORIZED, "the passkey didn't verify"),
    };
    // Keep the signature counter current (clone detection) and note use.
    for (id, mut pk) in user_passkeys(&s.db, user).await.unwrap_or_default() {
        if pk.update_credential(&res).is_some() {
            let _ =
                sqlx::query("UPDATE passkeys SET passkey = $2, last_used_at = now() WHERE id = $1")
                    .bind(id)
                    .bind(serde_json::to_value(&pk).unwrap_or_default())
                    .execute(&s.db)
                    .await;
        }
    }
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM users WHERE id = $1 AND NOT disabled AND (expires_at IS NULL OR expires_at > now())",
    )
    .bind(user)
    .fetch_optional(&s.db)
    .await
    .ok()
    .flatten();
    let Some(role) = role else {
        return err(
            StatusCode::FORBIDDEN,
            "this account is disabled or has ended",
        );
    };
    let (secret, _) = match db::create_session(&s.db, user).await {
        Ok(v) => v,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    };
    let cookie = crate::console::session_cookie(&secret, &h);
    // Admin pages for any role with the `admin` function, built in or custom.
    let admin = match db::session_user(&s.db, &secret).await {
        Ok(Some(u)) => u.is_admin(),
        _ => role == "admin",
    };
    let to = if admin {
        "/console/"
    } else {
        "/console/device"
    };
    (
        [(header::SET_COOKIE, cookie)],
        Json(json!({"redirect": to})),
    )
        .into_response()
}
