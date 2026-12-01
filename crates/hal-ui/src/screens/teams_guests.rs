//! Screens 34–39: guests (external, bring-your-own compute) and teams (who
//! can see what). reference screens2.admin_guests … settings_sharing.

use super::ScreenFn;
use crate::kit::*;
use crate::sprites::{self, Pose};
use crate::term::*;

const R: i32 = 40;
const SON: &str = "claude-sonnet-5-5";

pub fn registry() -> Vec<(&'static str, ScreenFn)> {
    vec![
        ("34_admin_guests", admin_guests as ScreenFn),
        ("35_guest_experience", guest_side as ScreenFn),
        ("36_admin_teams", admin_teams as ScreenFn),
        ("37_team_sharing", team_sharing as ScreenFn),
        ("38_member_teams", member_teams as ScreenFn),
        ("39_settings_sharing", settings_sharing as ScreenFn),
    ]
}

/// The 10 teams, in the reference's order.
const TEAMS: [&str; 10] = [
    "Vision",
    "Voice",
    "Pretraining",
    "Embedding",
    "Tokenizer",
    "Benchmark",
    "Safety & Align",
    "Project Dev",
    "Agentic",
    "Fullstack",
];

/// A team badge in the team's colour. Returns the next column.
fn team(t: &mut Term, x: i32, y: i32, name: &str) -> i32 {
    badge(t, x, y, name, NAVY, team_color(name))
}

/// Short form of a `segs` part: text and colour.
fn sg(s: &str, fg: Rgb) -> Seg<'_> {
    (s, fg, false, None)
}

/// Bold `segs` part.
fn sb(s: &str, fg: Rgb) -> Seg<'_> {
    (s, fg, true, None)
}

fn sel_tint() -> Rgb {
    mix(NAVY, TURQ, 0.14)
}

fn pose(k: &str) -> Pose {
    Pose::from_key(k).unwrap()
}

/// The admin console header: sanjay, Admin.
fn admin_header(t: &mut Term) {
    header(t, "admin console", "sanjay", Role::Admin);
}

/// The member header used by 38/39: prakriti, team badge with a ▾, role.
fn member_header(t: &mut Term) {
    t.segs(
        1,
        0,
        &[
            sb("◆ HAL", TURQ),
            sg("  v0.1.0   ", DIM),
            sg(SON, BLUE_L),
            sg("   ~/code/nepali-tokenizer", DIM),
        ],
    );
    let x = t.text(COLS - 38, 0, "prakriti ", FG);
    let x = team(t, x, 0, "Tokenizer");
    let x = t.text(x, 0, " ▾ ", DIM);
    role(t, x, 0, Role::Researcher);
}

pub fn admin_guests(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    admin_header(&mut t);
    t.segs(
        2,
        2,
        &[
            sb("hal admin", WHITE),
            sg("  ›  guests", DIM),
            sg("  (4)", TURQ),
        ],
    );
    let row = |g: &str, from: &str, be: (&str, Rgb), st: (&str, Rgb), left: &str| {
        vec![
            TCell::bold(g, WHITE),
            TCell::col(from, FG),
            TCell::col(be.0, be.1),
            TCell::col(st.0, st.1),
            TCell::col(left, DIM),
            TCell::col("$0", OK),
        ]
    };
    let rows = vec![
        row(
            "Aarav",
            "KU ILPRL",
            ("own key", TURQ),
            ("active", OK),
            "29 d",
        ),
        row("Meera", "TU CDL", ("local", TURQ), ("active", OK), "12 d"),
        row(
            "Dorje",
            "Tarka",
            ("claude code", TURQ),
            ("invited", WARN),
            "30 d",
        ),
        row("Liam", "freelance", ("—", DIM), ("expired", BAD), "—"),
    ];
    table(
        &mut t,
        3,
        4,
        &[
            ("guest", 10, Align::Left),
            ("from", 11, Align::Left),
            ("backend", 12, Align::Left),
            ("status", 8, Align::Left),
            ("left", 5, Align::Right),
            ("org cost", 8, Align::Right),
        ],
        &rows,
        true,
        true,
    );
    t.frame(68, 4, 43, 9, BORDER, Some("org budget"), None);
    t.segs(71, 6, &[sb("$0", OK), sg("  spent on guests, ever", DIM)]);
    t.text(71, 7, "Guests pay for their own models.", FG);
    t.text(71, 8, "The HAL gateway refuses any org", FG);
    t.text(71, 9, "key on a guest session.", FG);
    t.text(71, 11, "x extend   r revoke   p promote", FAINT);
    t.frame(1, 13, COLS - 2, 21, TURQ, Some("◆ invite a guest"), None);
    sprites::draw(&mut t, 4, 15, pose("keys"), f);
    kv(&mut t, 40, 15, "email", "dorje@tarka.ai", 12, WHITE, None);
    kv(
        &mut t,
        40,
        16,
        "from",
        "Tarka",
        12,
        TURQ,
        Some("ecosystem partner"),
    );
    kv(
        &mut t,
        40,
        17,
        "expires",
        "30 days",
        12,
        TURQ,
        Some("← → 7 / 30 / 90"),
    );
    t.text(40, 19, "backends they may use", DIM);
    for (i, (b, d)) in [
        ("local model", "their own GPU"),
        ("own Anthropic API key", "billed to them"),
        ("Claude Code", "their own login, via /claude"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = format!("{b:<22}");
        t.segs(52, 20 + i as i32, &[sg("▣ ", TURQ), sg(&b, FG), sg(d, DIM)]);
    }
    t.segs(
        52,
        23,
        &[
            sg("□ ", FAINT),
            sg("managed HAL key", FAINT),
            sg("   not available for guests", FAINT),
        ],
    );
    t.segs(40, 24, &[sg("mode", DIM)]);
    t.segs(
        52,
        24,
        &[
            sb("auto", TURQ),
            sg("  on by default — it's their own machine and key", DIM),
        ],
    );
    t.text(40, 25, "access", DIM);
    t.segs(
        52,
        25,
        &[
            sg("✓ ", OK),
            sg("their own repo & files   ", FG),
            sg("✓ ", OK),
            sg("public Commons shelf", FG),
        ],
    );
    t.segs(
        52,
        26,
        &[
            sg("✗ ", BAD),
            sg("internal Commons   ", DIM),
            sg("✗ ", BAD),
            sg("org MCP · vaults · cluster", DIM),
        ],
    );
    t.segs(
        52,
        27,
        &[
            sg("✗ ", BAD),
            sg("member list, usage and other sessions", DIM),
        ],
    );
    opts(
        &mut t,
        40,
        29,
        &["Send invite link", "Copy invite code", "Cancel"],
        0,
        50,
    );
    status(
        &mut t,
        39,
        &[
            ("◆ ", VIOLET_L, false),
            ("admin", FG, false),
            ("  ·  guests", DIM, false),
        ],
        "guests cost the org $0 ",
    );
    t
}

pub fn guest_side(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    t.frame(
        1,
        1,
        COLS - 2,
        20,
        BORDER,
        Some("Welcome to HAL"),
        Some("guest · 30 days"),
    );
    sprites::draw(&mut t, 4, 3, pose("idle"), f);
    t.segs(40, 3, &[sb("Namaste, Dorje!  ", WHITE)]);
    role(&mut t, 57, 3, Role::Guest);
    t.text(
        40,
        4,
        "Sanjay at Himalaya AI Labs invited you to try HAL.",
        DIM,
    );
    t.put(
        40,
        6,
        "Pick how HAL runs models — you bring the compute:",
        WHITE,
        None,
        true,
    );
    let items = [
        (
            "Local model on this machine",
            "free · llama.cpp found · himalaya-gemma4 available",
            true,
        ),
        (
            "My own Anthropic API key",
            "billed to you · stored in your keychain",
            false,
        ),
        (
            "My Claude Code login",
            "HAL drives your claude CLI and mirrors it",
            false,
        ),
    ];
    for (i, (a, b, sel)) in items.into_iter().enumerate() {
        let y = 8 + i as i32 * 3;
        if sel {
            t.fill(40, y, 68, 2, sel_tint());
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
    }
    t.segs(
        40,
        17,
        &[sg("✗ ", FAINT), sg("HAL managed key — members only", FAINT)],
    );
    t.text(
        40,
        18,
        "HAL never charges you or the lab for a guest session.",
        FAINT,
    );
    toast(
        &mut t,
        2,
        22,
        COLS - 4,
        Tone::Info,
        "Commons: public shelf only",
        "42 findings HAL has made public. Internal findings and team skills are members-only.",
    );
    toast(
        &mut t,
        2,
        25,
        COLS - 4,
        Tone::Ok,
        "Auto mode on  ·  HAL edits and runs commands without asking",
        "Still asks before: deleting outside this folder, force-push, or over $5 on your key. ⇧tab to switch.",
    );
    toast(
        &mut t,
        2,
        28,
        COLS - 4,
        Tone::Warn,
        "Guest access ends in 3 days",
        "Your local settings stay on your machine. Press m to ask for membership, x to ask for more time.",
    );
    prompt(
        &mut t,
        33,
        "Ask HAL to build, fix or explain something…",
        true,
    );
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("guest", FG, false),
            ("  ·  ", DIM, false),
            ("auto mode", OK, false),
            ("  ·  local · himalaya-gemma4-4b-it", DIM, false),
        ],
        "org cost $0 · 27 days left ",
    );
    t
}

pub fn admin_teams(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    admin_header(&mut t);
    t.segs(
        2,
        2,
        &[
            sb("hal admin", WHITE),
            sg("  ›  teams", DIM),
            sg("  (10)", TURQ),
        ],
    );
    let data = [
        ("Vision", "Rabin", 6, 900, 512, "team"),
        ("Voice", "Sita", 4, 600, 221, "team"),
        ("Pretraining", "Bibek", 7, 1500, 1190, "team"),
        ("Embedding", "Nisha", 3, 400, 96, "team"),
        ("Tokenizer", "Kiran", 4, 1200, 459, "team"),
        ("Benchmark", "Prakriti", 3, 500, 188, "all HAL"),
        ("Safety & Align", "Asmita", 3, 700, 340, "sealed"),
        ("Project Dev", "Suman", 5, 300, 64, "team"),
        ("Agentic", "Bibek", 4, 800, 402, "team"),
        ("Fullstack", "Roshan", 5, 400, 233, "team"),
    ];
    let rows: Vec<Vec<TCell>> = data
        .iter()
        .map(|&(n, lead, m, pool, sp, vis)| {
            let vc = match vis {
                "all HAL" => OK,
                "sealed" => BAD,
                _ => DIM,
            };
            vec![
                TCell::badge(n, team_color(n)),
                TCell::col(lead, FG),
                TCell::col(&m.to_string(), FG),
                TCell::col(&format!("${sp}"), FG),
                TCell::col(&format!("/ ${pool}"), DIM),
                TCell::col(vis, vc),
            ]
        })
        .collect();
    t.fill(2, 10, 64, 1, sel_tint());
    table(
        &mut t,
        3,
        4,
        &[
            ("team", 15, Align::Left),
            ("lead", 9, Align::Left),
            ("ppl", 3, Align::Right),
            ("spent", 6, Align::Right),
            ("pool", 7, Align::Left),
            ("default", 8, Align::Left),
        ],
        &rows,
        true,
        false,
    );
    t.put(2, 10, "❯", TURQ, None, true);
    t.frame(68, 4, 43, 13, BORDER, Some("how it fits together"), None);
    for (i, (a, b)) in [
        ("role", "what you can do"),
        ("team", "what you can see"),
        ("lead", "admin for one team"),
        ("pool", "team budget, split per member"),
        ("default", "findings stay in the team"),
        ("sealed", "nothing leaves, not even titles"),
    ]
    .into_iter()
    .enumerate()
    {
        let a = format!("{a:<8}");
        t.segs(71, 5 + i as i32 * 2, &[sb(&a, TURQ), sg(b, FG)]);
    }
    t.boxed(
        1,
        17,
        COLS - 2,
        17,
        TURQ,
        Some("◆ Tokenizer team"),
        TURQ,
        Some("lead: Kiran · pool $1,200"),
        DIM,
        None,
    );
    t.text(4, 19, "members", DIM);
    let mem = [
        ("Kiran", Role::Engineer, "lead"),
        ("Anisha", Role::Researcher, ""),
        ("Prakriti", Role::Researcher, "also Benchmark"),
        ("Sujan", Role::Intern, ""),
    ];
    for (i, (n, r, note)) in mem.into_iter().enumerate() {
        let y = 20 + i as i32;
        t.text(4, y, &format!("{n:<10}"), WHITE);
        role(&mut t, 14, y, r);
        if !note.is_empty() {
            t.text(28, y, note, if note == "lead" { TURQ } else { DIM });
        }
    }
    t.text(4, 25, "budget pool", DIM);
    for (i, (n, v, c)) in [
        ("Kiran", 180, 400),
        ("Anisha", 212, 400),
        ("Prakriti", 47, 250),
        ("Sujan", 20, 50),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 26 + i as i32;
        t.text(4, y, &format!("{n:<10}"), FG);
        meter(&mut t, 14, y, 14, v as f64 / c as f64, TURQ, FAINT);
        t.text(30, y, &format!("${v}/{c}"), DIM);
    }
    t.text(4, 31, "lead can top up within the pool", FAINT);
    t.text(44, 19, "owned by the team", DIM);
    let res = [
        ("repos", "HimalayaAI/tokenizer · nepali-normalise"),
        ("commons", "186 findings · default: team only"),
        ("skills", "nepali-normalise · tok-bench"),
        ("mcp", "github (these repos) · hf-hub"),
        ("vaults", "hf-write-token (tokenizer org)"),
        ("gpu queue", "hal-cluster/tok · 2×A100"),
    ];
    for (i, (k, v)) in res.into_iter().enumerate() {
        let k = format!("{k:<10}");
        t.segs(44, 20 + i as i32, &[sg(&k, TURQ), sg(v, FG)]);
    }
    t.text(44, 27, "shared with", DIM);
    let mut x = 56;
    for (n, how) in [("Benchmark", "⇄"), ("Pretraining", "→")] {
        x = team(&mut t, x, 27, n) + 1;
        x = t.text(x, 27, &format!("{how}  "), DIM);
    }
    t.text(44, 28, "⇄ both ways   → they can read ours", FAINT);
    t.text(44, 30, "n add  m move  s sharing  l lead  g guest", FAINT);
    status(
        &mut t,
        39,
        &[
            ("◆ ", VIOLET_L, false),
            ("admin", FG, false),
            ("  ·  teams", DIM, false),
        ],
        "10 teams · 44 members ",
    );
    t
}

/// Explicit cross-team links (owner, reader) → S shared, R on request, X sealed.
fn share_link(ow: &str, vw: &str) -> Option<char> {
    Some(match (ow, vw) {
        ("Tokenizer", "Benchmark")
        | ("Benchmark", "Tokenizer")
        | ("Tokenizer", "Pretraining")
        | ("Pretraining", "Tokenizer")
        | ("Embedding", "Agentic")
        | ("Agentic", "Fullstack")
        | ("Fullstack", "Agentic")
        | ("Project Dev", "Fullstack")
        | ("Fullstack", "Project Dev") => 'S',
        ("Agentic", "Embedding")
        | ("Vision", "Voice")
        | ("Voice", "Vision")
        | ("Pretraining", "Embedding") => 'R',
        ("Safety & Align", "Benchmark") => 'X',
        _ => return None,
    })
}

pub fn team_sharing(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    admin_header(&mut t);
    t.segs(
        2,
        2,
        &[sb("hal admin", WHITE), sg("  ›  teams  ›  sharing", DIM)],
    );
    let short = [
        "VIS", "VOI", "PRE", "EMB", "TOK", "BEN", "SAF", "PRJ", "AGT", "FUL",
    ];
    t.text(4, 4, "owner ↓ reader →", DIM);
    let x0 = 23;
    for (j, sname) in short.iter().enumerate() {
        t.put(
            x0 + j as i32 * 5,
            4,
            sname,
            team_color(TEAMS[j]),
            None,
            true,
        );
    }
    for (i, ow) in TEAMS.iter().enumerate() {
        let y = 6 + i as i32 * 2;
        team(&mut t, 4, y, ow);
        for (j, vw) in TEAMS.iter().enumerate() {
            let x = x0 + j as i32 * 5;
            if ow == vw {
                t.text(x + 1, y, "■", team_color(ow));
                continue;
            }
            // reference: Benchmark shares with all; Safety's own row is sealed;
            // everything else comes from the explicit link table.
            let k = if *ow == "Benchmark" {
                'S'
            } else if *ow == "Safety & Align" {
                'X'
            } else {
                share_link(ow, vw).unwrap_or('·')
            };
            let (sym, col) = match k {
                'S' => ("●", OK),
                'R' => ("◐", WARN),
                'X' => ("✗", BAD),
                _ => ("·", FAINT),
            };
            t.text(x + 1, y, sym, col);
        }
    }
    let lx = 75;
    t.frame(lx - 2, 4, COLS - lx + 1, 14, BORDER, Some("legend"), None);
    for (i, (sym, col, d)) in [
        ("■", TURQ, "own team"),
        ("●", OK, "shared — appears in search"),
        ("◐", WARN, "on request — title only"),
        ("·", FAINT, "not shared — invisible"),
        ("✗", BAD, "sealed — invisible, no titles"),
    ]
    .into_iter()
    .enumerate()
    {
        let s = format!("{sym}  ");
        t.segs(lx, 6 + i as i32 * 2, &[sb(&s, col), sg(d, FG)]);
    }
    t.text(lx, 16, "Benchmark shares results with all.", DIM);
    t.boxed(
        lx - 2,
        19,
        COLS - lx + 1,
        15,
        BAD,
        Some("Safety & Alignment · sealed"),
        BAD,
        None,
        DIM,
        None,
    );
    for (i, l) in [
        "red-team prompts, jailbreaks and",
        "eval sets never leave the team",
        "",
        "admins see the team, not the",
        "content; reading it needs the",
        "lead + one admin to approve",
        "",
        "own encryption key · own audit",
    ]
    .into_iter()
    .enumerate()
    {
        t.text(lx, 21 + i as i32, l, if l.is_empty() { DIM } else { FG });
    }
    t.frame(
        1,
        27,
        70,
        7,
        BORDER,
        Some("policy as code"),
        Some("~/.hal/org/teams.toml"),
    );
    for (i, c) in [
        r#"[team.tokenizer]  lead="kiran"  share={benchmark="both"}"#,
        r#"[team.safety]     sealed=true  approve=["lead","admin"]"#,
        r#"[defaults]        findings="team"  cross_team="deny""#,
    ]
    .into_iter()
    .enumerate()
    {
        let s: String = c.chars().take(67).collect();
        t.text(
            3,
            29 + i as i32,
            &s,
            if c.starts_with('[') { TEAL } else { FG },
        );
    }
    status(
        &mut t,
        39,
        &[
            ("◆ ", VIOLET_L, false),
            ("admin", FG, false),
            ("  ·  sharing", DIM, false),
        ],
        "changes need the owner team lead ",
    );
    t
}

pub fn member_teams(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    member_header(&mut t);
    t.frame(60, 1, 51, 7, BORDER, Some("switch team"), Some("ctrl+g"));
    t.segs(62, 3, &[sb("❯ ", TURQ)]);
    team(&mut t, 64, 3, "Tokenizer");
    t.text(77, 3, "pool $250 · 186 findings", DIM);
    t.text(62, 4, "  ", FG);
    team(&mut t, 64, 4, "Benchmark");
    t.text(77, 4, "pool $150 · 94 findings", DIM);
    t.text(
        64,
        6,
        "switching changes Commons, MCP, vaults and pool",
        FAINT,
    );
    user(
        &mut t,
        9,
        "what do we know about matra handling in tokenizers?",
    );
    t.frame(
        1,
        11,
        COLS - 2,
        13,
        BORDER,
        Some("◆ commons · team-scoped search"),
        Some("as Tokenizer"),
    );
    t.segs(4, 13, &[sg("your team  ", DIM)]);
    team(&mut t, 15, 13, "Tokenizer");
    t.segs(
        4,
        14,
        &[
            sg("◆ ", TURQ),
            sg("Matra handling in sentencepiece", WHITE),
            sg("   Kiran · 12d · conflict flagged", DIM),
        ],
    );
    t.segs(
        4,
        15,
        &[
            sg("◆ ", TURQ),
            sg("Why gemma4 splits ksha", WHITE),
            sg("   Rojina · 3w", DIM),
        ],
    );
    t.segs(4, 17, &[sg("shared with you  ", DIM)]);
    team(&mut t, 21, 17, "Pretraining");
    t.segs(
        4,
        18,
        &[
            sg("◆ ", TURQ),
            sg("Matra frequency in the HimalayaGPT corpus", WHITE),
            sg("   Bibek · 5d", DIM),
        ],
    );
    t.segs(4, 20, &[sg("other teams  ", DIM)]);
    team(&mut t, 17, 20, "Voice");
    t.segs(
        4,
        21,
        &[
            sg("◐ ", WARN),
            sg("1 finding: \"Matra errors in ASR transcripts\"", FG),
            sg("   on request", DIM),
        ],
    );
    t.segs(
        4,
        22,
        &[
            ("r", NAVY, true, Some(TURQ)),
            sg(" ask Sita (Voice lead) for access", FG),
            sg("   — sealed and unshared teams are never listed", FAINT),
        ],
    );
    t.frame(
        1,
        25,
        COLS - 2,
        10,
        TURQ,
        Some("◆ share this finding"),
        None,
    );
    let vis = [
        ("only me", false, ""),
        ("Tokenizer team", true, "default"),
        ("Tokenizer + Benchmark", false, "your two teams"),
        ("all of HAL", false, "lead approves"),
        ("public shelf (guests)", false, "lead + admin approve"),
    ];
    for (i, (v, on, note)) in vis.into_iter().enumerate() {
        let v = format!("{v:<24}");
        t.segs(
            4,
            27 + i as i32,
            &[
                sg(if on { "◉ " } else { "○ " }, if on { TURQ } else { DIM }),
                sg(&v, if on { WHITE } else { FG }),
                sg(note, DIM),
            ],
        );
    }
    t.text(56, 27, "HAL checks before sharing:", DIM);
    t.segs(
        56,
        28,
        &[sg("✓ ", OK), sg("no secrets or keys in the text", FG)],
    );
    t.segs(
        56,
        29,
        &[sg("✓ ", OK), sg("no Safety-team sources cited", FG)],
    );
    t.segs(
        56,
        30,
        &[sg("✓ ", OK), sg("source repo is visible to readers", FG)],
    );
    prompt(
        &mut t,
        36,
        "Ask HAL to build, fix or explain something…",
        true,
    );
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("Tokenizer", FG, false),
            ("  ·  researcher", DIM, false),
        ],
        "pool $47 / $250 ",
    );
    t
}

pub fn settings_sharing(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    member_header(&mut t);
    t.segs(2, 2, &[sb("/settings", WHITE), sg("  ›  sharing", DIM)]);
    let mut x = 60;
    for tb in ["general", "models", "sharing", "yeti", "keys"] {
        x = if tb == "sharing" {
            badge(&mut t, x, 2, tb, NAVY, TURQ)
        } else {
            t.text(x, 2, &format!(" {tb} "), DIM)
        } + 1;
    }
    // left: my choices
    t.frame(1, 4, 68, 31, BORDER, Some("my findings"), None);
    t.put(4, 6, "when HAL finishes a task", WHITE, None, true);
    for (i, (o, on)) in [
        ("ask me each time", true),
        ("share automatically using the rules below", false),
        ("never share — keep everything private", false),
    ]
    .into_iter()
    .enumerate()
    {
        t.segs(
            4,
            7 + i as i32,
            &[
                sg(if on { "◉ " } else { "○ " }, if on { TURQ } else { DIM }),
                sg(o, if on { WHITE } else { FG }),
            ],
        );
    }
    t.put(4, 11, "share new findings with", WHITE, None, true);
    t.text(
        4,
        12,
        "space toggles · teams you can choose are set by your leads",
        FAINT,
    );
    let teams_rows = [
        ("Tokenizer", "on", "your team · always"),
        ("Benchmark", "on", "your team"),
        ("Pretraining", "on", "shared by lead"),
        ("Embedding", "off", "needs lead approval"),
        ("Vision", "off", "needs lead approval"),
        ("Voice", "off", "needs lead approval"),
        ("Agentic", "off", "needs lead approval"),
        ("Safety & Align", "lock", "sealed team"),
    ];
    for (i, (tn, st, note)) in teams_rows.into_iter().enumerate() {
        let y = 13 + i as i32;
        if i == 3 {
            t.fill(3, y, 64, 1, sel_tint());
            t.put(3, y, "❯", TURQ, None, true);
        }
        let (mark, mc) = match st {
            "on" => ("▣", TURQ),
            "off" => ("□", DIM),
            _ => ("⊘", BAD),
        };
        t.put(5, y, mark, mc, None, true);
        team(&mut t, 7, y, tn);
        t.text(25, y, note, if st != "lock" { DIM } else { BAD });
    }
    t.text(4, 21, "all of HAL", DIM);
    t.text(18, 21, "□  lead approves each one", FG);
    t.text(4, 22, "public shelf", DIM);
    t.text(18, 22, "□  lead + admin approve · guests read", FG);
    t.put(4, 24, "per-project overrides", WHITE, None, true);
    for (i, (p, v, c)) in [
        ("~/code/nepali-tokenizer", "rules above", TURQ),
        ("~/code/asr-eval", "only me", WARN),
        ("~/code/client-xyz", "never share", BAD),
    ]
    .into_iter()
    .enumerate()
    {
        let p = format!("{p:<28}");
        t.segs(4, 25 + i as i32, &[sg(&p, FG), sg(v, c)]);
    }
    t.text(4, 28, "a  add project   d remove", FAINT);
    t.put(
        4,
        30,
        "never share findings that mention",
        WHITE,
        None,
        true,
    );
    t.segs(
        4,
        31,
        &[
            sg("paths  ", DIM),
            sg("data/private/**  .env*  secrets/", TEAL),
        ],
    );
    t.segs(
        4,
        32,
        &[sg("tags   ", DIM), sg("#client  #unpublished", TEAL)],
    );
    // right: preview + limits
    t.frame(70, 4, 41, 13, TURQ, Some("◆ who will see it"), None);
    t.text(72, 6, "your next finding in this repo:", DIM);
    for (i, (tn, n)) in [("Tokenizer", 4), ("Benchmark", 3), ("Pretraining", 7)]
        .into_iter()
        .enumerate()
    {
        team(&mut t, 72, 8 + i as i32, tn);
        t.text(89, 8 + i as i32, &format!("{n} people"), FG);
    }
    t.segs(72, 12, &[sb("13 people", WHITE), sg(" · 3 teams", DIM)]);
    t.text(72, 14, "not Embedding, Vision, Voice,", DIM);
    t.text(72, 15, "Agentic, Safety or guests", DIM);
    t.frame(70, 18, 41, 17, BORDER, Some("limits from your leads"), None);
    let lim: [(&str, &str, &[&str]); 3] = [
        (
            "Kiran",
            "Tokenizer lead",
            &["may share to Benchmark,", "Pretraining without asking"],
        ),
        ("Prakriti", "Benchmark lead", &["results may go to all HAL"]),
        (
            "Sanjay",
            "admin",
            &["Safety sealed · public needs", "lead + admin"],
        ),
    ];
    let mut y = 20;
    for (n, r, ls) in lim {
        let n = format!("{n} ");
        t.segs(72, y, &[sb(&n, WHITE), sg(r, DIM)]);
        y += 1;
        for l in ls {
            t.text(74, y, l, FG);
            y += 1;
        }
        y += 1;
    }
    t.text(72, 32, "r request another team", FAINT);
    t.text(2, 36, "existing findings  ", DIM);
    t.text(21, 36, "186 shared with Tokenizer", FG);
    t.segs(
        48,
        36,
        &[
            ("b", NAVY, true, Some(TURQ)),
            sg(" apply these rules to old findings too", FG),
        ],
    );
    t.text(
        2,
        37,
        "changes are logged · teammates who already read a finding keep their notes",
        FAINT,
    );
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("settings", FG, false),
            ("  ·  sharing", DIM, false),
        ],
        "saved · syncs to all your devices ",
    );
    t
}
