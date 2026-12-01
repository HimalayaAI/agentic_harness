//! Screens 17–23: Commons (shared knowledge), the Claude Code bridge, MCP
//! and tool calls. reference screens2.commons_hit … screens2.tools.

use super::ScreenFn;
use crate::kit::*;
use crate::pyrand::PyRandom;
use crate::sprites::{self, Pose};
use crate::term::*;

const R: i32 = 40;
const SON: &str = "claude-sonnet-5-5";
const PROMPT: &str = "Ask HAL to build, fix or explain something…";

pub fn registry() -> Vec<(&'static str, ScreenFn)> {
    vec![
        ("17_commons_hit", commons_hit as ScreenFn),
        ("18_commons_save", commons_save as ScreenFn),
        ("19_commons_browse", commons_browse as ScreenFn),
        ("20_claude_bridge", claude_bridge as ScreenFn),
        ("21_claude_bridge_states", claude_states as ScreenFn),
        ("22_mcp_manager", mcp_manager as ScreenFn),
        ("23_tools_parallel", tools as ScreenFn),
    ]
}

/// A plain segment.
fn s(text: &str, fg: Rgb) -> Seg<'_> {
    (text, fg, false, None)
}

/// A bold segment.
fn b(text: &str, fg: Rgb) -> Seg<'_> {
    (text, fg, true, None)
}

fn header_son(t: &mut Term) {
    header(t, SON, "anisha", Role::Researcher);
}

fn pose(k: &str) -> Pose {
    Pose::from_key(k).unwrap()
}

fn sel_bg() -> Rgb {
    mix(NAVY, TURQ, 0.14)
}

pub fn commons_hit(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header_son(&mut t);
    user(
        &mut t,
        2,
        "how does the Belebele npi split compare to FLORES-200 in script coverage?",
    );
    stage(
        &mut t,
        4,
        13,
        pose("commons"),
        "◆ commons",
        &[b("Checking the village notebook", TURQ)],
        &[
            StageLine::Segs(vec![
                s("searching ", DIM),
                s("HAL Commons", WHITE),
                s(" · 1,284 findings · pgvector", DIM),
            ]),
            StageLine::Segs(vec![
                s("match ", DIM),
                b("0.94", OK),
                s("  \"Belebele vs FLORES-200 script coverage (npi)\"", FG),
            ]),
            StageLine::Segs(vec![
                s("by    ", DIM),
                s("Prakriti", WHITE),
                s("  ·  2 days ago  ·  verified by 2 teammates", DIM),
            ]),
            StageLine::Segs(vec![
                s("fresh ", DIM),
                s("✓ ", OK),
                s("same dataset hashes · repo unchanged since", DIM),
            ]),
        ],
        f,
        "0.4 s · 0 tokens",
        BORDER,
        TURQ,
    );
    t.boxed(
        1,
        18,
        COLS - 2,
        14,
        TURQ,
        Some("◆ found in Commons"),
        TURQ,
        Some("saves ~41k tokens · ~$0.09"),
        DIM,
        None,
    );
    let lines = [
        "Belebele npi uses 900 passages; 99.2% Devanagari, 0.8% Latin (numerals, names).",
        "FLORES-200 npi_Deva devtest: 1,012 sentences; 98.6% Devanagari, more Latin loanwords.",
        "The danda appears in 97% of Belebele lines vs 88% in FLORES — affects pre-tokenisation.",
    ];
    for (i, l) in lines.iter().enumerate() {
        t.segs(4, 20 + i as i32, &[s("• ", TURQ), s(l, FG)]);
    }
    t.segs(
        4,
        24,
        &[
            s("sources  ", DIM),
            s("results/coverage.json", TURQ),
            s("  ·  ", FAINT),
            s("notebooks/script_stats.ipynb", TURQ),
            s("  ·  ", FAINT),
            s("commit 9e1c2a4", DIM),
        ],
    );
    opts(
        &mut t,
        4,
        26,
        &[
            "Use this finding  (0 tokens)",
            "Use it and dig deeper on the danda",
            "Ignore and recompute from scratch",
        ],
        0,
        70,
    );
    prompt(&mut t, 33, PROMPT, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("commons hit", OK, false),
            ("  ·  0 tokens used", DIM, false),
        ],
        "team saved 1.9M tokens this month ",
    );
    t
}

pub fn commons_save(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header_son(&mut t);
    t.segs(
        2,
        2,
        &[
            s("✓ ", OK),
            s("▲ ", TURQ),
            b("summit", WHITE),
            s("  benchmark both tokenizers · 3m 12s · 48.3k tokens", DIM),
        ],
    );
    t.boxed(
        1,
        4,
        COLS - 2,
        29,
        TURQ,
        Some("◆ share to Commons?"),
        TURQ,
        Some("so nobody pays for this twice"),
        DIM,
        None,
    );
    sprites::draw(&mut t, 4, 6, pose("commons"), f);
    kv(
        &mut t,
        40,
        6,
        "title",
        "Devanagari pre-tokenizer vs BPE on FLORES-200 (npi)",
        12,
        WHITE,
        None,
    );
    kv(
        &mut t,
        40,
        7,
        "summary",
        "fertility 2.41 → 1.87 · 4% slower · regex compile fix",
        12,
        FG,
        None,
    );
    t.text(40, 9, "tags", DIM);
    let mut x = 52;
    for tg in ["tokenizer", "npi", "flores-200", "benchmark"] {
        x = badge(&mut t, x, 9, tg, NAVY, mix(TURQ, WHITE, 0.2)) + 1;
    }
    t.text(40, 11, "visibility", DIM);
    let vis = [
        ("everyone at HAL", true),
        ("Researchers + Engineers", false),
        ("only me", false),
    ];
    for (i, (v, on)) in vis.iter().enumerate() {
        t.segs(
            52,
            11 + i as i32,
            &[
                s(if *on { "◉ " } else { "○ " }, if *on { TURQ } else { DIM }),
                s(v, FG),
            ],
        );
    }
    kv(
        &mut t,
        40,
        15,
        "stays fresh",
        "until data/ or src/tokenizer changes",
        12,
        TURQ,
        Some("then marked stale"),
    );
    t.text(40, 17, "provenance", DIM);
    for (i, p) in [
        "commit 4b7d9e1 · branch feat/deva-pretok",
        "results/bench.json · src/tokenizer/devanagari.py",
        "session ses_8f2 · claude-sonnet-5-5 · effort high",
        "reviewed: not yet — teammates can verify",
    ]
    .iter()
    .enumerate()
    {
        t.segs(52, 17 + i as i32, &[s("◆ ", FAINT), s(p, FG)]);
    }
    t.text(40, 22, "stored as", DIM);
    t.text(52, 22, "Postgres + pgvector  ·  hal-commons.internal", TEAL);
    t.text(
        52,
        23,
        "embeddings computed locally (bge-m3) · no tokens billed",
        FAINT,
    );
    opts(
        &mut t,
        40,
        25,
        &["Share", "Share and ask Bibek to verify", "Not now"],
        0,
        60,
    );
    t.text(
        40,
        29,
        "Auto-share policy: off  ·  /commons auto on to share every summit",
        FAINT,
    );
    prompt(&mut t, 34, PROMPT, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("ask mode", FG, false),
            ("  ·  idle", DIM, false),
        ],
        "ctx ▰▰▰▰▱▱▱▱▱▱ 38% ",
    );
    t
}

pub fn commons_browse(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header_son(&mut t);
    t.segs(2, 2, &[b("/commons", WHITE), s("  ", DIM)]);
    t.fill(13, 2, 60, 1, PANEL);
    t.put(14, 2, "⌕ tokenizer npi", FG, Some(PANEL), false);
    t.segs(
        76,
        2,
        &[s("1,284 findings  ·  ", DIM), s("1.9M tokens saved", OK)],
    );
    let c = TCell::col;
    let rows = vec![
        vec![
            TCell::bold("Devanagari pre-tokenizer vs BPE (npi)", WHITE),
            c("Anisha", FG),
            c("fresh", OK),
            c("12", TURQ),
            c("41k", DIM),
            c("2h", DIM),
        ],
        vec![
            c("Belebele vs FLORES script coverage", FG),
            c("Prakriti", FG),
            c("fresh", OK),
            c("9", TURQ),
            c("41k", DIM),
            c("2d", DIM),
        ],
        vec![
            c("NFC vs NFKC on HimalayaGPT corpus", FG),
            c("Bibek", FG),
            c("stale", WARN),
            c("7", TURQ),
            c("88k", DIM),
            c("9d", DIM),
        ],
        vec![
            c("Matra handling in sentencepiece", FG),
            c("Kiran", FG),
            c("conflict", BAD),
            c("3", TURQ),
            c("22k", DIM),
            c("12d", DIM),
        ],
        vec![
            c("Why gemma4 tokenizer splits ksha", FG),
            c("Rojina", FG),
            c("fresh", OK),
            c("5", TURQ),
            c("9k", DIM),
            c("3w", DIM),
        ],
        vec![
            c("Unicode TR29 notes for Devanagari", FG),
            c("Anisha", FG),
            c("fresh", OK),
            c("21", TURQ),
            c("14k", DIM),
            c("1mo", DIM),
        ],
    ];
    table(
        &mut t,
        3,
        4,
        &[
            ("finding", 38, Align::Left),
            ("by", 9, Align::Left),
            ("state", 8, Align::Left),
            ("reuses", 6, Align::Right),
            ("worth", 6, Align::Right),
            ("age", 4, Align::Right),
        ],
        &rows,
        true,
        true,
    );
    t.fill(2, 6, 84, 1, sel_bg());
    t.put(2, 6, "❯", TURQ, None, true);
    t.frame(
        1,
        13,
        72,
        20,
        BORDER,
        Some("NFC vs NFKC on HimalayaGPT corpus"),
        Some("stale"),
    );
    toast(
        &mut t,
        3,
        15,
        68,
        Tone::Warn,
        "May be out of date",
        "src/data/normalize.py changed in 3 commits since this was saved",
    );
    t.text(
        4,
        18,
        "Normalising with NFKC folds compatibility forms and changed 0.4% of",
        FG,
    );
    t.text(
        4,
        19,
        "tokens; NFC is safer for Devanagari and matches the training data.",
        FG,
    );
    t.put(4, 21, "Re-verify only what changed", WHITE, None, true);
    t.text(
        4,
        22,
        "HAL will diff the 3 commits and re-run 1 of 4 checks (~6k tokens",
        DIM,
    );
    t.text(4, 23, "instead of 88k).", DIM);
    opts(
        &mut t,
        4,
        25,
        &[
            "Re-verify changed parts",
            "Use as is (mark \"used while stale\")",
            "Archive this finding",
        ],
        0,
        66,
    );
    t.text(
        4,
        29,
        "conflict view: Kiran and Bibek disagree on matra handling — both shown",
        FAINT,
    );
    t.text(
        4,
        30,
        "with sources; a Researcher+ can mark one as accepted.",
        FAINT,
    );
    t.frame(75, 13, 36, 20, BORDER, Some("team feed"), None);
    let feed = [
        ("Anisha", "shared", "Devanagari pretok"),
        ("Bibek", "verified", "script coverage"),
        ("Prakriti", "reused", "TR29 notes"),
        ("Kiran", "flagged", "matra handling"),
        ("Rojina", "asked", "ksha split"),
        ("HAL", "marked stale", "NFC vs NFKC"),
    ];
    for (i, (n, v, w)) in feed.iter().enumerate() {
        let y = 15 + i as i32 * 2;
        let name = format!("{n} ");
        t.segs(77, y, &[s("◆ ", FAINT), s(&name, WHITE), s(v, TURQ)]);
        t.text(79, y + 1, w, DIM);
    }
    prompt(&mut t, 34, "search Commons or ask a question…", true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("commons", FG, false),
            ("  ·  hal-commons.internal", DIM, false),
        ],
        "synced 10s ago ",
    );
    t
}

pub fn claude_bridge(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header(
        &mut t,
        &format!("{SON} + claude code"),
        "anisha",
        Role::Researcher,
    );
    user(
        &mut t,
        2,
        "/claude refactor the eval harness into a package and add type hints",
    );
    stage(
        &mut t,
        4,
        13,
        pose("rope"),
        "◆ claude bridge",
        &[
            b("Roping in Claude Code  ", TURQ),
            s("claude v2.4 · pid 48211", DIM),
        ],
        &[
            StageLine::Segs(vec![
                s("HAL wrote the brief: ", DIM),
                s("scope, files, tests to keep green", FG),
            ]),
            StageLine::Segs(vec![
                s("started  ", DIM),
                s("claude -p \"<brief>\" --output-format stream-json", TEAL),
            ]),
            StageLine::Segs(vec![
                s("mirror   ", DIM),
                s("every message, tool call and diff appears below", FG),
            ]),
            StageLine::Segs(vec![
                s("budget   ", DIM),
                s("your managed key · session cap $15", FG),
            ]),
        ],
        f,
        "ctrl+\\ detach · esc stop",
        BORDER,
        TURQ,
    );
    t.boxed(
        1,
        18,
        COLS - 2,
        15,
        hx("#3B5683"),
        Some("claude code ▸ live"),
        FG,
        Some("12 events"),
        DIM,
        None,
    );
    let ev = [
        (
            "●",
            FG,
            "Reading eval/harness.py, eval/metrics.py, eval/run.py",
        ),
        (
            "●",
            FG,
            "Plan: move to hal_eval/ with __init__, keep CLI entry point",
        ),
        (
            "✓",
            OK,
            "Bash  mkdir -p hal_eval && git mv eval/*.py hal_eval/",
        ),
        ("✓", OK, "Edit  hal_eval/metrics.py  +41 −18  (type hints)"),
        ("◐", TURQ, "Edit  hal_eval/harness.py  …"),
    ];
    for (i, (m, c, txt)) in ev.iter().enumerate() {
        let mark = format!("{m} ");
        t.segs(
            4,
            20 + i as i32,
            &[s(&mark, *c), s(txt, if *m != "◐" { FG } else { WHITE })],
        );
    }
    t.fill(3, 26, COLS - 6, 5, mix(NAVY, TURQ, 0.10));
    t.segs(4, 26, &[b("◆ relayed from Claude Code", TURQ)]);
    t.put(
        4,
        27,
        "Claude Code wants to run:  pytest hal_eval -q",
        WHITE,
        None,
        true,
    );
    t.segs(
        4,
        29,
        &[
            ("1", NAVY, true, Some(TURQ)),
            s(" yes   ", FG),
            ("2", NAVY, true, Some(TURQ)),
            s(" yes, don't ask again for pytest   ", FG),
            ("3", NAVY, true, Some(TURQ)),
            s(" no, tell Claude…", FG),
        ],
    );
    t.text(
        4,
        30,
        "your answer is sent back to the Claude Code process",
        FAINT,
    );
    prompt(&mut t, 33, "message Claude Code through HAL…", true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("bridge", FG, false),
            ("  ·  claude code running", OK, false),
        ],
        "00:48 · $0.31 ",
    );
    t
}

pub fn claude_states(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header_son(&mut t);
    t.frame(1, 2, 55, 14, BORDER, Some("claude not found"), None);
    t.text(4, 4, "HAL can't find the claude CLI on PATH.", FG);
    opts(
        &mut t,
        4,
        6,
        &[
            "Install  (npm i -g @anthropic-ai/claude-code)",
            "Point HAL to a custom path",
            "Do it with HAL's own agent instead",
        ],
        0,
        50,
    );
    t.text(4, 10, "Interns: bridge disabled by policy", FAINT);
    t.frame(57, 2, 54, 14, BORDER, Some("claude needs sign-in"), None);
    t.text(60, 4, "Use your HAL-issued key for Claude Code?", FG);
    opts(
        &mut t,
        60,
        6,
        &[
            "Yes — pass managed key via env (recommended)",
            "Use my own Claude login",
            "Cancel",
        ],
        0,
        48,
    );
    t.text(60, 10, "Spend counts toward your HAL budget.", FAINT);
    t.boxed(
        1,
        17,
        COLS - 2,
        16,
        TURQ,
        Some("◆ Claude Code finished"),
        TURQ,
        Some("4m 41s · $0.92"),
        DIM,
        None,
    );
    sprites::draw(&mut t, 4, 18, pose("summit"), f);
    t.put(
        40,
        19,
        "Back with HAL. Here's what Claude Code did:",
        WHITE,
        None,
        true,
    );
    for (i, l) in [
        "moved eval/ → hal_eval/ (package, __init__, py.typed)",
        "added type hints to 14 functions; mypy --strict passes",
        "kept `python -m hal_eval` working; 41 tests pass",
    ]
    .iter()
    .enumerate()
    {
        t.segs(40, 21 + i as i32, &[s("✓ ", OK), s(l, FG)]);
    }
    t.segs(
        40,
        25,
        &[
            s("files  ", DIM),
            s("+212 −167 across 9 files", FG),
            s("   log ", DIM),
            s("cc_48211.jsonl", TURQ),
        ],
    );
    opts(
        &mut t,
        40,
        27,
        &[
            "Review the diff in HAL",
            "Share summary to Commons",
            "Ask Claude Code a follow-up",
        ],
        0,
        66,
    );
    prompt(&mut t, 34, PROMPT, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("bridge", FG, false),
            ("  ·  finished", OK, false),
        ],
        "detached sessions: 0 ",
    );
    t
}

pub fn mcp_manager(_f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header_son(&mut t);
    t.segs(
        2,
        2,
        &[b("/mcp", WHITE), s("  servers for this session", DIM)],
    );
    let c = TCell::col;
    let w = |n: &str| TCell::bold(n, WHITE);
    let rows = vec![
        vec![
            w("github"),
            c("remote", DIM),
            c("connected", OK),
            c("38", FG),
            c("org catalog", DIM),
            c("read · write PRs", FG),
        ],
        vec![
            w("huggingface-hub"),
            c("remote", DIM),
            c("connected", OK),
            c("12", FG),
            c("org catalog", DIM),
            c("read", FG),
        ],
        vec![
            w("hal-cluster"),
            c("tunnel", DIM),
            c("connected", OK),
            c("9", FG),
            c("private · no inbound ports", DIM),
            c("jobs · gpus", FG),
        ],
        vec![
            w("hal-commons"),
            c("tunnel", DIM),
            c("connected", OK),
            c("6", FG),
            c("private", DIM),
            c("findings", FG),
        ],
        vec![
            w("notion"),
            c("remote", DIM),
            c("needs sign-in", WARN),
            c("—", DIM),
            c("org catalog", DIM),
            c("", FG),
        ],
        vec![
            w("label-studio"),
            c("stdio", DIM),
            c("failed", BAD),
            c("—", DIM),
            c("local · ~/.hal/mcp.json", DIM),
            c("", FG),
        ],
        vec![
            c("slack", FAINT),
            c("remote", FAINT),
            c("blocked", FAINT),
            c("—", FAINT),
            c("not allowed for Researcher", FAINT),
            c("", FG),
        ],
    ];
    table(
        &mut t,
        3,
        4,
        &[
            ("server", 16, Align::Left),
            ("type", 7, Align::Left),
            ("status", 13, Align::Left),
            ("tools", 5, Align::Right),
            ("source", 27, Align::Left),
            ("scope", 18, Align::Left),
        ],
        &rows,
        true,
        true,
    );
    t.fill(2, 10, COLS - 4, 1, sel_bg());
    t.put(2, 10, "❯", TURQ, None, true);
    t.boxed(
        1,
        14,
        55,
        19,
        WARN,
        Some("notion · sign in"),
        WARN,
        None,
        DIM,
        None,
    );
    t.text(4, 16, "Open this link to connect Notion:", FG);
    t.text(4, 17, "https://mcp.notion.com/authorize?c=hal…", TURQ);
    t.text(4, 18, "or scan the code on your phone", DIM);
    let mut rnd = PyRandom::new(3);
    for yy in 20..29 {
        for xx in 4..22 {
            if rnd.random() < 0.5 {
                t.text(xx, yy, "█", FG);
            }
        }
    }
    t.text(24, 22, "waiting for browser…", DIM);
    t.text(24, 23, "times out in 4:51", FAINT);
    t.boxed(
        57,
        14,
        54,
        19,
        BAD,
        Some("label-studio · failed"),
        BAD,
        None,
        DIM,
        None,
    );
    t.text(60, 16, "stdio server exited (code 127)", FG);
    t.fill(60, 18, 48, 2, PANEL);
    t.put(61, 18, "$ npx label-studio-mcp", DIM, Some(PANEL), false);
    t.put(
        61,
        19,
        "sh: npx: command not found",
        BAD,
        Some(PANEL),
        false,
    );
    opts(
        &mut t,
        60,
        21,
        &["Retry", "Edit ~/.hal/mcp.json", "Disable for this session"],
        0,
        46,
    );
    t.put(60, 25, "add server", WHITE, None, true);
    t.text(60, 26, "/mcp add <url>          remote (Engineer+)", DIM);
    t.text(60, 27, "/mcp add --stdio <cmd>  local process", DIM);
    t.text(60, 28, "/mcp catalog            org-approved list", DIM);
    t.text(
        60,
        30,
        "admins publish the catalog in hal admin › mcp",
        FAINT,
    );
    prompt(&mut t, 34, PROMPT, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("mcp", FG, false),
            ("  ·  4 connected · 1 auth · 1 failed", DIM, false),
        ],
        "65 tools · tool search on ",
    );
    t
}

pub fn tools(f: u32) -> Term {
    let mut t = Term::new(COLS, R);
    header_son(&mut t);
    user(
        &mut t,
        2,
        "find open PRs touching the tokenizer, check CI, and give me a JSON status report",
    );
    t.segs(
        2,
        4,
        &[
            s("⌕ ", TURQ),
            b("tool search", WHITE),
            s("  65 tools → loaded 4: ", DIM),
            s(
                "github.list_prs  github.get_checks  hf.model_info  commons.search",
                TEAL,
            ),
        ],
    );
    t.segs(
        2,
        6,
        &[
            s("⇉ ", TURQ),
            b("parallel", WHITE),
            s("  3 calls at once", DIM),
        ],
    );
    tool(
        &mut t,
        7,
        "◇",
        "github",
        "list_prs(repo=\"HimalayaAI/tokenizer\", state=\"open\")",
        "4 PRs · 0.6s",
        ToolState::Ok,
        4,
    );
    tool(
        &mut t,
        8,
        "◇",
        "commons",
        "search(\"tokenizer CI flaky\")",
        "1 finding · 0.2s",
        ToolState::Ok,
        4,
    );
    tool(
        &mut t,
        9,
        "◇",
        "hf",
        "model_info(\"himalaya-ai/himalaya-gemma4\")",
        "0.4s",
        ToolState::Ok,
        4,
    );
    t.segs(
        2,
        11,
        &[
            s("▣ ", TURQ),
            b("code", WHITE),
            s(
                "  calling tools from a script in the sandbox — 1 round trip instead of 4",
                DIM,
            ),
        ],
    );
    t.fill(4, 12, 74, 5, PANEL);
    let code = [
        "for pr in prs:",
        "    checks = github.get_checks(pr.number)",
        "    status[pr.number] = summarize(checks)",
        "print(json.dumps(status))",
    ];
    for (i, c) in code.iter().enumerate() {
        t.put(5, 12 + i as i32, c, FG, Some(PANEL), false);
    }
    t.text(80, 12, "sandbox", DIM);
    t.text(80, 13, "python 3.12 · no net", FAINT);
    t.text(80, 14, "4 tool calls", DIM);
    t.text(80, 15, "1.9 s", DIM);
    t.frame(
        1,
        18,
        70,
        15,
        BORDER,
        Some("structured output"),
        Some("schema ✓ valid"),
    );
    let js = [
        "{",
        "  \"open_prs\": 4,",
        "  \"failing\": [{\"pr\": 212, \"check\": \"unit-npi\", \"flaky\": true}],",
        "  \"ready_to_merge\": [207, 215],",
        "  \"blocked\": [{\"pr\": 219, \"reason\": \"needs review\"}],",
        "  \"commons_hint\": \"unit-npi flaky on matras — see finding #881\"",
        "}",
    ];
    for (i, j) in js.iter().enumerate() {
        t.text(4, 20 + i as i32, j, if j.contains('"') { TEAL } else { FG });
    }
    t.text(
        4,
        28,
        "schema: ~/.hal/schemas/pr_status.json  ·  strict",
        DIM,
    );
    t.text(4, 29, "export  o write file   c copy   p pipe to jq", FAINT);
    t.frame(72, 18, 39, 15, BORDER, Some("custom tool streaming"), None);
    t.text(74, 20, "hal_cluster.submit_job(", FG);
    t.text(74, 21, "  gpus=2, image=\"hal/train:1.4\",", FG);
    t.text(74, 22, "  cmd=\"python train.py --cfg ", FG);
    let cur = if f % 2 == 1 { "█" } else { "" };
    t.text(74, 23, &format!("       configs/deva_{cur}"), FG);
    t.text(74, 25, "arguments stream as Claude writes", FAINT);
    t.text(74, 26, "them — you can stop early.", FAINT);
    t.segs(74, 28, &[s("forced ", DIM), s("→ always call", FG)]);
    t.text(74, 29, "report_status at the end", FG);
    prompt(&mut t, 34, PROMPT, true);
    status(
        &mut t,
        39,
        &[
            ("◆ ", TURQ, false),
            ("ask mode", FG, false),
            ("  ·  4 tools loaded of 65", DIM, false),
        ],
        "ctx ▰▰▱▱▱▱▱▱▱▱ 16% ",
    );
    t
}
