//! Screens 24–32: context & cache, budgets, refusals, batch, browser use,
//! files & citations, memory & advisor, skills, admin security.
//! reference screens2.context … screens2.admin_sec.

use super::ScreenFn;
use crate::kit::*;
use crate::sprites::{self, Canvas, Pose};
use crate::term::*;

const R: i32 = 40;
const SON: &str = "claude-sonnet-5-5";
const PH: &str = "Ask HAL to build, fix or explain something…";

pub fn registry() -> Vec<(&'static str, ScreenFn)> {
    vec![
        ("24_context_cache", context as ScreenFn),
        ("25_budgets", budgets as ScreenFn),
        ("26_refusals_errors", refusals as ScreenFn),
        ("27_batch_schedule", batch as ScreenFn),
        ("28_computer_browser", computer as ScreenFn),
        ("29_files_citations", files as ScreenFn),
        ("30_memory_advisor", memory_adv as ScreenFn),
        ("31_skills", skills as ScreenFn),
        ("32_admin_security", admin_sec as ScreenFn),
    ]
}

/// Plain segment.
fn s(text: &str, fg: Rgb) -> Seg<'_> {
    (text, fg, false, None)
}

/// Bold segment.
fn b(text: &str, fg: Rgb) -> Seg<'_> {
    (text, fg, true, None)
}

/// Key badge segment (navy on turquoise, bold).
fn key(text: &str) -> Seg<'_> {
    (text, NAVY, true, Some(TURQ))
}

fn base(model: &str) -> Term {
    let mut t = Term::new(COLS, R);
    header(&mut t, model, "anisha", Role::Researcher);
    t
}

fn kv12(t: &mut Term, x: i32, y: i32, k: &str, v: &str, note: Option<&str>) {
    kv(t, x, y, k, v, 12, TURQ, note);
}

fn kv_w(t: &mut Term, x: i32, y: i32, k: &str, v: &str, kw: i32, note: Option<&str>) {
    kv(t, x, y, k, v, kw, TURQ, note);
}

fn bx(t: &mut Term, x: i32, y: i32, w: i32, h: i32, title: &str, rtitle: Option<&str>) {
    t.frame(x, y, w, h, BORDER, Some(title), rtitle);
}

pub fn context(_f: u32) -> Term {
    let mut t = base(SON);
    t.segs(
        2,
        2,
        &[b("/context", WHITE), s("  141k / 200k tokens", DIM)],
    );
    let segs: [(&str, i32, Rgb); 6] = [
        ("system", 4, VIOLET_L),
        ("tools", 6, BLUE_L),
        ("commons", 5, TEAL),
        ("files", 22, CYAN),
        ("history", 30, TURQ),
        ("thinking", 3, LEAF_L),
    ];
    let mut x = 2;
    for &(_, w, c) in &segs {
        t.text(x, 4, &"█".repeat(w as usize), c);
        x += w;
    }
    t.text(x, 4, &"░".repeat((100 - x + 2).max(0) as usize), FAINT);
    let mut x = 2;
    for &(nm, w, c) in &segs {
        t.segs(x.min(90), 5, &[s("■ ", c), s(nm, DIM)]);
        x += w.max(nm.chars().count() as i32 + 3);
    }
    bx(&mut t, 1, 7, 55, 13, "prompt cache", None);
    t.segs(
        4,
        9,
        &[
            s("hit rate  ", DIM),
            b("91%", OK),
            s("  last 20 turns", DIM),
        ],
    );
    meter(&mut t, 4, 10, 48, 0.91, OK, FAINT);
    kv12(&mut t, 4, 12, "mode", "automatic", Some("moves with chat"));
    kv12(&mut t, 4, 13, "lifetime", "5 min", Some("1 h: Engineer+"));
    kv12(
        &mut t,
        4,
        14,
        "pinned",
        "system + tools + commons",
        Some("explicit"),
    );
    toast(
        &mut t,
        3,
        16,
        51,
        Tone::Warn,
        "Last turn missed the cache",
        "tools list changed at block 2 → see diagnostics",
    );
    bx(&mut t, 57, 7, 54, 13, "cache diagnostics", None);
    t.text(60, 9, "prefix compared with previous request", DIM);
    for (i, (blk, st, c)) in [
        ("system prompt", "same", OK),
        ("tools (65)", "changed: +notion.search", BAD),
        ("commons pins", "not reached", DIM),
        ("history", "not reached", DIM),
    ]
    .into_iter()
    .enumerate()
    {
        let blk = format!("{blk:<15}");
        t.segs(60, 11 + i as i32, &[s(&blk, FG), s(st, c)]);
    }
    t.text(
        60,
        16,
        "fix: offer notion mid-conversation instead of",
        FAINT,
    );
    t.text(
        60,
        17,
        "editing the tools array → prefix stays cached",
        FAINT,
    );
    bx(&mut t, 1, 21, 55, 12, "compaction", None);
    opts(
        &mut t,
        4,
        23,
        &[
            "Compact now, keep last 6 turns word for word",
            "Compact in background, keep working",
            "Summarise everything",
            "Auto at 85% (on)",
        ],
        0,
        50,
    );
    t.text(4, 28, "Packing the rucksack:", TURQ);
    t.text(4, 29, "saves ~96k tokens", DIM);
    t.text(4, 30, "kept-turn thinking stays valid", DIM);
    sprites::mini(&mut t, 44, 27);
    bx(
        &mut t,
        57,
        21,
        54,
        12,
        "context editing · system notes",
        None,
    );
    t.segs(
        60,
        23,
        &[
            s("✓ ", OK),
            s("clear old tool results  ", FG),
            s("(-31k, 14 results)", DIM),
        ],
    );
    t.segs(
        60,
        24,
        &[
            s("✓ ", OK),
            s("clear old thinking blocks  ", FG),
            s("(-6k)", DIM),
        ],
    );
    t.segs(60, 26, &[s("◆ ", VIOLET_L), s("mid-conversation note", FG)]);
    t.text(62, 27, "\"Now in review mode: don't edit files.\"", DIM);
    t.segs(
        62,
        28,
        &[
            s("scope  ", DIM),
            s("until next message", TURQ),
            s("  · 0 tokens after", FAINT),
        ],
    );
    t.segs(
        60,
        30,
        &[
            s("threads ", DIM),
            s("only new messages sent each turn", FG),
        ],
    );
    prompt(&mut t, 34, PH, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("ask mode", FG, false),
            ("  ·  ctx 71%", WARN, false),
        ],
        "cache 91% · auto-compact at 85% ",
    );
    t
}

pub fn budgets(_f: u32) -> Term {
    let mut t = base(SON);
    user(&mut t, 2, "/budget");
    bx(
        &mut t,
        1,
        4,
        55,
        16,
        "session budget",
        Some("set by you · capped by admin"),
    );
    t.segs(4, 6, &[b("$11.40", WHITE), s(" of $15.00", DIM)]);
    meter(&mut t, 4, 7, 48, 11.4 / 15.0, WARN, FAINT);
    t.text(4, 9, "per-model spend", DIM);
    for (i, (m, v, p)) in [
        ("sonnet-5-5", "$9.80", 0.65),
        ("haiku-5-5", "$0.40", 0.03),
        ("claude code bridge", "$1.20", 0.08),
        ("local", "$0.00", 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 10 + i as i32;
        t.text(4, y, &format!("{m:<20}"), FG);
        meter(&mut t, 25, y, 18, p, TURQ, FAINT);
        t.text(45, y, v, DIM);
    }
    t.text(4, 15, "monthly: $212 of $400 (Researcher cap)", DIM);
    t.text(4, 17, "b change   l downgrade at 90%", FAINT);
    bx(
        &mut t,
        57,
        4,
        54,
        16,
        "task budget",
        Some("tokens for this agentic loop"),
    );
    t.segs(60, 6, &[b("84k", WHITE), s(" of 120k tokens", DIM)]);
    meter(&mut t, 60, 7, 47, 0.7, TURQ, FAINT);
    t.text(60, 9, "HAL tells Claude how much room it has, so", FG);
    t.text(60, 10, "it plans to finish before running out.", FG);
    blocks(&mut t, 60, 12, 5, 3, TURQ);
    t.text(67, 12, "3/5 plan steps done", DIM);
    t.text(60, 14, "estimated to finish at ~108k", OK);
    toast(
        &mut t,
        2,
        21,
        COLS - 4,
        Tone::Warn,
        "Session at 76% of $15",
        "Remaining steps: tests + benchmark (≈ $2.10). Continue?",
    );
    toast(
        &mut t,
        2,
        24,
        COLS - 4,
        Tone::Bad,
        "Session budget reached  ·  stopped safely",
        "Work so far is saved. Finish locally for free, raise the budget, or ask an admin.",
    );
    opts(
        &mut t,
        4,
        27,
        &[
            "Finish on himalaya-gemma4 (local, free)",
            "Raise session budget to $20  (within your cap)",
            "Stop here and summarise",
        ],
        0,
        70,
    );
    prompt(&mut t, 33, PH, true);
    status(
        &mut t,
        39,
        &[("◆ ", TURQ, false), ("ask mode", FG, false)],
        "$11.40 / $15  ·  84k / 120k tok ",
    );
    t
}

pub fn refusals(f: u32) -> Term {
    let mut t = base(SON);
    stage(
        &mut t,
        2,
        14,
        Pose::Whiteout,
        "◆ whiteout",
        &[
            b("Whiteout  ", WARN),
            s("HAL hit a snag and is regrouping", DIM),
        ],
        &[
            StageLine::Segs(vec![
                s("529 overloaded ", BAD),
                s("from api.anthropic.com", DIM),
            ]),
            StageLine::Segs(vec![
                s("retry 2 of 4 in ", DIM),
                b("3s", WHITE),
                s("  (exponential backoff)", FAINT),
            ]),
            StageLine::Dim(""),
            StageLine::Segs(vec![
                key("r"),
                s(" retry now   ", FG),
                key("l"),
                s(" continue on local   ", FG),
                key("esc"),
                s(" stop", FG),
            ]),
        ],
        f,
        "",
        WARN,
        WARN,
    );
    toast(
        &mut t,
        2,
        17,
        COLS - 4,
        Tone::Info,
        "Declined by a safety classifier  ·  handled as a normal reply",
        "HAL showed the reply as is. Rephrase, or retry on a fallback model below.",
    );
    toast(
        &mut t,
        2,
        20,
        COLS - 4,
        Tone::Hal,
        "Retried on claude-sonnet-5-5 automatically  ·  server-side fallback",
        "One response returned. Billed as if it ran there from the start (fallback credit).",
    );
    toast(
        &mut t,
        2,
        23,
        COLS - 4,
        Tone::Warn,
        "Stream stopped  ·  stop_reason: refusal",
        "Partial text kept above the line. Nothing was written to files.",
    );
    toast(
        &mut t,
        2,
        26,
        COLS - 4,
        Tone::Bad,
        "Network lost",
        "Your message is queued and will send when you reconnect. Local model still available.",
    );
    t.text(
        2,
        29,
        "fallback order (client-side, from policy):  claude-sonnet-5-5 → claude-haiku-5-5 → local",
        DIM,
    );
    t.text(
        2,
        30,
        "HAL never retries a refusal silently on a weaker model without telling you.",
        FAINT,
    );
    prompt(&mut t, 33, PH, true);
    status(
        &mut t,
        39,
        &[("◆ ", TURQ, false), ("retrying", WARN, false)],
        "attempt 2/4 ",
    );
    t
}

pub fn batch(f: u32) -> Term {
    let mut t = base(SON);
    user(
        &mut t,
        2,
        "/batch run eval/prompts_npi.jsonl on haiku and sonnet",
    );
    stage(
        &mut t,
        4,
        13,
        Pose::Caravan,
        "◆ batch",
        &[
            b("Leading the yak caravan  ", TURQ),
            s("1,000 requests · half price", DIM),
        ],
        &[
            StageLine::Segs(vec![s("haiku   ", DIM)]),
            StageLine::Segs(vec![s("sonnet  ", DIM)]),
            StageLine::Dim(""),
            StageLine::Segs(vec![
                s("est. ", DIM),
                s("$3.80", TURQ),
                s(" vs $7.60 live  ·  usually < 1 h", DIM),
            ]),
            StageLine::Segs(vec![
                s("you can close HAL — results land in ", DIM),
                s("results/batch_17/", TURQ),
            ]),
        ],
        f,
        "msgbatch_01H…",
        BORDER,
        TURQ,
    );
    meter(&mut t, 48, 7, 40, 0.82, TURQ, FAINT);
    t.text(90, 7, "410 / 500", DIM);
    meter(&mut t, 48, 8, 40, 0.46, TURQ, FAINT);
    t.text(90, 8, "231 / 500", DIM);
    bx(&mut t, 1, 18, 55, 15, "/chiya  background jobs", None);
    let jobs = [
        ("watch", "pytest -q --looponfail", "running", "14m"),
        ("train", "hal-cluster job 8812 (2×A100)", "running", "2h"),
        ("index", "commons re-embed", "done", "—"),
        ("serve", "llama.cpp server :8080", "running", "1d"),
    ];
    for (i, (n, c, st, tm)) in jobs.into_iter().enumerate() {
        let y = 20 + i as i32 * 2;
        let mark = if st == "running" { "● " } else { "✓ " };
        let n = format!("{n:<6}");
        let c: String = c.chars().take(34).collect();
        t.segs(
            4,
            y,
            &[
                s(mark, if st == "done" { OK } else { TURQ }),
                b(&n, WHITE),
                s(&c, FG),
            ],
        );
        t.rput(53, y, tm, DIM, None, false);
    }
    t.text(4, 29, "j attach   k stop   l logs", FAINT);
    bx(
        &mut t,
        57,
        18,
        54,
        15,
        "scheduled · webhooks",
        Some("Engineer+"),
    );
    let sch = [
        ("nightly-eval", "0 2 * * *", "next 02:00"),
        ("weekly-commons-tidy", "Sun 06:00", "next Sun"),
        ("hf-release-check", "every 6h", "next 15:00"),
    ];
    for (i, (n, c, nx)) in sch.into_iter().enumerate() {
        let n = format!("{n:<20}");
        let c = format!("{c:<11}");
        t.segs(
            60,
            20 + i as i32,
            &[s("◷ ", TURQ), s(&n, WHITE), s(&c, DIM), s(nx, FAINT)],
        );
    }
    t.text(60, 24, "webhooks", DIM);
    for (i, (ev, url)) in [
        ("session.completed", "→ slack #hal-runs"),
        ("budget.exceeded", "→ admin email"),
        ("batch.ended", "→ hal-cluster"),
    ]
    .into_iter()
    .enumerate()
    {
        let ev = format!("{ev:<19}");
        t.segs(60, 25 + i as i32, &[s("↗ ", TURQ), s(&ev, FG), s(url, DIM)]);
    }
    t.text(60, 29, "n new schedule   w add webhook", FAINT);
    prompt(&mut t, 34, PH, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("1 batch · 3 background jobs", FG, false),
        ],
        "ctx ▰▱▱▱▱▱▱▱▱▱ 9% ",
    );
    t
}

/// The half-block "screenshot" of the dataset page in the browser panel.
fn browser_canvas() -> Canvas {
    let (w, h) = (56, 38);
    let mut c = Canvas::new(w, h);
    let mut px = |x: i32, y: i32, col: Rgb| c.px[(y * w + x) as usize] = Some(col);
    for y in 0..h {
        for x in 0..w {
            px(x, y, hx("#F5F7FA"));
        }
    }
    for x in 0..w {
        for y in 0..4 {
            px(x, y, hx("#E3E8EF"));
        }
    }
    for x in 3..30 {
        px(x, 1, WHITE);
        px(x, 2, WHITE);
    }
    for y in 7..10 {
        for x in 4..26 {
            px(x, y, hx("#1F2937"));
        }
    }
    for i in 0..6 {
        for x in 4..50 - (i * 5) % 17 {
            px(x, 13 + i * 3, hx("#9AA5B4"));
        }
    }
    for y in 30..34 {
        for x in 36..52 {
            px(x, y, hx("#FF9D00"));
        }
    }
    // cursor highlight
    for y in 29..35 {
        px(35, y, TURQ);
        px(52, y, TURQ);
    }
    for x in 35..53 {
        px(x, 29, TURQ);
        px(x, 34, TURQ);
    }
    c
}

pub fn computer(_f: u32) -> Term {
    let mut t = base(SON);
    user(
        &mut t,
        2,
        "open the HF dataset page for flores-200 npi and download the devtest split",
    );
    bx(
        &mut t,
        1,
        4,
        60,
        22,
        "browser · headless chromium",
        Some("1280×800"),
    );
    browser_canvas().blit(&mut t, 3, 5);
    t.text(3, 25, "huggingface.co/datasets/…/flores_200", DIM);
    bx(&mut t, 62, 4, 49, 22, "actions", None);
    let acts = [
        ("✓", "navigate", "huggingface.co/datasets/…"),
        ("✓", "screenshot", ""),
        ("✓", "click", "\"Files and versions\""),
        ("✓", "scroll", "down 3"),
        ("◐", "click", "\"devtest/npi_Deva.parquet ↓\""),
    ];
    for (i, (m, a, d)) in acts.into_iter().enumerate() {
        let m2 = format!("{m} ");
        let a = format!("{a:<11}");
        let d: String = d.chars().take(30).collect();
        t.segs(
            64,
            6 + i as i32,
            &[
                s(&m2, if m == "✓" { OK } else { TURQ }),
                s(&a, WHITE),
                s(&d, DIM),
            ],
        );
    }
    t.put(64, 12, "computer use (desktop)", WHITE, None, true);
    t.text(64, 13, "off for your role · Engineer+ with ask", DIM);
    t.text(64, 15, "runs in", DIM);
    t.text(72, 15, "HAL sandbox VM (SDK toolset)", FG);
    t.text(64, 16, "cookies", DIM);
    t.text(72, 16, "fresh profile, no sign-ins", FG);
    t.fill(2, 27, COLS - 4, 5, mix(NAVY, TURQ, 0.10));
    t.segs(
        4,
        27,
        &[
            b("◆ confirm", TURQ),
            s("  this action downloads a file", DIM),
        ],
    );
    t.put(
        4,
        28,
        "Download npi_Deva.parquet (2.1 MB) to data/flores200/ ?",
        WHITE,
        None,
        true,
    );
    t.segs(
        4,
        30,
        &[
            key("1"),
            s(" yes   ", FG),
            key("2"),
            s(" yes for this site   ", FG),
            key("3"),
            s(" no", FG),
        ],
    );
    prompt(&mut t, 33, "take over: type a URL or instruction…", true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("browser", FG, false),
            ("  ·  step 5", DIM, false),
        ],
        "screenshots kept 10 min ",
    );
    t
}

pub fn files(_f: u32) -> Term {
    let mut t = base(SON);
    user(
        &mut t,
        2,
        "what does @papers/indic_tok.pdf say about conjuncts? compare with @figs/fertility.png",
    );
    t.segs(
        2,
        4,
        &[
            s("▤ ", TURQ),
            s("indic_tok.pdf", WHITE),
            s("  41 pages · 2.3 MB · uploaded once → file_011…", DIM),
        ],
    );
    t.segs(
        2,
        5,
        &[
            s("▧ ", TURQ),
            s("fertility.png", WHITE),
            s("  1600×900 · chart", DIM),
        ],
    );
    t.segs(
        2,
        6,
        &[
            s("◎ ", TURQ),
            s("web search", WHITE),
            s(
                "  allowed: arxiv.org, aclanthology.org, huggingface.co",
                DIM,
            ),
            s("  (admin list)", FAINT),
        ],
    );
    bx(&mut t, 1, 8, 72, 24, "answer", None);
    let ans = [
        (
            "The paper treats conjuncts (e.g. क्ष) as single grapheme",
            "¹",
        ),
        (
            "clusters and reports 18% fewer tokens per word than byte-BPE.",
            "",
        ),
        ("", ""),
        (
            "Your chart shows a similar gap: 2.41 → 1.87 on FLORES npi",
            "²",
        ),
        ("(−22%), slightly larger than the paper's Hindi result", "³"),
        (
            "because Nepali text in FLORES has more conjunct-heavy words.",
            "",
        ),
    ];
    for (i, (a, n)) in ans.into_iter().enumerate() {
        let y = 10 + i as i32;
        if a.contains("क्ष") {
            t.text(
                4,
                y,
                "The paper treats conjuncts (e.g.     ) as single grapheme",
                FG,
            );
            t.overlay(36, y, "क्ष", TEAL);
        } else {
            t.text(4, y, a, FG);
        }
        if !n.is_empty() {
            t.put(4 + a.chars().count() as i32 + 1, y, n, TURQ, None, true);
        }
    }
    t.text(4, 17, "citations", DIM);
    let cites = [
        (
            "¹",
            "indic_tok.pdf p.7",
            "\"…conjuncts are kept whole, reducing tokens per word by 18%…\"",
        ),
        ("²", "fertility.png", "bars: bpe 2.41 · deva 1.87"),
        ("³", "aclanthology.org/2025.findings…", "Table 3, Hindi row"),
    ];
    for (i, (n, src, q)) in cites.into_iter().enumerate() {
        let i = i as i32;
        let n = format!("{n} ");
        t.segs(4, 18 + i * 2, &[b(&n, TURQ), s(src, WHITE)]);
        t.text(7, 19 + i * 2, q, DIM);
    }
    t.text(4, 25, "commons sources", DIM);
    t.segs(
        4,
        26,
        &[
            b("⁴ ", TURQ),
            s("finding #881 by Kiran", WHITE),
            s("  cited like a search result", DIM),
        ],
    );
    t.text(
        4,
        28,
        "⏎ on a citation opens the page at that passage",
        FAINT,
    );
    bx(&mut t, 74, 8, 37, 24, "indic_tok.pdf · p.7", None);
    for i in 0..14 {
        let w = 31 - (i * 7) % 9;
        if i != 5 && i != 6 {
            t.text(76, 10 + i, &"▬".repeat(w as usize), FAINT);
        }
    }
    let hl = mix(NAVY, TURQ, 0.25);
    t.fill(76, 15, 32, 2, hl);
    t.put(76, 15, "…conjuncts are kept whole,", WHITE, Some(hl), false);
    t.put(
        76,
        16,
        "reducing tokens per word 18%",
        WHITE,
        Some(hl),
        false,
    );
    t.text(76, 25, "page preview · ←→ pages", FAINT);
    prompt(&mut t, 33, PH, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("ask mode", FG, false),
            ("  ·  3 citations", DIM, false),
        ],
        "ctx ▰▰▰▱▱▱▱▱▱▱ 29% ",
    );
    t
}

pub fn memory_adv(f: u32) -> Term {
    let mut t = base("claude-haiku-5-5 → advisor opus");
    stage(
        &mut t,
        2,
        14,
        Pose::Lantern,
        "◆ advisor",
        &[
            b("Consulting the advisor  ", TURQ),
            s("haiku asks opus for a plan", DIM),
        ],
        &[
            StageLine::Segs(vec![
                s("executor  ", DIM),
                s("claude-haiku-5-5", FG),
                s("  stuck on a failing matra test", DIM),
            ]),
            StageLine::Segs(vec![
                s("advisor   ", DIM),
                s("claude-opus-5-5", VIOLET_L),
                s("  2 consults left this session", DIM),
            ]),
            StageLine::Dim(""),
            StageLine::Segs(vec![
                s("advice: ", DIM),
                s(
                    "\"The test assumes NFC; normalise inputs in the fixture,",
                    FG,
                ),
            ]),
            StageLine::Segs(vec![
                s("         ", DIM),
                s("not in split(). Then re-run only test_matras.\"", FG),
            ]),
        ],
        f,
        "+$0.04",
        BORDER,
        TURQ,
    );
    bx(
        &mut t,
        1,
        17,
        55,
        16,
        "memory",
        Some("~/.hal/memory · team store"),
    );
    let mem = [
        ("me/preferences.md", "prefers pytest -q, NFC everywhere"),
        (
            "me/projects/tokenizer.md",
            "branch feat/deva-pretok, open TODOs",
        ),
        ("team/conventions.md", "commit style, eval datasets, seeds"),
        ("team/gotchas.md", "FLORES npi has 3 broken lines"),
    ];
    for (i, (p, d)) in mem.into_iter().enumerate() {
        let i = i as i32;
        t.segs(4, 19 + i * 2, &[s("▤ ", TURQ), s(p, WHITE)]);
        t.text(6, 20 + i * 2, d, DIM);
    }
    t.segs(
        4,
        28,
        &[
            s("✎ ", VIOLET_L),
            s("HAL updated ", DIM),
            s("me/projects/tokenizer.md", TURQ),
        ],
    );
    t.segs(
        4,
        30,
        &[
            s("◷ dreams ", TURQ),
            s("nightly: 6 notes → 2, 1 stale removed", DIM),
        ],
    );
    bx(&mut t, 57, 17, 54, 16, "outcome · threads", None);
    t.segs(
        60,
        19,
        &[
            s("target  ", DIM),
            s("\"all npi tests pass, fertility ≤ 1.9\"", FG),
        ],
    );
    let rub = [
        ("tests pass", "✓", OK),
        ("fertility ≤ 1.9 on FLORES", "✓  1.87", OK),
        ("no slowdown > 5%", "✗  6.1%", BAD),
        ("docs updated", "○", DIM),
    ];
    for (i, (r_, v, c)) in rub.into_iter().enumerate() {
        let r_ = format!("{r_:<28}");
        t.segs(60, 20 + i as i32, &[s(&r_, FG), s(v, c)]);
    }
    t.text(60, 24, "grader: separate model · attempt 2 of 5", FAINT);
    t.put(60, 26, "threads", WHITE, None, true);
    let th = [
        ("main", "orchestrating", TURQ),
        ("s1 perf", "profiling regex", TURQ),
        ("s2 docs", "done", OK),
    ];
    for (i, (n, st, c)) in th.into_iter().enumerate() {
        let n = format!("{n:<9}");
        t.segs(60, 27 + i as i32, &[s("● ", c), s(&n, WHITE), s(st, DIM)]);
    }
    t.text(60, 31, "tab switch thread · i interrupt · a archive", FAINT);
    prompt(&mut t, 34, PH, true);
    status(
        &mut t,
        39,
        &[("◆ ", TURQ, false), ("outcome 2/4 met", WARN, false)],
        "advisor 1/3 used ",
    );
    t
}

pub fn skills(_f: u32) -> Term {
    let mut t = base(SON);
    user(
        &mut t,
        2,
        "make a 5-slide deck of this week's tokenizer results for the Friday sync",
    );
    t.segs(
        2,
        4,
        &[
            s("✦ ", TURQ),
            b("skill", WHITE),
            s("  pptx  (pre-built)", FG),
            s("  loaded automatically — matches \"deck\"", DIM),
        ],
    );
    t.segs(
        2,
        5,
        &[
            s("✦ ", TURQ),
            b("skill", WHITE),
            s("  hal-brand  (team)", FG),
            s("  colors, Poppins/Montserrat, logo rules", DIM),
        ],
    );
    tool(
        &mut t,
        7,
        "▤",
        "commons",
        "search(\"tokenizer results this week\")",
        "3 findings",
        ToolState::Ok,
        2,
    );
    tool(
        &mut t,
        8,
        "▱",
        "write",
        "out/tokenizer_week48.pptx",
        "5 slides",
        ToolState::Ok,
        2,
    );
    bx(
        &mut t,
        1,
        10,
        COLS - 2,
        22,
        "/skills",
        Some("team · personal · pre-built"),
    );
    let data = [
        (
            "hal-brand",
            "team",
            TURQ,
            "brand colors, fonts, logo usage",
            "Anisha",
        ),
        (
            "hf-release",
            "team",
            TURQ,
            "model card + upload checklist",
            "Bibek",
        ),
        (
            "eval-suite",
            "team",
            TURQ,
            "FLORES / Belebele / news evals",
            "Prakriti",
        ),
        (
            "nepali-normalise",
            "team",
            TURQ,
            "NFC, danda, numerals",
            "Kiran",
        ),
        (
            "pptx · xlsx · docx · pdf",
            "pre-built",
            VIOLET_L,
            "office documents",
            "Anthropic",
        ),
        (
            "my-standup",
            "personal",
            LEAF_L,
            "daily standup note from git log",
            "you",
        ),
    ];
    let rows: Vec<Vec<TCell>> = data
        .iter()
        .map(|&(n, sc, scc, what, owner)| {
            vec![
                TCell::bold(n, WHITE),
                TCell::col(sc, scc),
                TCell::col(what, FG),
                TCell::col(owner, DIM),
            ]
        })
        .collect();
    table(
        &mut t,
        4,
        12,
        &[
            ("skill", 26, Align::Left),
            ("scope", 10, Align::Left),
            ("what it does", 36, Align::Left),
            ("owner", 10, Align::Left),
        ],
        &rows,
        true,
        true,
    );
    t.put(4, 21, "new skill", WHITE, None, true);
    t.text(
        4,
        22,
        "/skills new     scaffold SKILL.md + scripts in ~/.hal/skills",
        DIM,
    );
    t.text(
        4,
        23,
        "/skills share   publish to the team (Researcher+)",
        DIM,
    );
    t.text(4, 24, "/skills test    dry-run on a sample prompt", DIM);
    t.text(
        4,
        26,
        "Skills run with your role's tools: an Intern's skill can't use bash without ask.",
        FAINT,
    );
    t.text(
        4,
        27,
        "Team skills live in hal-commons, versioned, with an owner who reviews changes.",
        FAINT,
    );
    prompt(&mut t, 33, PH, true);
    status(
        &mut t,
        39,
        &[("◆ ", TURQ, false), ("2 skills active", FG, false)],
        "ctx ▰▰▱▱▱▱▱▱▱▱ 14% ",
    );
    t
}

pub fn admin_sec(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header(&mut t, "admin console", "sanjay", Role::Admin);
    t.segs(
        2,
        2,
        &[b("hal admin", WHITE), s("  ›  security & data", DIM)],
    );
    bx(&mut t, 1, 4, 55, 14, "data", None);
    kv_w(&mut t, 4, 6, "inference", "ap-south (Mumbai)", 14, None);
    kv_w(&mut t, 4, 7, "storage", "ap-south", 14, Some("workspace"));
    kv_w(&mut t, 4, 8, "retention", "zero data retention", 14, None);
    kv_w(
        &mut t,
        4,
        9,
        "safety data",
        "sealed → our s3 bucket",
        14,
        None,
    );
    kv_w(
        &mut t,
        4,
        10,
        "human review",
        "ours, not Anthropic",
        14,
        None,
    );
    kv_w(&mut t, 4, 12, "commons db", "pg16 · encrypted", 14, None);
    kv_w(
        &mut t,
        4,
        13,
        "local models",
        "never leave the machine",
        14,
        None,
    );
    kv_w(
        &mut t,
        4,
        15,
        "billing",
        "one org invoice",
        14,
        Some("per-member"),
    );
    bx(&mut t, 57, 4, 54, 14, "vaults · credentials", None);
    let vs = [
        ("github-app", "org", "all roles (scoped)"),
        ("hf-write-token", "org", "Engineer+"),
        ("wandb", "per-user", "6 members"),
        ("aws-hal-cluster", "org", "via tunnel only"),
    ];
    for (i, (n, sc, who)) in vs.into_iter().enumerate() {
        let n = format!("{n:<17}");
        let sc = format!("{sc:<9}");
        t.segs(
            60,
            6 + i as i32 * 2,
            &[s("◈ ", TURQ), s(&n, WHITE), s(&sc, DIM), s(who, FG)],
        );
    }
    t.text(60, 15, "referenced by id; never shown to the model", FAINT);
    t.text(60, 16, "or written into transcripts", FAINT);
    bx(&mut t, 1, 19, 55, 14, "sandboxes & agents", None);
    kv_w(
        &mut t,
        4,
        21,
        "tool runs",
        "self-hosted · hal-cluster",
        14,
        None,
    );
    kv_w(
        &mut t,
        4,
        22,
        "network",
        "off by default",
        14,
        Some("per-role list"),
    );
    kv_w(&mut t, 4, 23, "workers", "6 ready · 2 busy", 14, None);
    kv_w(&mut t, 4, 24, "agent host", "Anthropic-managed", 14, None);
    kv_w(
        &mut t,
        4,
        26,
        "tool policy",
        "auto · ask · server-checked",
        14,
        None,
    );
    kv_w(
        &mut t,
        4,
        27,
        "middleware",
        "pii-scrub, cost-tagger",
        14,
        None,
    );
    bx(&mut t, 57, 19, 54, 14, "telemetry", None);
    kv_w(
        &mut t,
        60,
        21,
        "otel export",
        "grafana.hal.internal",
        13,
        None,
    );
    kv_w(&mut t, 60, 22, "spans", "API + SDK + tools", 13, None);
    kv_w(
        &mut t,
        60,
        23,
        "audit log",
        "append-only · 400 days",
        13,
        None,
    );
    kv_w(
        &mut t,
        60,
        25,
        "alerts",
        "budget, key leak, odd hours",
        13,
        None,
    );
    t.text(60, 27, "alert: Kiran's key used from new IP", WARN);
    t.text(60, 28, "→ auto-suspended, admin notified", DIM);
    status(
        &mut t,
        39,
        &[
            ("◆ ", VIOLET_L, false),
            ("admin", FG, false),
            ("  ·  security", DIM, false),
        ],
        "ZDR on · ap-south ",
    );
    t
}
