//! Shared helpers: load grids exported from the reference renderer and diff
//! a `Term` against them cell by cell.
#![allow(dead_code)]

use serde_json::Value;
use std::io::Read;
use std::sync::OnceLock;

pub fn load(name: &str) -> Value {
    let p = format!("{}/tests/grids/{name}", env!("CARGO_MANIFEST_DIR"));
    let mut s = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(&p).unwrap())
        .read_to_string(&mut s)
        .unwrap();
    serde_json::from_str(&s).unwrap()
}

/// All exported screen grids (loaded once per test binary).
pub fn screens() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| load("screens.json.gz"))
}

/// Cell-by-cell comparison with an exported reference grid; returns the
/// number of differing cells and a few examples.
pub fn diff_grid(t: &hal_ui::Term, want: &Value) -> (usize, Vec<String>) {
    let mut bad = 0;
    let mut ex = vec![];
    let rows = want["grid"].as_array().unwrap();
    assert_eq!(rows.len() as i32, t.rows, "rows");
    for (y, runs) in rows.iter().enumerate() {
        let mut x = 0i32;
        for run in runs.as_array().unwrap() {
            let text = run[0].as_str().unwrap();
            let fg = run[1].as_str();
            let bg = run[2].as_str();
            let bold = run[3].as_bool().unwrap();
            for ch in text.chars() {
                let c = t.cell(x, y as i32);
                let ok = c.ch == ch
                    && (ch == ' ' && c.bg.map(|b| b.hex()).as_deref() == bg
                        || ch != ' '
                            && Some(c.fg.hex()).as_deref() == fg
                            && c.bg.map(|b| b.hex()).as_deref() == bg
                            && c.bold == bold);
                if !ok {
                    bad += 1;
                    if ex.len() < 6 {
                        ex.push(format!(
                            "({x},{y}) want {ch:?} {fg:?}/{bg:?}/{bold} got {:?} {}/{:?}/{}",
                            c.ch,
                            c.fg.hex(),
                            c.bg.map(|b| b.hex()),
                            c.bold
                        ));
                    }
                }
                x += 1;
            }
        }
    }
    (bad, ex)
}

/// Assert `t` equals the reference grid `key` (e.g. "12_admin_users.f0"),
/// overlays included.
pub fn assert_screen(key: &str, t: &hal_ui::Term) {
    let want = &screens()[key];
    assert!(!want.is_null(), "no reference grid {key}");
    assert_eq!(t.cols as i64, want["cols"].as_i64().unwrap(), "{key}: cols");
    let (bad, ex) = diff_grid(t, want);
    assert_eq!(bad, 0, "{key}: {bad} cells differ, e.g. {ex:#?}");
    let ov: Vec<(u16, u16, String)> = want["overlays"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (
                o[0].as_u64().unwrap() as u16,
                o[1].as_u64().unwrap() as u16,
                o[2].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let got: Vec<(u16, u16, String)> = t
        .overlays
        .iter()
        .map(|o| (o.col, o.row, o.text.clone()))
        .collect();
    assert_eq!(got, ov, "{key}: overlays");
}
