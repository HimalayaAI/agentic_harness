//! The mock backend: scripted event sequences that end in exactly the state
//! of each mockup, with the sample data of the reference renderer. `hal demo
//! NN` plays them through the same event bus and screens as a real session.

use crate::model::*;
use crate::screens::core::{self, HomeView, Trek};
use crate::sprites::Pose;
use crate::term::Term;

pub const MODEL: &str = "gemma-3-4b-it";
pub const CWD: &str = "~/code/nepali-tokenizer";

/// A scripted step: wait `ms`, then apply the event.
pub type Step = (u64, UiEvent);

fn s(v: &str) -> String {
    v.to_string()
}

pub fn home_view() -> HomeView {
    HomeView {
        member: s("you@example.org"),
        member_note: s("  · org sign-in"),
        model: s(MODEL),
        model_note: s("  · HAL cluster · 128k ctx"),
        cwd: s(CWD),
        mode: s("ask before edits"),
        yeti: true,
        recent: vec![
            Trek {
                when: s("2h ago"),
                title: s("benchmark tokenizer on FLORES-200"),
                status: s("✓ summit"),
                done: true,
            },
            Trek {
                when: s("yesterday"),
                title: s("fix NFC normalisation in the data loader"),
                status: s("✓ summit"),
                done: true,
            },
            Trek {
                when: s("Nov 28"),
                title: s("add Belebele eval harness"),
                status: s("◐ paused at 3/5 flags"),
                done: false,
            },
        ],
        skills: vec![s("hf-release"), s("eval-suite"), s("nepali-normalise")],
        connected: vec![
            s("github.com/acme-research"),
            s("huggingface.co/acme-research"),
            s("HAL cluster"),
        ],
        ctx: 0.0,
        badge: s("HAL org"),
        input: String::new(),
        mode_label: s("ask mode"),
        input_cursor: None,
        picker: None,
        trek_hint: false,
    }
}

fn tool(id: &str, name: &str, args: &str, result: &str, tone: ResultTone, ms: u64) -> Vec<Step> {
    vec![
        (
            ms,
            UiEvent::ToolCall {
                id: s(id),
                name: s(name),
                args: s(args),
            },
        ),
        (
            ms,
            UiEvent::ToolResult {
                id: s(id),
                ok: true,
                result: s(result),
                cached: false,
                tone,
            },
        ),
    ]
}

fn plan(active: usize) -> Vec<PlanItem> {
    let items = [
        "Map the current pre-tokenizer",
        "Read UAX #29 grapheme-cluster rules",
        "Write DevanagariPreTokenizer",
        "Add tests for conjuncts, matras and the danda",
        "Benchmark vs BPE baseline on FLORES-200 (npi)",
    ];
    items
        .iter()
        .enumerate()
        .map(|(i, t)| PlanItem {
            text: s(t),
            state: if i < active {
                PlanState::Done
            } else if i == active {
                PlanState::Active
            } else {
                PlanState::Todo
            },
        })
        .collect()
}

/// Carving progress at animation frame `f`, as the reference animates it.
pub fn carve_stage(f: u32) -> StageView {
    let p = 0.62 + 0.04 * (f % 3) as f64;
    StageView {
        pose: Pose::Carve,
        title: s("◆ carving"),
        verb: s("Carving"),
        target: s("src/tokenizer/devanagari.py"),
        detail: s("chiselling a new mani stone, line by line"),
        progress: Some((p, format!("{} / ~140 lines", (140.0 * p) as i32))),
        footer: Some(format!("00:1{} · 3.1k tokens", 2 + f % 3)),
        preview: vec![
            (s("+ "), s("class DevanagariPreTokenizer:")),
            (s("+     "), s("def split(self, text: str) -> list[str]:")),
            (s("+         "), s("return GRAPHEME_RE.findall(text)")),
        ],
    }
}

fn start() -> Step {
    (
        0,
        UiEvent::SessionStart {
            model: s(MODEL),
            cwd: s(CWD),
        },
    )
}

/// Screen 03: thinking, tool calls, the plan, and the carving stage.
pub fn working(f: u32) -> Vec<Step> {
    let mut v = vec![
        start(),
        (
            300,
            UiEvent::UserMessage(s(
                "add a Devanagari-aware pre-tokenizer and benchmark it against the current BPE baseline",
            )),
        ),
        (200, UiEvent::ThinkingStart),
        (
            1200,
            UiEvent::ThinkingEnd {
                secs: 4.2,
                summary: vec![
                    s(
                        "The current pre-tokenizer splits on whitespace and ASCII punctuation, so conjuncts",
                    ),
                    s(
                        "and vowel signs get separated from their base consonant. Start by mapping it.",
                    ),
                ],
            },
        ),
    ];
    v.extend(tool(
        "t1",
        "grep",
        "-n \"pre_tokenize\" src/",
        "3 matches · 0.1s",
        ResultTone::Dim,
        250,
    ));
    v.extend(tool(
        "t2",
        "read",
        "src/tokenizer/pretok.py",
        "212 lines",
        ResultTone::Dim,
        250,
    ));
    v.extend(tool(
        "t3",
        "read",
        "tests/test_pretok.py",
        "88 lines",
        ResultTone::Dim,
        250,
    ));
    v.extend(tool(
        "t4",
        "fetch",
        "unicode.org/reports/tr29",
        "14.2 KB · 0.8s",
        ResultTone::Dim,
        400,
    ));
    v.push((
        300,
        UiEvent::PlanUpdate {
            items: plan(2),
            hint: Some(s("← carving now")),
        },
    ));
    v.push((200, UiEvent::StageProgress(carve_stage(f))));
    v.push((
        0,
        UiEvent::Status {
            activity: s("carving"),
            ctx: 0.18,
            timer: Some(s("01:04")),
            tokens: None,
        },
    ));
    v
}

fn diff() -> Vec<DiffLine> {
    let l = |k: DiffKind, n: u32, t: &str| DiffLine {
        kind: k,
        n,
        text: s(t),
    };
    vec![
        l(
            DiffKind::Ctx,
            40,
            "    def pre_tokenize(self, text: str) -> list[str]:",
        ),
        l(
            DiffKind::Del,
            41,
            "        text = unicodedata.normalize(\"NFC\", text)",
        ),
        l(
            DiffKind::Del,
            42,
            "        return WHITESPACE_RE.split(text)",
        ),
        l(
            DiffKind::Add,
            41,
            "        text = unicodedata.normalize(\"NFC\", text)",
        ),
        l(DiffKind::Add, 42, "        if self.devanagari:"),
        l(
            DiffKind::Add,
            43,
            "            return DevanagariPreTokenizer().split(text)",
        ),
        l(
            DiffKind::Add,
            44,
            "        return WHITESPACE_RE.split(text)",
        ),
        l(DiffKind::Ctx, 45, ""),
        l(
            DiffKind::Ctx,
            46,
            "    def __call__(self, text: str) -> list[str]:",
        ),
        l(DiffKind::Ctx, 47, "        return self.pre_tokenize(text)"),
    ]
}

pub fn bench_permission() -> PermissionView {
    PermissionView {
        route: None,
        id: s("p1"),
        title: s("HAL wants to run a shell command"),
        command: Some(s(
            "$ python scripts/bench.py --data flores200 --lang npi --tok bpe,deva",
        )),
        detail: s("Runs locally. Reads data/flores200/, writes results/bench.json."),
        options: vec![
            s("Yes, run it"),
            s("Yes, and don't ask again for python scripts/bench.py"),
            s("No — tell HAL what to do instead"),
        ],
        selected: 0,
        footer: s("sandbox: workspace-write · network: off"),
    }
}

/// Screen 04: the edit diff, then a shell command waiting for permission.
pub fn edit_permission() -> Vec<Step> {
    let mut v = vec![start()];
    v.extend(tool(
        "w1",
        "write",
        "src/tokenizer/devanagari.py",
        "+138 lines",
        ResultTone::Ok,
        300,
    ));
    v.extend(tool(
        "e1",
        "edit",
        "src/tokenizer/pretok.py",
        "+4  −2",
        ResultTone::Dim,
        300,
    ));
    v.push((200, UiEvent::DiffShown(diff())));
    v.push((600, UiEvent::PermissionRequest(bench_permission())));
    v.push((
        0,
        UiEvent::Status {
            activity: s("waiting for permission"),
            ctx: 0.27,
            timer: Some(s("02:31")),
            tokens: None,
        },
    ));
    v
}

pub fn sherpas(f: u32) -> Vec<Sherpa> {
    let sh = |label: &str, ds: &str, p: f64, act: &str, pose: Pose| Sherpa {
        label: s(label),
        dataset: s(ds),
        progress: p + f as f64 * 0.03,
        activity: s(act),
        pose,
        spend: String::new(),
        model: String::new(),
        focused: false,
    };
    vec![
        sh(
            "s1",
            "FLORES-200 · npi",
            0.72,
            "reading flores.json",
            Pose::Read,
        ),
        sh(
            "s2",
            "Belebele · npi",
            0.46,
            "running bench.py (2/4)",
            Pose::Chiya,
        ),
        sh(
            "s3",
            "HAL news corpus",
            0.90,
            "writing summary",
            Pose::Carve,
        ),
    ]
}

/// Screen 05: three sherpas climbing in parallel.
pub fn summit(f: u32) -> Vec<Step> {
    vec![
        start(),
        (
            300,
            UiEvent::UserMessage(s(
                "/summit benchmark both tokenizers on FLORES-200, Belebele and the HAL news corpus",
            )),
        ),
        (
            400,
            UiEvent::SummitStart {
                note: s("sending 3 sherpas up in parallel — each gets its own context"),
                sherpas: sherpas(f),
            },
        ),
        (
            0,
            UiEvent::Status {
                activity: s("climbing"),
                ctx: 0.31,
                timer: Some(s("01:47")),
                tokens: Some(s("22.4k tokens")),
            },
        ),
    ]
}

pub fn summit_card() -> SummitCard {
    SummitCard {
        elapsed: s("3m 12s"),
        tokens: s("48.3k tokens"),
        headline: s("Devanagari pre-tokenizer added and benchmarked."),
        files_changed: 3,
        added: 214,
        removed: 12,
        tests: Some(s("41 tests passed")),
        table: Some(ResultTable {
            cols: vec![
                (s("tokenizer"), 22, false),
                (s("fertility ↓"), 12, true),
                (s("chars/tok ↑"), 13, true),
                (s("speed"), 9, true),
            ],
            rows: vec![
                vec![s("bpe (baseline)"), s("2.41"), s("3.12"), s("1.00×")],
                vec![s("+ devanagari pretok"), s("1.87"), s("4.03"), s("0.96×")],
            ],
            best: Some(1),
        }),
        notes: vec![
            s("FLORES-200 devtest · npi_Deva · 1,012 sentences"),
            s("sample numbers for the mockup"),
        ],
    }
}

/// Screen 06: summit reached, the results card and HAL's summary.
pub fn done() -> Vec<Step> {
    let sd = |l: &str, n: &str| SherpaDone {
        label: s(l),
        name: s(n),
        ok: true,
    };
    vec![
        start(),
        (
            300,
            UiEvent::SummitDone {
                note: s("3 sherpas · 3m 12s"),
                sherpas: vec![
                    sd("s1", "FLORES-200"),
                    sd("s2", "Belebele"),
                    sd("s3", "HAL news corpus"),
                ],
                card: summit_card(),
            },
        ),
        (
            500,
            UiEvent::AssistantText(vec![
                s(
                    "Keeping conjuncts and vowel signs attached to their base consonant cuts fertility",
                ),
                s(
                    "from 2.41 to 1.87 tokens per word. It runs about 4% slower, mostly from the grapheme",
                ),
                s(
                    "regex; compiling it once per instance should win most of that back. Want me to?",
                ),
            ]),
        ),
        (
            200,
            UiEvent::FilesTouched(vec![
                s("src/tokenizer/devanagari.py"),
                s("src/tokenizer/pretok.py"),
                s("results/bench.json"),
            ]),
        ),
        (0, UiEvent::TurnEnd),
        (
            0,
            UiEvent::Status {
                activity: s("idle"),
                ctx: 0.38,
                timer: None,
                tokens: None,
            },
        ),
    ]
}

/// Fold a script into state.
pub fn play(steps: Vec<Step>) -> Session {
    let mut st = Session::default();
    for (_, e) in steps {
        st.apply(e);
    }
    st
}

/// The rows each core mockup was drawn with.
pub fn rows_for(id: &str) -> i32 {
    match id {
        "02_home" | "06_summit_done" => 38,
        _ => 40,
    }
}

/// Render demo screen `id` at animation frame `f`, as `hal demo` shows it.
pub fn render(id: &str, f: u32) -> Option<Term> {
    let rows = rows_for(id);
    Some(match id {
        "02_home" => core::home(&home_view(), rows, f),
        "03_working" => core::session(&play(working(f)), rows, f),
        "04_edit_permission" => core::session(&play(edit_permission()), rows, f),
        "05_summit_subagents" => core::session(&play(summit(f)), rows, f),
        "06_summit_done" => core::session(&play(done()), rows, f),
        "01_boot" => crate::screens::boot::boot_frame(crate::screens::boot::BOOT_SECS, MODEL),
        other => {
            let (_, fun) = crate::screens::by_id(other)?;
            fun(f)
        }
    })
}

/// Every demo id, in order (`hal demo all`).
pub fn all_ids() -> Vec<&'static str> {
    let mut v = vec![
        "01_boot",
        "02_home",
        "03_working",
        "04_edit_permission",
        "05_summit_subagents",
        "06_summit_done",
    ];
    v.extend(crate::screens::registry().into_iter().map(|(k, _)| k));
    v
}

/// Resolve "17", "03" or "17_commons_hit" to an id.
pub fn resolve(id: &str) -> Option<&'static str> {
    let n = id.trim_start_matches('0');
    all_ids().into_iter().find(|k| {
        *k == id
            || k.split('_').next().map(|p| p.trim_start_matches('0')) == Some(n) && !n.is_empty()
    })
}
