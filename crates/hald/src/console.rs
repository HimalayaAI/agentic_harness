//! Web console (findings/00 §12 week 7): askama templates + vendored htmx,
//! served by `hald` at /console. Admin-only for now.
//!
//! Security: the session cookie is HttpOnly, SameSite=Strict and scoped to
//! /console; only its hash is stored. Every state change must carry the
//! session's CSRF token in `x-csrf-token` (htmx sends it from `hx-headers`).
//! Templates escape all text; charts are drawn from numbers, never from
//! user-supplied markup.

use crate::AppState;
use crate::db::{self, ConsoleUser};
use askama::Template;
use axum::Router;
use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use sqlx::Row;

const COOKIE: &str = "hal_session";
const HTMX: &str = include_str!("../static/htmx.min.js");

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/console", get(|| async { Redirect::to("/console/") }))
        .route("/console/", get(overview))
        .route("/console/login", get(login_page).post(login))
        .route("/console/logout", post(logout))
        .route("/console/users", get(users_page).post(add_user))
        .route("/console/users/{email}/budget", post(user_budget))
        .route("/console/users/{email}/invite", post(user_invite))
        .route("/console/users/{email}/disabled", post(user_disabled))
        .route("/console/teams", get(teams_page).post(add_team))
        .route("/console/roles", get(roles_page).post(add_role))
        .route("/console/roles/{name}", axum::routing::delete(remove_role))
        .route("/console/roles/{name}/grants", post(role_grant))
        .route("/console/users/{email}/role", post(user_role))
        .route("/console/teams/{team}/budget", post(team_budget))
        .route("/console/teams/{team}/members", post(team_member))
        .route("/console/tokens", get(tokens_page))
        .route("/console/tokens/{handle}/revoke", post(revoke))
        .route("/console/requests", get(requests_page))
        .route("/console/static/htmx.js", get(htmx))
        .route("/console/review", get(review_page))
        .route("/console/review/dream", post(review_dream))
        .route("/console/review/{id}/{verdict}", post(review_decide))
        .route("/console/device", get(device_page))
        .route("/console/passkeys", get(passkeys_page))
        .route(
            "/console/passkeys/register/start",
            post(crate::passkeys::register_start),
        )
        .route(
            "/console/passkeys/register/finish",
            post(crate::passkeys::register_finish),
        )
        .route(
            "/console/passkey/login/start",
            post(crate::passkeys::login_start),
        )
        .route(
            "/console/passkey/login/finish",
            post(crate::passkeys::login_finish),
        )
        .route("/console/static/passkeys.js", get(passkeys_js))
        .route("/console/device/approve", post(device_approve))
        .route("/console/device/deny", post(device_deny))
}

async fn htmx() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        HTMX,
    )
        .into_response()
}

// ------------------------------------------------------------------ helpers

fn render(t: impl Template) -> Response {
    match t.render() {
        Ok(html) => Html(html).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("template: {e}")).into_response(),
    }
}

/// A message swapped into the page's flash area (status 200 so htmx swaps it).
fn flash(ok: bool, msg: impl Into<String>) -> Response {
    let t = Flash {
        ok,
        msg: msg.into(),
    };
    let mut r = render(t);
    r.headers_mut()
        .insert("HX-Retarget", HeaderValue::from_static("#flash"));
    r.headers_mut()
        .insert("HX-Reswap", HeaderValue::from_static("innerHTML"));
    r
}

/// Success for an action that changes what the page shows: reload it.
fn refresh() -> Response {
    ([("HX-Refresh", "true")], "").into_response()
}

fn cookie_value(h: &HeaderMap) -> Option<String> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)
        .map(|(_, v)| v.to_string())
}

fn secure(h: &HeaderMap) -> bool {
    std::env::var("HALD_COOKIE_SECURE").is_ok_and(|v| v == "1")
        || h.get("x-forwarded-proto").and_then(|v| v.to_str().ok()) == Some("https")
}

enum Gate {
    Ok(ConsoleUser),
    Out(Response),
}

/// The console's session cookie: HttpOnly, SameSite=Strict, /console only.
pub fn session_cookie(secret: &str, h: &HeaderMap) -> String {
    format!(
        "{COOKIE}={secret}; Path=/console; HttpOnly; SameSite=Strict; Max-Age=43200{}",
        if secure(h) { "; Secure" } else { "" }
    )
}

/// Any signed-in person, for handlers outside this module.
pub async fn signed_in_any(
    s: &AppState,
    h: &HeaderMap,
    mutating: bool,
) -> Result<ConsoleUser, Response> {
    match any_session(s, h, mutating).await {
        Gate::Ok(u) => Ok(u),
        Gate::Out(r) => Err(r),
    }
}

/// The signed-in admin, or the response to send instead.
async fn session(s: &AppState, h: &HeaderMap, mutating: bool) -> Gate {
    match any_session(s, h, mutating).await {
        Gate::Ok(u) if !u.is_admin() => Gate::Out(Redirect::to("/console/device").into_response()),
        g => g,
    }
}

/// Any signed-in person (members reach only the device page).
async fn any_session(s: &AppState, h: &HeaderMap, mutating: bool) -> Gate {
    let Some(secret) = cookie_value(h) else {
        return Gate::Out(Redirect::to("/console/login").into_response());
    };
    let user = match db::session_user(&s.db, &secret).await {
        Ok(Some(u)) => u,
        Ok(None) => return Gate::Out(Redirect::to("/console/login").into_response()),
        Err(e) => {
            return Gate::Out((StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response());
        }
    };
    if mutating {
        let sent = h
            .get("x-csrf-token")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if sent != user.csrf {
            return Gate::Out(
                (StatusCode::FORBIDDEN, "missing or wrong CSRF token").into_response(),
            );
        }
    }
    Gate::Ok(user)
}

macro_rules! signed_in {
    ($s:expr, $h:expr, $mutating:expr) => {
        match session(&$s, &$h, $mutating).await {
            Gate::Ok(u) => u,
            Gate::Out(r) => return r,
        }
    };
}

pub fn usd(micros: i64) -> String {
    let v = micros as f64 / 1e6;
    if v != 0.0 && v.abs() < 0.01 {
        format!("${v:.4}")
    } else {
        format!("${v:.2}")
    }
}

/// Axis labels: whole dollars once the scale allows it.
fn usd_axis(micros: i64) -> String {
    if micros >= 1_000_000 || micros == 0 {
        format!("${}", group(micros / 1_000_000))
    } else {
        usd(micros)
    }
}

/// 1409125 → "1,409,125".
pub fn group(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn ago(t: Option<DateTime<Utc>>) -> String {
    let Some(t) = t else { return "never".into() };
    let s = (Utc::now() - t).num_seconds().max(0);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", s / 60),
        3600..86400 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

fn day(t: Option<DateTime<Utc>>) -> String {
    t.map(|t| t.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "never".into())
}

/// Share of a cap used, 0–100 (for meters).
fn pct(spent: i64, cap: Option<i64>) -> u32 {
    match cap {
        Some(c) if c > 0 => ((spent as f64 / c as f64) * 100.0).clamp(0.0, 100.0) as u32,
        _ => 0,
    }
}

fn parse_usd(s: &str) -> Result<Option<i64>, String> {
    let s = s.trim().trim_start_matches('$');
    if s.is_empty() || s.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() && v >= 0.0 => Ok(Some((v * 1e6).round() as i64)),
        _ => Err(format!("'{s}' is not an amount in USD (or 'none')")),
    }
}

// ------------------------------------------------------------- templates

#[derive(Template)]
#[template(path = "flash.html")]
struct Flash {
    ok: bool,
    msg: String,
}

#[derive(Template)]
#[template(path = "login.html")]
struct Login {
    error: Option<String>,
}

pub struct Nav {
    pub email: String,
    pub csrf: String,
    pub active: &'static str,
}

impl Nav {
    fn new(u: &ConsoleUser, active: &'static str) -> Self {
        Self {
            email: u.email.clone(),
            csrf: u.csrf.clone(),
            active,
        }
    }
}

/// One bar in the daily-spend chart, in SVG user units.
pub struct Bar {
    pub x: f64,
    pub w: f64,
    /// Bar outline: square at the baseline, 4px-rounded data end.
    pub path: String,
    /// Hit target: the full column, so hovering near a short bar still works.
    pub hx: f64,
    pub hw: f64,
    pub tip: String,
    pub zero: bool,
}

pub struct Tick {
    pub y: f64,
    pub label_y: f64,
    pub label: String,
}

pub struct XLabel {
    pub x: f64,
    pub label: String,
    pub anchor: &'static str,
}

pub struct TeamBar {
    pub team: String,
    pub spent: String,
    pub cap: String,
    pub pct: u32,
    /// Width of the spend bar relative to the widest row (no-cap teams).
    pub rel: u32,
    pub has_cap: bool,
    pub over: bool,
    pub members: i64,
}

#[derive(Template)]
#[template(path = "overview.html")]
struct Overview {
    nav: Nav,
    month_cost: String,
    requests: String,
    active_users: String,
    failed: String,
    /// Share of prompt tokens read from cache this month.
    cache_hit: String,
    days: usize,
    bars: Vec<Bar>,
    ticks: Vec<Tick>,
    xlabels: Vec<XLabel>,
    daily_rows: Vec<(String, String)>,
    teams: Vec<TeamBar>,
    top: Vec<TopUser>,
}

pub struct TopUser {
    pub email: String,
    pub team: String,
    pub requests: String,
    pub input_tokens: String,
    pub output_tokens: String,
    pub cache_read_tokens: String,
    pub cost: String,
}

pub struct UserView {
    pub email: String,
    pub name: String,
    pub role: String,
    pub disabled: bool,
    pub teams: String,
    pub first_team: String,
    pub spent: String,
    pub cap: String,
    pub cap_input: String,
    pub pct: u32,
    pub has_cap: bool,
    pub over: bool,
}

#[derive(Template)]
#[template(path = "users.html")]
struct Users {
    nav: Nav,
    users: Vec<UserView>,
    teams: Vec<String>,
    roles: Vec<String>,
}

#[derive(Template)]
#[template(path = "roles.html")]
struct Roles {
    nav: Nav,
    roles: Vec<crate::roles::RoleView>,
    rows: Vec<GrantRow>,
    states: [&'static str; 3],
}

pub struct GrantRow {
    pub id: &'static str,
    pub group: &'static str,
    pub group_start: bool,
    pub label: &'static str,
    pub description: &'static str,
    pub client: bool,
    pub cells: Vec<GrantCell>,
}

pub struct GrantCell {
    pub role: String,
    pub state: String,
    /// Admin's own admin grant: never editable (no lock-out).
    pub locked: bool,
}

#[derive(Template)]
#[template(path = "invite.html")]
struct Invite {
    code: String,
    email: String,
    expires: String,
    gateway: String,
}

#[derive(Template)]
#[template(path = "teams.html")]
struct Teams {
    nav: Nav,
    teams: Vec<TeamBar>,
    emails: Vec<String>,
}

pub struct TokenView {
    pub handle: String,
    pub email: String,
    pub team: String,
    pub name: String,
    pub created: String,
    pub last_used: String,
    pub expires: String,
}

#[derive(Template)]
#[template(path = "tokens.html")]
struct Tokens {
    nav: Nav,
    tokens: Vec<TokenView>,
}

pub struct RequestView {
    pub at: String,
    pub email: String,
    pub team: String,
    pub model: String,
    pub status: String,
    pub tokens_in: String,
    pub tokens_out: String,
    pub cache_read: String,
    pub cost: String,
    pub upstream: String,
}

#[derive(Template)]
#[template(path = "requests.html")]
struct Requests {
    nav: Nav,
    rows: Vec<RequestView>,
    user: String,
    team: String,
}

// -------------------------------------------------------------- handlers

async fn login_page() -> Response {
    render(Login { error: None })
}

#[derive(Deserialize)]
struct LoginForm {
    token: String,
}

async fn login(State(s): State<AppState>, h: HeaderMap, Form(f): Form<LoginForm>) -> Response {
    let p = match db::authenticate(&s.db, f.token.trim()).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            return render(Login {
                error: Some("That token is invalid, expired or revoked.".into()),
            });
        }
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    // Members may sign in too, but only to approve their own device logins.
    let (secret, _csrf) = match db::create_session(&s.db, p.user_id).await {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let cookie = session_cookie(&secret, &h);
    let to = if p.is_admin() {
        "/console/"
    } else {
        "/console/device"
    };
    ([(header::SET_COOKIE, cookie)], Redirect::to(to)).into_response()
}

async fn logout(State(s): State<AppState>, h: HeaderMap) -> Response {
    let _u = signed_in!(s, h, true);
    if let Some(secret) = cookie_value(&h) {
        let _ = db::delete_session(&s.db, &secret).await;
    }
    (
        [
            (
                header::SET_COOKIE,
                format!("{COOKIE}=; Path=/console; HttpOnly; SameSite=Strict; Max-Age=0"),
            ),
            (
                header::HeaderName::from_static("hx-redirect"),
                "/console/login".into(),
            ),
        ],
        "",
    )
        .into_response()
}

const CHART_W: f64 = 720.0;
const CHART_H: f64 = 180.0;
const PAD_L: f64 = 48.0;
const PAD_B: f64 = 24.0;
const PAD_T: f64 = 8.0;

/// A round axis maximum: 1, 2 or 5 × 10^k micro-dollars, at least $0.01.
fn nice_max(v: i64) -> i64 {
    let v = v.max(10_000) as f64;
    let mag = 10f64.powf(v.log10().floor());
    let n = v / mag;
    let step = if n <= 1.0 {
        1.0
    } else if n <= 2.0 {
        2.0
    } else if n <= 5.0 {
        5.0
    } else {
        10.0
    };
    (step * mag) as i64
}

fn daily_chart(days: &[(chrono::NaiveDate, i64)]) -> (Vec<Bar>, Vec<Tick>, Vec<XLabel>) {
    let max = nice_max(days.iter().map(|d| d.1).max().unwrap_or(0));
    let plot_w = CHART_W - PAD_L;
    let plot_h = CHART_H - PAD_B - PAD_T;
    let n = days.len().max(1) as f64;
    let col = plot_w / n;
    let gap = 2.0;
    let base = CHART_H - PAD_B;
    let bars = days
        .iter()
        .enumerate()
        .map(|(i, (d, c))| {
            let h = (*c as f64 / max as f64) * plot_h;
            let x = PAD_L + i as f64 * col + gap / 2.0;
            let w = (col - gap).max(1.0);
            let y = base - h;
            let r = 4.0_f64.min(h).min(w / 2.0);
            Bar {
                x,
                w,
                path: format!(
                    "M{x:.2},{base:.2} V{:.2} Q{x:.2},{y:.2} {:.2},{y:.2} H{:.2} Q{:.2},{y:.2} {:.2},{:.2} V{base:.2} Z",
                    y + r,
                    x + r,
                    x + w - r,
                    x + w,
                    x + w,
                    y + r
                ),
                hx: PAD_L + i as f64 * col,
                hw: col,
                tip: format!("{} · {}", d.format("%a %b %-d"), usd(*c)),
                zero: *c == 0,
            }
        })
        .collect();
    let ticks = [0.0, 0.5, 1.0]
        .iter()
        .map(|f| Tick {
            y: base - f * plot_h,
            label_y: base - f * plot_h + 4.0,
            label: usd_axis((max as f64 * f) as i64),
        })
        .collect();
    let mut xl = Vec::new();
    if let (Some(first), Some(last)) = (days.first(), days.last()) {
        xl.push(XLabel {
            x: PAD_L,
            label: first.0.format("%b %-d").to_string(),
            anchor: "start",
        });
        xl.push(XLabel {
            x: CHART_W,
            label: last.0.format("%b %-d").to_string(),
            anchor: "end",
        });
    }
    (bars, ticks, xl)
}

fn team_bars(rows: Vec<db::TeamSpend>) -> Vec<TeamBar> {
    let widest = rows.iter().map(|r| r.cost_micros).max().unwrap_or(0).max(1);
    rows.into_iter()
        .map(|r| TeamBar {
            pct: pct(r.cost_micros, r.cap_micros),
            rel: ((r.cost_micros as f64 / widest as f64) * 100.0) as u32,
            has_cap: r.cap_micros.is_some(),
            over: r.cap_micros.is_some_and(|c| r.cost_micros >= c),
            spent: usd(r.cost_micros),
            cap: r.cap_micros.map(usd).unwrap_or_else(|| "no cap".into()),
            team: r.team,
            members: r.members,
        })
        .collect()
}

async fn overview(State(s): State<AppState>, h: HeaderMap) -> Response {
    let u = signed_in!(s, h, false);
    let (totals, daily, teams, top) = match tokio::try_join!(
        db::month_totals(&s.db),
        db::daily_spend(&s.db, 30),
        db::team_spend(&s.db),
        db::usage_this_month(&s.db),
    ) {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let (bars, ticks, xlabels) = daily_chart(&daily);
    let daily_rows = daily
        .iter()
        .rev()
        .map(|(d, c)| (d.format("%Y-%m-%d").to_string(), usd(*c)))
        .collect();
    render(Overview {
        nav: Nav::new(&u, "overview"),
        month_cost: usd(totals.cost_micros),
        requests: group(totals.requests),
        active_users: group(totals.active_users),
        failed: group(totals.failed),
        cache_hit: if totals.prompt_tokens > 0 {
            format!(
                "{:.0}%",
                100.0 * totals.cache_read_tokens as f64 / totals.prompt_tokens as f64
            )
        } else {
            "-".into()
        },
        days: daily.len(),
        bars,
        ticks,
        xlabels,
        daily_rows,
        teams: team_bars(teams),
        top: top
            .into_iter()
            .take(10)
            .map(|r| TopUser {
                cost: usd(r.cost_micros),
                email: r.email,
                team: r.team,
                requests: group(r.requests),
                input_tokens: group(r.input_tokens),
                output_tokens: group(r.output_tokens),
                cache_read_tokens: group(r.cache_read_tokens),
            })
            .collect(),
    })
}

async fn users_page(State(s): State<AppState>, h: HeaderMap) -> Response {
    let u = signed_in!(s, h, false);
    let (rows, teams) = match tokio::try_join!(db::users_with_spend(&s.db), db::team_spend(&s.db)) {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let users = rows
        .into_iter()
        .map(|r| UserView {
            pct: pct(r.spent_micros, r.cap_micros),
            has_cap: r.cap_micros.is_some(),
            over: r.cap_micros.is_some_and(|c| r.spent_micros >= c),
            spent: usd(r.spent_micros),
            cap: r.cap_micros.map(usd).unwrap_or_else(|| "no cap".into()),
            cap_input: r
                .cap_micros
                .map(|c| format!("{:.2}", c as f64 / 1e6))
                .unwrap_or_default(),
            first_team: r.teams.split(", ").next().unwrap_or("").to_string(),
            email: r.email,
            name: r.name,
            role: r.role,
            disabled: r.disabled,
            teams: r.teams,
        })
        .collect();
    let roles = match crate::roles::list(&s.db).await {
        // runner is for job machines, not people.
        Ok(r) => r
            .into_iter()
            .map(|r| r.name)
            .filter(|n| n != "runner")
            .collect(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    render(Users {
        nav: Nav::new(&u, "users"),
        users,
        teams: teams.into_iter().map(|t| t.team).collect(),
        roles,
    })
}

#[derive(Deserialize)]
struct AddUser {
    email: String,
    #[serde(default)]
    name: String,
    role: String,
    #[serde(default)]
    team: String,
}

async fn add_user(State(s): State<AppState>, h: HeaderMap, Form(f): Form<AddUser>) -> Response {
    let _u = signed_in!(s, h, true);
    let email = f.email.trim();
    if !email.contains('@') {
        return flash(false, "Enter an email address.");
    }
    match crate::roles::exists(&s.db, &f.role).await {
        Ok(true) if f.role != "runner" => {}
        Ok(_) => return flash(false, format!("No role {} for people.", f.role)),
        Err(e) => return flash(false, e.to_string()),
    }
    let id = match db::create_user(&s.db, email, f.name.trim(), &f.role).await {
        Ok(id) => id,
        Err(sqlx::Error::Database(d)) if d.is_unique_violation() => {
            return flash(false, format!("{email} already exists."));
        }
        Err(e) => return flash(false, e.to_string()),
    };
    if !f.team.is_empty()
        && let Ok(Some(t)) = db::team_id(&s.db, &f.team).await
        && let Err(e) = db::add_member(&s.db, id, t, "member").await
    {
        return flash(false, e.to_string());
    }
    refresh()
}

#[derive(Deserialize)]
struct BudgetForm {
    usd: String,
}

async fn user_budget(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(email): Path<String>,
    Form(f): Form<BudgetForm>,
) -> Response {
    let _u = signed_in!(s, h, true);
    let cap = match parse_usd(&f.usd) {
        Ok(c) => c,
        Err(e) => return flash(false, e),
    };
    match db::user_id(&s.db, &email).await {
        Ok(Some(id)) => match db::set_user_cap(&s.db, id, cap).await {
            Ok(()) => refresh(),
            Err(e) => flash(false, e.to_string()),
        },
        _ => flash(false, "No such user."),
    }
}

#[derive(Deserialize)]
struct InviteForm {
    team: String,
}

async fn user_invite(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(email): Path<String>,
    Form(f): Form<InviteForm>,
) -> Response {
    let me = signed_in!(s, h, true);
    let (Ok(Some(u)), Ok(Some(t))) = (
        db::user_id(&s.db, &email).await,
        db::team_id(&s.db, &f.team).await,
    ) else {
        return flash(false, "Add the user to a team first.");
    };
    if !db::is_member(&s.db, u, t).await.unwrap_or(false) {
        return flash(false, format!("{email} is not in team {}.", f.team));
    }
    match db::create_invite(&s.db, u, t, me.user_id, 90).await {
        Ok((code, expires)) => {
            let host = h
                .get("x-forwarded-host")
                .or_else(|| h.get(header::HOST))
                .and_then(|v| v.to_str().ok())
                .unwrap_or("localhost:8787");
            let scheme = if secure(&h) { "https" } else { "http" };
            render(Invite {
                code,
                email,
                expires: expires.format("%Y-%m-%d").to_string(),
                gateway: format!("{scheme}://{host}"),
            })
        }
        Err(e) => flash(false, e.to_string()),
    }
}

#[derive(Deserialize)]
struct DisabledForm {
    disabled: String,
}

async fn user_disabled(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(email): Path<String>,
    Form(f): Form<DisabledForm>,
) -> Response {
    let me = signed_in!(s, h, true);
    if email.eq_ignore_ascii_case(&me.email) {
        return flash(false, "You can't disable your own account.");
    }
    match db::user_id(&s.db, &email).await {
        Ok(Some(id)) => match db::set_disabled(&s.db, id, f.disabled == "true").await {
            Ok(()) => refresh(),
            Err(e) => flash(false, e.to_string()),
        },
        _ => flash(false, "No such user."),
    }
}

async fn teams_page(State(s): State<AppState>, h: HeaderMap) -> Response {
    let u = signed_in!(s, h, false);
    let (teams, users) = match tokio::try_join!(db::team_spend(&s.db), db::users_with_spend(&s.db))
    {
        Ok(v) => v,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    render(Teams {
        nav: Nav::new(&u, "teams"),
        teams: team_bars(teams),
        emails: users
            .into_iter()
            .filter(|u| !u.disabled)
            .map(|u| u.email)
            .collect(),
    })
}

#[derive(Deserialize)]
struct AddTeam {
    name: String,
    #[serde(default)]
    usd: String,
}

async fn add_team(State(s): State<AppState>, h: HeaderMap, Form(f): Form<AddTeam>) -> Response {
    let _u = signed_in!(s, h, true);
    let name = f.name.trim();
    if name.is_empty() || name.len() > 64 || name.contains('/') {
        return flash(false, "Team names are 1–64 characters, without '/'.");
    }
    let cap = match parse_usd(&f.usd) {
        Ok(c) => c,
        Err(e) => return flash(false, e),
    };
    match db::create_team(&s.db, name, cap).await {
        Ok(_) => refresh(),
        Err(sqlx::Error::Database(d)) if d.is_unique_violation() => {
            flash(false, format!("Team {name} already exists."))
        }
        Err(e) => flash(false, e.to_string()),
    }
}

async fn team_budget(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(team): Path<String>,
    Form(f): Form<BudgetForm>,
) -> Response {
    let _u = signed_in!(s, h, true);
    let cap = match parse_usd(&f.usd) {
        Ok(c) => c,
        Err(e) => return flash(false, e),
    };
    match db::team_id(&s.db, &team).await {
        Ok(Some(id)) => match db::set_team_cap(&s.db, id, cap).await {
            Ok(()) => refresh(),
            Err(e) => flash(false, e.to_string()),
        },
        _ => flash(false, "No such team."),
    }
}

#[derive(Deserialize)]
struct MemberForm {
    email: String,
    #[serde(default)]
    lead: Option<String>,
}

async fn team_member(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(team): Path<String>,
    Form(f): Form<MemberForm>,
) -> Response {
    let _u = signed_in!(s, h, true);
    let (Ok(Some(u)), Ok(Some(t))) = (
        db::user_id(&s.db, &f.email).await,
        db::team_id(&s.db, &team).await,
    ) else {
        return flash(false, "No such user or team.");
    };
    let role = if f.lead.is_some() { "lead" } else { "member" };
    match db::add_member(&s.db, u, t, role).await {
        Ok(()) => refresh(),
        Err(e) => flash(false, e.to_string()),
    }
}

async fn tokens_page(State(s): State<AppState>, h: HeaderMap) -> Response {
    let u = signed_in!(s, h, false);
    let rows = match db::active_tokens(&s.db).await {
        Ok(r) => r,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    render(Tokens {
        nav: Nav::new(&u, "tokens"),
        tokens: rows
            .into_iter()
            .map(|t| TokenView {
                created: day(Some(t.created_at)),
                last_used: ago(t.last_used_at),
                expires: day(t.expires_at),
                handle: t.handle,
                email: t.email,
                team: t.team,
                name: t.name,
            })
            .collect(),
    })
}

async fn revoke(State(s): State<AppState>, h: HeaderMap, Path(handle): Path<String>) -> Response {
    let _u = signed_in!(s, h, true);
    match db::revoke_token(&s.db, &handle).await {
        Ok(true) => refresh(),
        Ok(false) => flash(false, "That token is already revoked."),
        Err(e) => flash(false, e.to_string()),
    }
}

#[derive(Deserialize)]
struct RequestFilter {
    #[serde(default)]
    user: String,
    #[serde(default)]
    team: String,
}

async fn requests_page(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<RequestFilter>,
) -> Response {
    let u = signed_in!(s, h, false);
    let user = q.user.trim().to_string();
    let team = q.team.trim().to_string();
    let rows = match db::recent_requests(
        &s.db,
        (!user.is_empty()).then_some(user.as_str()),
        (!team.is_empty()).then_some(team.as_str()),
        200,
    )
    .await
    {
        Ok(r) => r,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    render(Requests {
        nav: Nav::new(&u, "requests"),
        rows: rows
            .into_iter()
            .map(|r| RequestView {
                at: r.at.format("%m-%d %H:%M:%S").to_string(),
                email: r.email,
                team: r.team,
                model: r.model,
                status: r.status,
                tokens_in: group(r.input_tokens),
                tokens_out: group(r.output_tokens),
                cache_read: group(r.cache_read_tokens),
                cost: usd(r.cost_micros),
                upstream: r.upstream_status.map(|s| s.to_string()).unwrap_or_default(),
            })
            .collect(),
        user,
        team,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_and_axes() {
        assert_eq!(usd(1_234_567), "$1.23");
        assert_eq!(usd(4_000), "$0.0040");
        assert_eq!(usd(0), "$0.00");
        assert_eq!(nice_max(0), 10_000);
        assert_eq!(nice_max(1_300_000), 2_000_000);
        assert_eq!(nice_max(7_000_000), 10_000_000);
        assert_eq!(parse_usd("$25"), Ok(Some(25_000_000)));
        assert_eq!(parse_usd("none"), Ok(None));
        assert!(parse_usd("-3").is_err());
        assert_eq!(pct(50, Some(100)), 50);
        assert_eq!(pct(500, Some(100)), 100);
        assert_eq!(group(1_409_125), "1,409,125");
        assert_eq!(group(999), "999");
        assert_eq!(usd_axis(500_000_000), "$500");
        assert_eq!(usd_axis(5_000), "$0.0050");
    }
}

// ------------------------------------------------- device approval (RFC 8628)

#[derive(Template)]
#[template(path = "device.html")]
struct DevicePage {
    csrf: String,
    email: String,
    admin: bool,
    code: String,
    /// (client name, "requested 2 min ago") when the code is pending.
    pending: Option<(String, String)>,
    teams: Vec<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct DeviceQuery {
    code: Option<String>,
}

async fn device_page(
    State(s): State<AppState>,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<DeviceQuery>,
) -> Response {
    let u = match any_session(&s, &h, false).await {
        Gate::Ok(u) => u,
        Gate::Out(r) => return r,
    };
    let teams = if u.is_admin() {
        db::list_team_names(&s.db).await.unwrap_or_default()
    } else {
        db::teams_of(&s.db, u.user_id)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.1)
            .collect()
    };
    let code = q
        .code
        .as_deref()
        .map(db::normalize_user_code)
        .unwrap_or_default();
    let (pending, error) = if code.is_empty() {
        (None, None)
    } else {
        match db::pending_device(&s.db, &code).await {
            Ok(Some((client, at))) => {
                (Some((client, format!("requested {}", ago(Some(at))))), None)
            }
            Ok(None) => (
                None,
                Some(format!(
                    "No pending login with code {code}. Codes last 10 minutes; run `hal login` again for a new one."
                )),
            ),
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        }
    };
    render(DevicePage {
        csrf: u.csrf.clone(),
        email: u.email.clone(),
        admin: u.is_admin(),
        code,
        pending,
        teams,
        error,
    })
}

#[derive(Deserialize)]
struct DeviceForm {
    code: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    team: String,
}

async fn device_approve(
    State(s): State<AppState>,
    h: HeaderMap,
    Form(f): Form<DeviceForm>,
) -> Response {
    let u = match any_session(&s, &h, true).await {
        Gate::Ok(u) => u,
        Gate::Out(r) => return r,
    };
    // Members approve for themselves; admins may approve for anyone.
    let email = if f.email.trim().is_empty() {
        u.email.clone()
    } else {
        f.email.trim().to_lowercase()
    };
    if email != u.email && u.role != "admin" {
        return flash(false, "You can only approve logins for your own account.");
    }
    let (Ok(Some(user)), Ok(Some(team))) = (
        db::user_id(&s.db, &email).await,
        db::team_id(&s.db, f.team.trim()).await,
    ) else {
        return flash(false, "No such user or team.");
    };
    match db::approve_device(&s.db, &f.code, user, team, u.user_id).await {
        Ok(true) => flash(
            true,
            format!(
                "Approved. The terminal signs in as {email} in {} within a few seconds.",
                f.team.trim()
            ),
        ),
        Ok(false) => flash(
            false,
            format!(
                "Not approved: the code expired or was already answered, or {email} isn't in {}.",
                f.team.trim()
            ),
        ),
        Err(e) => flash(false, e.to_string()),
    }
}

async fn device_deny(
    State(s): State<AppState>,
    h: HeaderMap,
    Form(f): Form<DeviceForm>,
) -> Response {
    if let Gate::Out(r) = any_session(&s, &h, true).await {
        return r;
    }
    match db::deny_device(&s.db, &f.code).await {
        Ok(true) => flash(true, "Denied. That terminal won't be signed in."),
        Ok(false) => flash(false, "The code expired or was already answered."),
        Err(e) => flash(false, e.to_string()),
    }
}

// ------------------------------------------------------------ review queue

pub struct ProposalRow {
    pub id: i64,
    pub team: String,
    pub title: String,
    pub line: String,
    pub evidence: String,
    pub opened: String,
}

pub struct DecidedRow {
    pub team: String,
    pub title: String,
    pub status: String,
    pub note: String,
    pub by: String,
    pub when: String,
}

pub struct PlaybookView {
    pub team: String,
    pub version: i32,
    pub lines: Vec<String>,
}

#[derive(Template)]
#[template(path = "review.html")]
struct ReviewPage {
    nav: Nav,
    open: Vec<ProposalRow>,
    decided: Vec<DecidedRow>,
    playbooks: Vec<PlaybookView>,
}

async fn review_page(State(s): State<AppState>, h: HeaderMap) -> Response {
    let u = signed_in!(s, h, false);
    let open = sqlx::query(
        "SELECT q.id, t.name AS team, q.proposal, q.created_at FROM review_queue q JOIN teams t ON t.id = q.team_id
          WHERE q.status = 'open' ORDER BY q.created_at",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default()
    .iter()
    .map(|r| {
        let p: serde_json::Value = r.get("proposal");
        let n = p["evidence"]["sessions"].as_array().map_or(0, |a| a.len());
        ProposalRow {
            id: r.get("id"),
            team: r.get("team"),
            title: p["title"].as_str().or(p["reason"].as_str()).unwrap_or("(proposal)").to_string(),
            line: p["line"].as_str().unwrap_or("").to_string(),
            evidence: if n > 0 { format!("{n} sessions") } else { "-".into() },
            opened: ago(Some(r.get("created_at"))),
        }
    })
    .collect();
    let decided = sqlx::query(
        "SELECT t.name AS team, q.proposal, q.status, coalesce(q.note, '') AS note, coalesce(u.email, 'HAL') AS by, q.decided_at
           FROM review_queue q JOIN teams t ON t.id = q.team_id LEFT JOIN users u ON u.id = q.decided_by
          WHERE q.status <> 'open' ORDER BY q.decided_at DESC NULLS LAST LIMIT 20",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default()
    .iter()
    .map(|r| {
        let p: serde_json::Value = r.get("proposal");
        DecidedRow {
            team: r.get("team"),
            title: p["title"].as_str().unwrap_or("(proposal)").to_string(),
            status: r.get("status"),
            note: r.get("note"),
            by: r.get("by"),
            when: ago(r.get("decided_at")),
        }
    })
    .collect();
    let playbooks = sqlx::query(
        "SELECT t.name AS team, p.version, p.lines FROM team_playbooks p JOIN teams t ON t.id = p.team_id ORDER BY t.name",
    )
    .fetch_all(&s.db)
    .await
    .unwrap_or_default()
    .iter()
    .map(|r| PlaybookView {
        team: r.get("team"),
        version: r.get("version"),
        lines: serde_json::from_value(r.get("lines")).unwrap_or_default(),
    })
    .collect();
    render(ReviewPage {
        nav: Nav::new(&u, "review"),
        open,
        decided,
        playbooks,
    })
}

async fn review_dream(State(s): State<AppState>, h: HeaderMap) -> Response {
    let _u = signed_in!(s, h, true);
    let teams: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM teams WHERE NOT sealed")
        .fetch_all(&s.db)
        .await
        .unwrap_or_default();
    let mut n = 0;
    for t in teams {
        match crate::improve::dream(&s.db, t).await {
            Ok(k) => n += k,
            Err(e) => return flash(false, e.to_string()),
        }
        if let Some(d) = s.dreamer.clone() {
            let db = s.db.clone();
            tokio::spawn(async move {
                let _ = crate::improve::llm_dream(&db, t, &d).await;
            });
        }
    }
    let mut r = flash(
        true,
        if s.dreamer.is_some() {
            format!(
                "{n} new rule-based proposal(s); the model-written pass runs in the background (Batch API) and adds its proposals here when done."
            )
        } else {
            format!("Dream finished: {n} new proposal(s).")
        },
    );
    r.headers_mut()
        .insert("hx-refresh", "true".parse().unwrap());
    r
}

async fn review_decide(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((id, verdict)): Path<(i64, String)>,
) -> Response {
    let u = signed_in!(s, h, true);
    let accept = match verdict.as_str() {
        "accept" => true,
        "reject" => false,
        _ => return flash(false, "unknown decision"),
    };
    match crate::improve::decide(&s.db, id, accept, u.user_id).await {
        Ok(Some(d)) => {
            let mut r = flash(
                true,
                format!(
                    "{}: {}",
                    if accept { "Accepted" } else { "Rejected" },
                    d.applied
                ),
            );
            r.headers_mut()
                .insert("hx-refresh", "true".parse().unwrap());
            r
        }
        Ok(None) => flash(false, "That proposal was already decided."),
        Err(e) => flash(false, e.to_string()),
    }
}

// ------------------------------------------------------------- passkeys

#[derive(Template)]
#[template(path = "passkeys.html")]
struct PasskeysPage {
    csrf: String,
    email: String,
    enabled: bool,
    keys: Vec<(String, String, String)>,
}

async fn passkeys_page(State(s): State<AppState>, h: HeaderMap) -> Response {
    let u = match any_session(&s, &h, false).await {
        Gate::Ok(u) => u,
        Gate::Out(r) => return r,
    };
    let keys = sqlx::query("SELECT name, created_at, last_used_at FROM passkeys WHERE user_id = $1 ORDER BY created_at")
        .bind(u.user_id)
        .fetch_all(&s.db)
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| {
            let n: String = r.get("name");
            (
                if n.is_empty() { "passkey".into() } else { n },
                day(Some(r.get("created_at"))),
                ago(r.get("last_used_at")),
            )
        })
        .collect();
    render(PasskeysPage {
        csrf: u.csrf.clone(),
        email: u.email.clone(),
        enabled: s.webauthn.is_some(),
        keys,
    })
}

async fn passkeys_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../templates/passkeys.js"),
    )
        .into_response()
}

// ------------------------------------------------------------------ roles

fn role_msg(e: crate::roles::RoleError) -> String {
    use crate::roles::RoleError as E;
    match e {
        E::Invalid(m) | E::NotFound(m) | E::Conflict(m) => m,
        E::Db(e) => e.to_string(),
    }
}

async fn roles_page(State(s): State<AppState>, h: HeaderMap) -> Response {
    use hal_proto::functions::{Enforced, FUNCTIONS};
    let u = signed_in!(s, h, false);
    let roles = match crate::roles::list(&s.db).await {
        Ok(r) => r,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let mut prev = "";
    let rows = FUNCTIONS
        .iter()
        .map(|f| {
            let group_start = f.group != prev;
            prev = f.group;
            GrantRow {
                id: f.id,
                group: f.group,
                group_start,
                label: f.label,
                description: f.description,
                client: f.enforced == Enforced::Client,
                cells: roles
                    .iter()
                    .map(|r| GrantCell {
                        role: r.name.clone(),
                        state: r
                            .grants
                            .get(f.id)
                            .map(|g| g.as_str().to_string())
                            .unwrap_or_else(|| "off".into()),
                        locked: r.name == "admin" && f.id == "admin",
                    })
                    .collect(),
            }
        })
        .collect();
    render(Roles {
        nav: Nav::new(&u, "roles"),
        roles,
        rows,
        states: ["on", "off", "hidden"],
    })
}

#[derive(Deserialize)]
struct AddRole {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    from: String,
}

async fn add_role(State(s): State<AppState>, h: HeaderMap, Form(f): Form<AddRole>) -> Response {
    let _u = signed_in!(s, h, true);
    let from = Some(f.from.as_str()).filter(|f| !f.is_empty());
    match crate::roles::create(&s.db, f.name.trim(), f.description.trim(), from).await {
        Ok(_) => refresh(),
        Err(e) => flash(false, role_msg(e)),
    }
}

async fn remove_role(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _u = signed_in!(s, h, true);
    match crate::roles::remove(&s.db, &name).await {
        Ok(()) => refresh(),
        Err(e) => flash(false, role_msg(e)),
    }
}

#[derive(Deserialize)]
struct GrantForm {
    function: String,
    state: String,
}

async fn role_grant(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(name): Path<String>,
    Form(f): Form<GrantForm>,
) -> Response {
    let _u = signed_in!(s, h, true);
    let Some(g) = hal_proto::functions::Grant::parse(&f.state) else {
        return flash(false, "State must be on, off or hidden.");
    };
    match crate::roles::set_grant(&s.db, &name, &f.function, g).await {
        Ok(r) => flash(
            true,
            format!(
                "{name}: {} is {}",
                f.function,
                r.grants
                    .get(f.function.as_str())
                    .map(|g| g.as_str())
                    .unwrap_or("?")
            ),
        ),
        Err(e) => flash(false, role_msg(e)),
    }
}

#[derive(Deserialize)]
struct RoleForm {
    role: String,
}

async fn user_role(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(email): Path<String>,
    Form(f): Form<RoleForm>,
) -> Response {
    let u = signed_in!(s, h, true);
    if email.eq_ignore_ascii_case(&u.email) {
        return flash(false, "You can't change your own role here.");
    }
    if f.role == "runner" {
        return flash(false, "runner is for job machines, not people.");
    }
    match crate::roles::set_user_role(&s.db, &email, &f.role).await {
        Ok(()) => flash(true, format!("{email} is now {}.", f.role)),
        Err(e) => flash(false, role_msg(e)),
    }
}
