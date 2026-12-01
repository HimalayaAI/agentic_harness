//! Screens 08–16: setup & backends (onboarding, own API key, local
//! inference, /model) and IAM (admin members, issue key, roles, requests,
//! member-side limits). reference screens2.py.

use super::ScreenFn;
use crate::kit::*;
use crate::sprites::{self, Pose};
use crate::term::*;

const R: i32 = 40;
const SON: &str = "claude-sonnet-5-5";
const LOCAL: &str = "himalaya-gemma4-4b-it";

pub fn registry() -> Vec<(&'static str, ScreenFn)> {
    vec![
        ("08_onboarding", onboarding as ScreenFn),
        ("09_api_key", api_key as ScreenFn),
        ("10_local_inference", local as ScreenFn),
        ("11_model_settings", model_settings as ScreenFn),
        ("12_admin_users", admin_users as ScreenFn),
        ("13_admin_issue_key", admin_issue as ScreenFn),
        ("14_admin_roles", admin_roles as ScreenFn),
        ("15_admin_requests", admin_requests as ScreenFn),
        ("16_member_limits", member_limits as ScreenFn),
    ]
}

/// Plain segment.
fn sg(s: &str, fg: Rgb) -> Seg<'_> {
    (s, fg, false, None)
}

/// Bold segment.
fn sb(s: &str, fg: Rgb) -> Seg<'_> {
    (s, fg, true, None)
}

/// A key cap: bold navy on a colour.
fn cap(s: &str, bg: Rgb) -> Seg<'_> {
    (s, NAVY, true, Some(bg))
}

/// kit.kv with the default key width and value colour; an empty note is none.
fn kvn(t: &mut Term, x: i32, y: i32, k: &str, v: &str, note: &str) {
    let note = if note.is_empty() { None } else { Some(note) };
    kv(t, x, y, k, v, 12, TURQ, note);
}

fn pose(k: &str) -> Pose {
    Pose::from_key(k).unwrap()
}

fn bold(t: &mut Term, x: i32, y: i32, s: &str, fg: Rgb) -> i32 {
    t.put(x, y, s, fg, None, true)
}

fn admin_header(t: &mut Term) {
    header(t, "admin console", "sanjay", Role::Admin);
}

const PROMPT_PH: &str = "Ask HAL to build, fix or explain something…";

// ============================================================ SETUP & BACKENDS

/// 08: first run — sign in & pick an inference backend.
pub fn onboarding(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    t.frame(
        1,
        1,
        COLS - 2,
        36,
        BORDER,
        Some("Welcome to HAL"),
        Some("step 2 of 3"),
    );
    sprites::draw(&mut t, 4, 3, pose("keys"), f);
    bold(&mut t, 40, 3, "Signed in with HAL SSO", WHITE);
    t.segs(40, 4, &[sg("anisha@himalayaai.org  ", FG)]);
    role(&mut t, 63, 4, Role::Researcher);
    bold(&mut t, 40, 6, "How should HAL run models for you?", WHITE);
    let items = [
        (
            "Managed Claude key",
            "issued by your HAL admin · budget $120/mo · Sonnet, Haiku",
            true,
        ),
        (
            "My own Anthropic API key",
            "stored in the OS keychain · billed to you",
            false,
        ),
        (
            "Local model on this machine",
            "llama.cpp · vLLM · Ollama — no tokens billed",
            false,
        ),
        (
            "Hybrid  (recommended)",
            "local first, route hard tasks to Claude with your OK",
            false,
        ),
    ];
    for (i, (a, b, ok)) in items.iter().enumerate() {
        let y = 8 + i as i32 * 3;
        let sel = i == 3;
        if sel {
            t.fill(40, y, 68, 2, mix(NAVY, TURQ, 0.14));
        }
        let n = format!("{}. ", i + 1);
        t.segs(
            40,
            y,
            &[
                sb(if sel { "❯ " } else { "  " }, TURQ),
                sg(&n, DIM),
                (a, if sel { WHITE } else { FG }, sel, None),
            ],
        );
        t.text(45, y + 1, b, DIM);
        if *ok {
            badge(&mut t, 98, y, "ready", NAVY, OK);
        }
    }
    bold(&mut t, 40, 21, "Detected on this machine", WHITE);
    kvn(
        &mut t,
        40,
        22,
        "GPU",
        "NVIDIA RTX 4090 · 24 GB",
        "CUDA 12.6",
    );
    kvn(
        &mut t,
        40,
        23,
        "runtime",
        "llama.cpp b4410",
        "vLLM not found · Ollama 0.6.2",
    );
    let m = format!("{LOCAL} (Q6_K)");
    kvn(&mut t, 40, 24, "models", &m, "himalayagpt-0.5b-it");
    kvn(
        &mut t,
        40,
        25,
        "claude",
        "Claude Code CLI found",
        "can be used through /claude",
    );
    bold(&mut t, 4, 28, "Admin policy for Researchers", WHITE);
    t.segs(
        4,
        29,
        &[
            sg("✓ ", OK),
            sg("Claude Sonnet / Haiku   ", FG),
            sg("✓ ", OK),
            sg("local models   ", FG),
            sg("✓ ", OK),
            sg("web tools   ", FG),
            sg("✗ ", BAD),
            sg("Opus (request access)   ", DIM),
            sg("✗ ", BAD),
            sg("computer use", DIM),
        ],
    );
    t.text(
        4,
        31,
        "You can change this any time with /backend. Your key never leaves this machine unencrypted.",
        FAINT,
    );
    t.text(4, 33, "↑↓ choose   ⏎ continue   esc back", FAINT);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("setup", FG, false),
            ("  ·  HAL internal", DIM, false),
        ],
        "step 2/3 ",
    );
    t
}

/// 09: personal API key entry, validation and token counting.
pub fn api_key(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header(&mut t, SON, "anisha", Role::Researcher);
    t.frame(
        1,
        2,
        COLS - 2,
        15,
        BORDER,
        Some("/backend  ·  own API key"),
        None,
    );
    bold(&mut t, 4, 4, "Paste an Anthropic API key", WHITE);
    t.fill(4, 6, 70, 1, PANEL);
    t.put(
        5,
        6,
        "sk-ant-api03-••••••••••••••••••••••••••••••••••Qx7A",
        FG,
        Some(PANEL),
        false,
    );
    toast(
        &mut t,
        4,
        8,
        70,
        Tone::Ok,
        "Key works",
        "personal org · tier 3 · opus, sonnet, haiku",
    );
    kvn(
        &mut t,
        4,
        11,
        "stored in",
        "macOS Keychain",
        "encrypted at rest",
    );
    kvn(
        &mut t,
        4,
        12,
        "billing",
        "your personal org",
        "usage visible to admin",
    );
    t.text(4, 14, "⏎ save   t test again   esc cancel", FAINT);
    sprites::draw(&mut t, 76, 4, pose("keys"), f);
    // token counting
    user(
        &mut t,
        19,
        "summarise @papers/belebele.pdf and @data/flores_npi.jsonl against our tokenizer results",
    );
    t.frame(
        1,
        21,
        COLS - 2,
        11,
        BORDER,
        Some("◆ before sending"),
        Some("token count · free"),
    );
    let data = [
        ["system + tools", "4,102", ""],
        ["belebele.pdf  (14 pages)", "21,880", "cached"],
        ["flores_npi.jsonl  (1,012 lines)", "38,410", ""],
        ["conversation", "2,240", "cached"],
    ];
    let rows: Vec<Vec<TCell>> = data
        .iter()
        .map(|r| r.iter().map(|c| TCell::plain(c)).collect())
        .collect();
    table(
        &mut t,
        4,
        22,
        &[
            ("input", 34, Align::Left),
            ("tokens", 10, Align::Right),
            ("", 8, Align::Left),
        ],
        &rows,
        true,
        true,
    );
    t.segs(
        4,
        29,
        &[
            sg("total ", DIM),
            sb("66,632 tokens", WHITE),
            sg("   ≈ ", DIM),
            sb("$0.14", TURQ),
            sg(" on sonnet  ·  ", DIM),
            sb("$0.00", OK),
            sg(" on local", DIM),
        ],
    );
    t.segs(
        4,
        30,
        &[
            sg("tip ", VIOLET_L),
            sg(
                "a teammate already summarised belebele.pdf — use /commons to skip 21.9k tokens",
                DIM,
            ),
        ],
    );
    prompt(
        &mut t,
        33,
        "summarise @papers/belebele.pdf and @data/flores_npi.jsonl …",
        false,
    );
    let st = format!("  ·  {SON}");
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("own key", FG, false),
            (&st, DIM, false),
        ],
        "ctx ▰▱▱▱▱▱▱▱▱▱ 7% ",
    );
    t
}

/// 10: local model running · hybrid escalation to Claude.
pub fn local(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    let model = format!("{LOCAL} · local");
    header(&mut t, &model, "anisha", Role::Researcher);
    user(
        &mut t,
        2,
        "explain why our fertility metric differs from the one in the IndicBERT paper",
    );
    stage(
        &mut t,
        4,
        14,
        pose("hearth"),
        "◆ local inference",
        &[sb("Running on the home hearth  ", TURQ), sg(LOCAL, WHITE)],
        &[
            StageLine::Segs(vec![sg("GPU  ", DIM)]),
            StageLine::Segs(vec![sg("VRAM ", DIM)]),
            StageLine::Segs(vec![sg("ctx  ", DIM)]),
            StageLine::Dim(""),
            StageLine::Segs(vec![
                sg("streaming ", DIM),
                sg(
                    "Fertility here is tokens per whitespace word, while the paper",
                    FG,
                ),
            ]),
            StageLine::Segs(vec![
                sg("          ", DIM),
                sg(
                    "divides by Unicode grapheme clusters, so conjuncts count as one…",
                    FG,
                ),
            ]),
        ],
        f,
        "0.00 $ · no tokens billed",
        BORDER,
        TURQ,
    );
    meter(&mut t, 45, 7, 30, 0.78, TURQ, FAINT);
    t.text(77, 7, "78%  · 64 °C", DIM);
    meter(&mut t, 45, 8, 30, 0.62, BLUE_L, FAINT);
    t.text(77, 8, "14.9 / 24 GB", DIM);
    meter(&mut t, 45, 9, 30, 0.21, CYAN, FAINT);
    t.text(77, 9, "6.8k / 32k", DIM);
    t.text(
        40,
        10,
        "86 tok/s  ·  first token 120 ms  ·  llama.cpp Q6_K",
        FAINT,
    );
    // escalation
    t.boxed(
        1,
        19,
        COLS - 2,
        13,
        TURQ,
        Some("◆ route up to Claude?"),
        TURQ,
        None,
        DIM,
        None,
    );
    t.text(
        4,
        21,
        "The local model is unsure (low confidence on 3 claims) and the paper is 41 pages.",
        FG,
    );
    t.text(
        4,
        22,
        "Hybrid policy suggests sending this step to Claude.",
        FG,
    );
    let rows = vec![
        vec![
            TCell::col(&format!("local  {LOCAL}"), FG),
            TCell::col("free", OK),
            TCell::col("~40 s", FG),
            TCell::col("may miss details", DIM),
        ],
        vec![
            TCell::bold(&format!("claude {SON}"), WHITE),
            TCell::col("≈ $0.21", TURQ),
            TCell::col("~12 s", FG),
            TCell::col("reads full PDF with citations", DIM),
        ],
    ];
    table(
        &mut t,
        4,
        24,
        &[
            ("model", 30, Align::Left),
            ("cost", 9, Align::Right),
            ("time", 7, Align::Right),
            ("note", 30, Align::Left),
        ],
        &rows,
        true,
        true,
    );
    opts(
        &mut t,
        4,
        28,
        &[
            "Send this step to Claude",
            "Keep it local",
            "Always route papers over 20 pages to Claude",
        ],
        0,
        70,
    );
    prompt(&mut t, 33, "queue a follow-up…", true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("hybrid", FG, false),
            ("  ·  local → claude on request", DIM, false),
        ],
        "ctx ▰▰▱▱▱▱▱▱▱▱ 21% ",
    );
    t
}

/// 11: /model — model, effort, thinking, fast mode, tier, residency.
pub fn model_settings(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header(&mut t, SON, "anisha", Role::Researcher);
    t.frame(1, 2, 54, 30, BORDER, Some("/model"), None);
    let ms = [
        (
            "claude-opus-5-5",
            "most capable",
            "locked",
            "Researcher: request access",
        ),
        ("claude-sonnet-5-5", "balanced  ·  default", "sel", ""),
        ("claude-haiku-5-5", "fastest, cheapest", "", ""),
        (LOCAL, "local · free", "", "RTX 4090"),
        ("himalayagpt-0.5b-it", "local · tiny", "", ""),
    ];
    for (i, &(m, d, st, n)) in ms.iter().enumerate() {
        let y = 4 + i as i32 * 2;
        let sel = st == "sel";
        let locked = st == "locked";
        if sel {
            t.fill(3, y, 50, 1, mix(NAVY, TURQ, 0.15));
        }
        let mfg = if locked {
            FAINT
        } else if sel {
            WHITE
        } else {
            FG
        };
        t.segs(
            4,
            y,
            &[sb(if sel { "❯ " } else { "  " }, TURQ), (m, mfg, sel, None)],
        );
        if locked {
            t.rput(52, y, "locked", BAD, None, false);
        }
        let desc = if n.is_empty() {
            d.to_string()
        } else {
            format!("{d}  · {n}")
        };
        t.text(6, y + 1, &desc, if locked { FAINT } else { DIM });
    }
    bold(&mut t, 4, 15, "effort", WHITE);
    let mut x = 4;
    for (i, l) in ["low", "medium", "high", "max"].iter().enumerate() {
        if i == 2 {
            x = badge(&mut t, x, 16, l, NAVY, TURQ) + 1;
        } else {
            let s = format!(" {l} ");
            x = t.text(x, 16, &s, if i < 3 { DIM } else { FAINT }) + 1;
        }
    }
    t.text(4, 17, "max is locked for Researchers", FAINT);
    bold(&mut t, 4, 19, "thinking", WHITE);
    t.segs(
        4,
        20,
        &[
            sg("◉ ", TURQ),
            sg("adaptive", WHITE),
            sg("   Claude decides whether and how much", DIM),
        ],
    );
    t.segs(
        4,
        21,
        &[
            sg("○ ", DIM),
            sg("extended", FG),
            sg("   fixed budget  ", DIM),
            sg("16k", TURQ),
        ],
    );
    t.segs(4, 22, &[sg("○ ", DIM), sg("off", FG)]);
    t.segs(
        4,
        23,
        &[
            sg("✓ ", OK),
            sg("keep earlier thinking when the prefix is unchanged", DIM),
        ],
    );
    bold(&mut t, 4, 25, "speed & capacity", WHITE);
    t.segs(
        4,
        26,
        &[
            sg("fast mode   ", DIM),
            sg("off", FG),
            sg("   up to 2.5× faster output, premium price", FAINT),
        ],
    );
    t.segs(
        4,
        27,
        &[
            sg("tier        ", DIM),
            sg("standard", FG),
            sg("   priority locked (Engineer+)", FAINT),
        ],
    );
    t.segs(
        4,
        28,
        &[
            sg("inference   ", DIM),
            sg("ap-south (Mumbai)", TURQ),
            sg("   set by admin", FAINT),
        ],
    );
    t.text(4, 30, "↑↓ move  ←→ change  ⏎ apply to session", FAINT);
    // right: per-message effort in a conversation
    t.frame(57, 2, 54, 30, BORDER, Some("in a conversation"), None);
    let user_line = |t: &mut Term, y: i32, s: &str| {
        t.fill(58, y, 52, 1, PANEL);
        t.segs(59, y, &[sb("❯ ", TURQ), sg(s, WHITE)]);
    };
    user_line(&mut t, 4, "rename the variables in pretok.py");
    t.segs(
        59,
        5,
        &[
            sg("◆ ", VIOLET_L),
            sg("effort low  ·  no thinking  ·  0.8s", DIM),
        ],
    );
    tool(
        &mut t,
        6,
        "▱",
        "edit",
        "src/tokenizer/pretok.py",
        "",
        ToolState::Ok,
        59,
    );
    t.rput(108, 6, "+6 −6", DIM, None, false);
    user_line(&mut t, 9, "/effort high  why does recall drop on matras?");
    t.segs(
        59,
        10,
        &[sg("◆ ", VIOLET_L), sg("effort high  ·  thought 11.2s", DIM)],
    );
    t.text(61, 11, "Per-message effort keeps the prompt cache —", FAINT);
    t.text(61, 12, "only this turn changes.", FAINT);
    t.segs(
        59,
        14,
        &[
            sg("cache ", DIM),
            sg("✓ hit 92%", OK),
            sg("  after the switch", DIM),
        ],
    );
    bold(&mut t, 59, 16, "thinking blocks", WHITE);
    t.segs(
        59,
        17,
        &[
            sg("▸ ", TURQ),
            sg("Thought for 11.2s", DIM),
            sg("  ctrl+o expand", FAINT),
        ],
    );
    t.segs(
        59,
        18,
        &[
            sg("▸ ", TURQ),
            sg("Reused 2 earlier thinking blocks", DIM),
            sg("  preserved", FAINT),
        ],
    );
    t.segs(59, 20, &[sg("extended  ", DIM)]);
    meter(&mut t, 69, 20, 26, 9.2 / 16.0, TURQ, FAINT);
    t.text(97, 20, "9.2k / 16k", DIM);
    toast(
        &mut t,
        59,
        23,
        50,
        Tone::Warn,
        "Fast mode costs more",
        "about 6× the price per output token on this model",
    );
    toast(
        &mut t,
        59,
        26,
        50,
        Tone::Bad,
        "Opus is locked for your role",
        "press r to request access from an admin",
    );
    prompt(&mut t, 33, PROMPT_PH, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            (SON, FG, false),
            ("  ·  effort high · adaptive", DIM, false),
        ],
        "tier standard · ap-south ",
    );
    t
}

// ============================================================ IAM

/// 12: hal admin — members, roles, keys, spend; single out a user.
pub fn admin_users(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    admin_header(&mut t);
    t.segs(2, 2, &[sb("hal admin", WHITE), sg("  ›  members", DIM)]);
    t.segs(
        54,
        2,
        &[
            sg("18 members · 4 guests  ", FG),
            sg("$1,284 / $3,000", TURQ),
            sg(" this month", DIM),
        ],
    );
    meter(&mut t, 60, 3, 49, 1284.0 / 3000.0, TURQ, FAINT);
    let data = [
        (
            "Anisha",
            Role::Researcher,
            "active",
            212,
            400,
            "sonnet haiku local",
            "2m",
        ),
        ("Bibek", Role::Engineer, "active", 488, 600, "all", "now"),
        (
            "Prakriti",
            Role::Researcher,
            "active",
            151,
            400,
            "sonnet haiku local",
            "1h",
        ),
        (
            "Sujan",
            Role::Intern,
            "cap hit",
            50,
            50,
            "haiku local",
            "3h",
        ),
        (
            "Rojina",
            Role::Intern,
            "active",
            18,
            50,
            "haiku local",
            "20m",
        ),
        ("Kiran", Role::Engineer, "suspended", 302, 600, "all", "2d"),
        ("Manish", Role::Researcher, "no key", 0, 400, "—", "—"),
        ("Sanjay", Role::Admin, "active", 63, 1000, "all", "now"),
        ("Aarav", Role::Guest, "BYO", 0, 0, "own key · local", "1d"),
    ];
    let rows: Vec<Vec<TCell>> = data
        .iter()
        .map(|&(n, r, st, sp, cp, m, la)| {
            let stc = match st {
                "active" => OK,
                "cap hit" => WARN,
                "suspended" => BAD,
                "no key" => DIM,
                _ => Role::Guest.color(),
            };
            vec![
                TCell::bold(n, WHITE),
                TCell::badge(r.label(), r.color()),
                TCell::col(st, stc),
                TCell::col(&format!("${sp}"), FG),
                TCell::col(&format!("/ ${cp}"), DIM),
                TCell::col(m, DIM),
                TCell::col(la, DIM),
            ]
        })
        .collect();
    t.fill(2, 10, COLS - 4, 1, mix(NAVY, TURQ, 0.14));
    table(
        &mut t,
        3,
        5,
        &[
            ("member", 10, Align::Left),
            ("role", 12, Align::Left),
            ("key", 10, Align::Left),
            ("spend", 6, Align::Right),
            ("cap", 7, Align::Left),
            ("models", 20, Align::Left),
            ("last", 5, Align::Right),
        ],
        &rows,
        true,
        false,
    );
    bold(&mut t, 2, 10, "❯", TURQ);
    // side panel: single out
    t.boxed(
        1,
        17,
        66,
        17,
        TURQ,
        Some("◆ Sujan  ·  Intern"),
        TURQ,
        Some("cap hit 3h ago"),
        DIM,
        None,
    );
    kvn(
        &mut t,
        4,
        19,
        "key",
        "hal_k_7f3…a21",
        "issued Nov 3 · expires Feb 3",
    );
    kvn(&mut t, 4, 20, "budget", "$50 / month", "hard stop");
    kvn(&mut t, 4, 21, "models", "haiku · local", "role default");
    kvn(
        &mut t,
        4,
        22,
        "tools",
        "read · grep · web",
        "bash: ask · computer use: off",
    );
    kvn(&mut t, 4, 23, "mcp", "github (read)", "hf-hub · slack: off");
    bold(&mut t, 4, 25, "Actions", WHITE);
    let acts = [
        ("i", "issue new key"),
        ("t", "top up budget"),
        ("r", "change role"),
        ("o", "override policy"),
        ("s", "suspend"),
        ("x", "revoke key"),
        ("l", "view sessions"),
        ("u", "usage report"),
    ];
    for (i, &(k, a)) in acts.iter().enumerate() {
        let (x, y) = (4 + (i as i32 % 4) * 16, 26 + i as i32 / 4);
        let bg = if k == "s" || k == "x" { BAD } else { TURQ };
        let a = format!(" {a}");
        t.segs(x, y, &[cap(k, bg), sg(&a, FG)]);
    }
    t.text(
        4,
        29,
        "Singled-out changes apply to Sujan only and override the Intern role.",
        FAINT,
    );
    t.text(4, 30, "Every change is written to the audit log.", FAINT);
    sprites::draw(&mut t, 72, 18, pose("keys"), f);
    bold(&mut t, 70, 31, "Handing out keys", TURQ);
    t.text(70, 32, "/ search  n new member  ⏎ open", FAINT);
    prompt(
        &mut t,
        35,
        "ask HAL about the team… e.g. \"who is closest to their cap?\"",
        true,
    );
    status(
        &mut t,
        39,
        &[
            ("◆ ", VIOLET_L, false),
            ("admin", FG, false),
            ("  ·  himalayaai.org", DIM, false),
        ],
        "audit log on ",
    );
    t
}

/// 13: issue a Claude key to one member — key shown once.
pub fn admin_issue(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    admin_header(&mut t);
    t.segs(
        2,
        2,
        &[
            sb("hal admin", WHITE),
            sg("  ›  members  ›  Manish  ›  issue key", DIM),
        ],
    );
    t.frame(1, 4, 70, 30, BORDER, Some("Issue key"), None);
    kvn(&mut t, 4, 6, "member", "Manish", "manish@himalayaai.org");
    role(&mut t, 50, 6, Role::Researcher);
    kvn(
        &mut t,
        4,
        8,
        "template",
        "Researcher (default)",
        "← → to change",
    );
    t.text(4, 10, "models", DIM);
    let ms = [
        ("opus-5-5", false),
        ("sonnet-5-5", true),
        ("haiku-5-5", true),
        ("local models", true),
    ];
    for (i, &(m, on)) in ms.iter().enumerate() {
        t.segs(
            16 + i as i32 * 14,
            10,
            &[
                sg(if on { "▣ " } else { "□ " }, if on { TURQ } else { FAINT }),
                sg(m, if on { FG } else { DIM }),
            ],
        );
    }
    kvn(
        &mut t,
        4,
        12,
        "monthly cap",
        "$400",
        "hard stop at 100% · warn at 80%",
    );
    kvn(&mut t, 4, 13, "per session", "$15", "session budget");
    kvn(&mut t, 4, 14, "expires", "2027-03-01", "90 days");
    kvn(
        &mut t,
        4,
        16,
        "tools",
        "read write edit grep web bash(ask)",
        "",
    );
    kv(&mut t, 4, 17, "computer", "off", 12, DIM, None);
    kvn(
        &mut t,
        4,
        18,
        "mcp",
        "github · hf-hub · notion",
        "from org catalog",
    );
    kvn(
        &mut t,
        4,
        19,
        "commons",
        "read + write",
        "can share findings",
    );
    kvn(
        &mut t,
        4,
        20,
        "residency",
        "ap-south",
        "org default, locked",
    );
    t.text(4, 22, "⏎ issue   e edit scopes   esc cancel", FAINT);
    t.hline(3, 24, 66, FAINT, '─');
    toast(
        &mut t,
        3,
        25,
        66,
        Tone::Ok,
        "Key issued to Manish",
        "copy now — it will not be shown again",
    );
    t.fill(5, 28, 62, 1, PANEL);
    t.put(
        6,
        28,
        "hal_k_live_2b9e5c0d7a4f41e8b13c9a6d55f0e7c2",
        WHITE,
        Some(PANEL),
        true,
    );
    t.segs(
        5,
        30,
        &[
            cap("c", TURQ),
            sg(" copy   ", FG),
            cap("m", TURQ),
            sg(" email to Manish   ", FG),
            cap("q", TURQ),
            sg(" show QR", FG),
        ],
    );
    t.text(
        5,
        32,
        "Under the hood: a scoped Claude API key in the HAL workspace,",
        FAINT,
    );
    t.text(
        5,
        33,
        "proxied through the HAL gateway so caps and scopes are enforced.",
        FAINT,
    );
    sprites::draw(&mut t, 75, 6, pose("keys"), f);
    bold(&mut t, 74, 19, "What Manish sees", WHITE);
    t.fill(74, 21, 36, 4, PANEL);
    t.segs(
        75,
        21,
        &[
            ("◆ ", TURQ, false, Some(PANEL)),
            ("New key from your admin", WHITE, true, Some(PANEL)),
        ],
    );
    t.put(
        75,
        22,
        "sonnet · haiku · local · $400/mo",
        DIM,
        Some(PANEL),
        false,
    );
    t.put(
        75,
        23,
        "run  hal login --key  to start",
        TURQ,
        Some(PANEL),
        false,
    );
    status(
        &mut t,
        39,
        &[
            ("◆ ", VIOLET_L, false),
            ("admin", FG, false),
            ("  ·  issuing key", DIM, false),
        ],
        "audit log on ",
    );
    t
}

/// 14: role policies — Guest / Intern / Researcher / Engineer / Admin.
pub fn admin_roles(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    admin_header(&mut t);
    t.segs(
        2,
        2,
        &[sb("hal admin", WHITE), sg("  ›  roles & policies", DIM)],
    );
    let cols = [
        Role::Guest,
        Role::Intern,
        Role::Researcher,
        Role::Engineer,
        Role::Admin,
    ];
    let (x0, dx) = (32, 16);
    for (i, &c) in cols.iter().enumerate() {
        role(&mut t, x0 + i as i32 * dx, 4, c);
    }
    let rows: [(&str, [&str; 5]); 16] = [
        (
            "models",
            ["BYO · local", "haiku · local", "+ sonnet", "+ opus", "all"],
        ),
        ("who pays", ["guest (BYO)", "org", "org", "org", "org"]),
        (
            "monthly cap (org)",
            ["$0 — none", "$50", "$400", "$600", "$1,000"],
        ),
        ("max effort", ["their key", "medium", "high", "max", "max"]),
        ("read · grep · web", ["✓", "✓", "✓", "✓", "✓"]),
        (
            "auto mode (no prompts)",
            ["✓ default on", "✗", "edits only", "✓ sandbox", "✓"],
        ),
        ("write · edit", ["✓ auto", "ask", "✓", "✓", "✓"]),
        ("bash", ["✓ auto", "ask", "ask", "✓ sandbox", "✓"]),
        (
            "computer / browser use",
            ["✓ own device", "✗", "ask", "ask", "✓"],
        ),
        ("claude code bridge", ["✓ own login", "✗", "✓", "✓", "✓"]),
        ("batch · scheduled", ["✗", "✗", "batch", "✓", "✓"]),
        (
            "MCP servers",
            ["own only", "catalog · read", "catalog", "+ add", "any"],
        ),
        (
            "commons",
            [
                "public shelf",
                "read",
                "read · write",
                "read · write",
                "+ moderate",
            ],
        ),
        ("hal cluster · vaults", ["✗", "✗", "cluster", "✓", "✓"]),
        ("expires", ["30 days", "contract", "—", "—", "—"]),
        ("issue keys · edit roles", ["✗", "✗", "✗", "✗", "✓"]),
    ];
    for (j, (k, vals)) in rows.iter().enumerate() {
        let y = 6 + j as i32;
        if j % 2 == 1 {
            t.fill(2, y, COLS - 4, 1, mix(NAVY, PANEL, 0.6));
        }
        t.text(4, y, k, FG);
        for (i, v) in vals.iter().enumerate() {
            let mut c = if v.starts_with('✓') {
                OK
            } else if *v == "✗" {
                BAD
            } else if *v == "ask" {
                WARN
            } else {
                TURQ
            };
            if i == 0 && c == TURQ {
                c = Role::Guest.color();
            }
            t.text(x0 + i as i32 * dx, y, v, c);
        }
    }
    t.text(
        4,
        23,
        "ask = pause for approval  ·  auto = no prompts, safety floor still asks  ·  sandbox = no network",
        FAINT,
    );
    t.frame(
        1,
        25,
        COLS - 2,
        11,
        BORDER,
        Some("policy as code"),
        Some("~/.hal/org/policy.toml"),
    );
    let code = [
        "[role.intern]",
        "models   = [\"claude-haiku-5-5\", \"local:*\"]",
        "effort   = { max = \"medium\" }",
        "tools    = { bash = \"ask\", computer_use = \"deny\" }",
        "budget   = { monthly_usd = 50, hard_stop = true }",
    ];
    for (i, c) in code.iter().enumerate() {
        t.text(
            4,
            26 + i as i32,
            c,
            if c.starts_with('[') { TEAL } else { FG },
        );
    }
    t.text(70, 26, "[role.guest]", TEAL);
    t.text(70, 27, "billing = \"byo\"   # never org", FG);
    t.text(70, 28, "backends = [\"local\", \"own_key\",", FG);
    t.text(70, 29, "            \"claude_code_own\"]", FG);
    t.text(70, 30, "mode = \"auto\"     # own machine", FG);
    t.text(70, 31, "expires_days = 30", FG);
    t.text(
        4,
        33,
        "e edit in $EDITOR   d diff vs last version   ⏎ apply to 18 members + 4 guests",
        FAINT,
    );
    status(
        &mut t,
        39,
        &[
            ("◆ ", VIOLET_L, false),
            ("admin", FG, false),
            ("  ·  roles", DIM, false),
        ],
        "last change: Nov 29 by sanjay ",
    );
    t
}

/// 15: access requests inbox · usage, sessions & telemetry.
pub fn admin_requests(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    admin_header(&mut t);
    t.segs(
        2,
        2,
        &[
            sb("hal admin", WHITE),
            sg("  ›  requests", DIM),
            sg("  (3)", TURQ),
        ],
    );
    let reqs = [
        (
            "Anisha",
            Role::Researcher,
            "Opus for 7 days",
            "\"long-context eval of 40-page papers\"",
            "2m",
        ),
        (
            "Sujan",
            Role::Intern,
            "top up $25",
            "\"cap hit mid-benchmark\"",
            "3h",
        ),
        (
            "Rojina",
            Role::Intern,
            "bash without ask",
            "\"running pytest repeatedly\"",
            "1d",
        ),
    ];
    for (i, &(n, r, w, why, ago)) in reqs.iter().enumerate() {
        let y = 4 + i as i32 * 3;
        if i == 0 {
            t.fill(2, y, COLS - 4, 2, mix(NAVY, TURQ, 0.12));
        }
        let name = format!("{n} ");
        t.segs(
            3,
            y,
            &[sb(if i == 0 { "❯ " } else { "  " }, TURQ), sb(&name, WHITE)],
        );
        role(&mut t, 5 + n.chars().count() as i32 + 1 + 1, y, r);
        bold(&mut t, 36, y, w, TURQ);
        t.rput(COLS - 3, y, ago, DIM, None, false);
        t.text(7, y + 1, why, DIM);
    }
    t.segs(
        3,
        13,
        &[
            cap("a", OK),
            sg(" approve   ", FG),
            cap("A", OK),
            sg(" approve with limits   ", FG),
            cap("d", BAD),
            sg(" deny   ", FG),
            cap("c", TURQ),
            sg(" comment", FG),
        ],
    );
    t.frame(1, 15, 55, 19, BORDER, Some("usage · this week"), None);
    let us = [
        ("Bibek", 488, 600),
        ("Kiran", 302, 600),
        ("Anisha", 212, 400),
        ("Prakriti", 151, 400),
        ("Sanjay", 63, 1000),
        ("Sujan", 50, 50),
        ("Rojina", 18, 50),
    ];
    for (i, &(n, s, c)) in us.iter().enumerate() {
        let y = 17 + i as i32 * 2;
        t.text(4, y, &format!("{n:<9}"), FG);
        let p = s as f64 / c as f64;
        meter(
            &mut t,
            14,
            y,
            26,
            p,
            if p >= 1.0 { WARN } else { TURQ },
            FAINT,
        );
        t.text(42, y, &format!("${s} / {c}"), DIM);
    }
    t.text(4, 32, "commons saved the team 1.9M tokens (~$41)", OK);
    t.frame(
        57,
        15,
        54,
        19,
        BORDER,
        Some("live sessions"),
        Some("otel → grafana"),
    );
    let ss = [
        ("Bibek", "summit · 3 sherpas", "running", "12:04"),
        ("Anisha", "carving devanagari.py", "running", "01:12"),
        ("Rojina", "waiting for permission", "blocked", "00:40"),
        ("Prakriti", "batch · 500 evals", "queued", "—"),
    ];
    for (i, &(n, a, st, tm)) in ss.iter().enumerate() {
        let y = 17 + i as i32 * 2;
        let c = match st {
            "running" => OK,
            "blocked" => WARN,
            _ => DIM,
        };
        let name = format!("{n:<9}");
        let a: String = a.chars().take(26).collect();
        t.segs(59, y, &[sg("● ", c), sg(&name, WHITE), sg(&a, FG)]);
        t.rput(109, y, tm, DIM, None, false);
    }
    bold(&mut t, 59, 26, "trace  anisha/ses_8f2", WHITE);
    let spans = [
        ("messages.create", 0, 18, TURQ),
        ("tool: read", 18, 3, CYAN),
        ("tool: edit", 21, 5, CYAN),
        ("messages.create", 26, 14, TURQ),
    ];
    for (i, &(nm, s0, w, c)) in spans.iter().enumerate() {
        let y = 27 + i as i32;
        t.text(59, y, &format!("{nm:<16}"), DIM);
        t.text(76 + s0 / 2, y, &"█".repeat((w / 2).max(1) as usize), c);
    }
    t.text(59, 32, "SDK + API spans · tool uses · costs", FAINT);
    status(
        &mut t,
        39,
        &[
            ("◆ ", VIOLET_L, false),
            ("admin", FG, false),
            ("  ·  3 requests", TURQ, false),
        ],
        "otel export on ",
    );
    t
}

/// 16: member side — role limit, budget cap, revoked or suspended key.
pub fn member_limits(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header(&mut t, "claude-haiku-5-5", "sujan", Role::Intern);
    user(
        &mut t,
        2,
        "run the full benchmark with opus and push results to main",
    );
    stage(
        &mut t,
        4,
        14,
        pose("denied"),
        "◆ role limit",
        &[sb("Needs admin approval", WARN)],
        &[
            StageLine::Segs(vec![
                sg("Interns can use ", FG),
                sg("haiku · local", TURQ),
                sg(" — opus needs an admin.", FG),
            ]),
            StageLine::Segs(vec![
                sg("Pushing to ", FG),
                sg("main", TURQ),
                sg(" is outside your MCP scope (github: read).", FG),
            ]),
            StageLine::Dim(""),
            StageLine::Segs(vec![
                cap("r", TURQ),
                sg(" request access   ", FG),
                cap("h", TURQ),
                sg(" run with haiku instead   ", FG),
                cap("esc", TURQ),
                sg(" cancel", FG),
            ]),
            StageLine::Dim(""),
            StageLine::Segs(vec![
                sg("request → ", DIM),
                sg("Sanjay (Admin)", VIOLET_L),
                sg(" · usually answers within 1h", DIM),
            ]),
        ],
        f,
        "policy: intern",
        WARN,
        WARN,
    );
    toast(
        &mut t,
        2,
        20,
        COLS - 4,
        Tone::Warn,
        "Budget at 80%  ·  $40 of $50 this month",
        "HAL will stop at $50. Local models keep working for free.",
    );
    toast(
        &mut t,
        2,
        23,
        COLS - 4,
        Tone::Bad,
        "Monthly cap reached  ·  Claude calls paused",
        "Switched to himalaya-gemma4-4b-it (local). Press r to request a top-up.",
    );
    toast(
        &mut t,
        2,
        26,
        COLS - 4,
        Tone::Bad,
        "Your key was suspended by an admin",
        "Reason: \"unusual usage — please talk to Sanjay\". Local models and Commons still work.",
    );
    toast(
        &mut t,
        2,
        29,
        COLS - 4,
        Tone::Info,
        "Request approved  ·  opus for 7 days",
        "Sanjay approved with a $25 cap. Retry the last message? ⏎",
    );
    prompt(&mut t, 33, PROMPT_PH, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("intern", FG, false),
            ("  ·  haiku", DIM, false),
        ],
        "$50 / $50  cap reached ",
    );
    t
}
