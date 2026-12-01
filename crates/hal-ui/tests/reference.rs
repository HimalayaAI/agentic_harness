//! Compare the port against grids exported from the reference renderer
//! (UI/tools/export_grids.py → tests/grids).

use hal_ui::sprites::{self, Pose};
use serde_json::Value;
use std::io::Read;

fn load(name: &str) -> Value {
    let p = format!("{}/tests/grids/{name}", env!("CARGO_MANIFEST_DIR"));
    let mut s = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(&p).unwrap())
        .read_to_string(&mut s)
        .unwrap();
    serde_json::from_str(&s).unwrap()
}

#[test]
fn every_pose_and_frame_matches_the_reference_pixels() {
    let want = load("sprites.json.gz");
    let mut checked = 0;
    for pose in Pose::ALL {
        let key = pose.info().key;
        let frames = want[key]
            .as_array()
            .unwrap_or_else(|| panic!("no frames for {key}"));
        for (f, fr) in frames.iter().enumerate() {
            let c = sprites::pose_canvas(pose, f as u32);
            let rows = fr["px"].as_array().unwrap();
            assert_eq!(rows.len() as i32, c.h, "{key} f{f} height");
            for (y, row) in rows.iter().enumerate() {
                for (x, px) in row.as_array().unwrap().iter().enumerate() {
                    let got = c.get(x as i32, y as i32).map(|p| p.hex());
                    let exp = px.as_str().map(str::to_owned);
                    assert_eq!(got, exp, "{key} frame {f} pixel ({x},{y})");
                }
            }
            let labels = fr["labels"].as_array().unwrap();
            assert_eq!(labels.len(), c.labels.len(), "{key} f{f} labels");
            for (l, e) in c.labels.iter().zip(labels) {
                assert_eq!(l.px_x, e[0].as_i64().unwrap() as i32);
                assert_eq!(l.text, e[2].as_str().unwrap());
            }
            checked += 1;
        }
    }
    let mini = sprites::mini_canvas();
    for (y, row) in want["_mini"][0]["px"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        for (x, px) in row.as_array().unwrap().iter().enumerate() {
            assert_eq!(
                mini.get(x as i32, y as i32).map(|p| p.hex()),
                px.as_str().map(str::to_owned)
            );
        }
    }
    assert_eq!(checked, 19 * 6);
}

/// Cell-by-cell comparison with an exported reference grid; returns the
/// number of differing cells and a few examples.
fn diff_grid(t: &hal_ui::Term, want: &Value) -> (usize, Vec<String>) {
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

#[test]
fn yeti_sheet_matches_every_frame() {
    let all = load("screens.json.gz");
    for f in 0..6 {
        let t = hal_ui::screens::sheet::yeti_sheet(f);
        let (bad, ex) = diff_grid(&t, &all[&format!("33_yeti_sheet.f{f}")]);
        assert_eq!(bad, 0, "frame {f}: {ex:#?}");
    }
}

#[test]
fn boot_frames_match_the_reference() {
    let all = load("screens.json.gz");
    let mut worst = 0;
    for i in 0..41 {
        let t = hal_ui::screens::boot::boot_frame(i as f64 / 25.0, "himalaya-gemma4-4b-it");
        let (bad, ex) = diff_grid(&t, &all[&format!("01_boot.t{i:02}")]);
        if bad > worst {
            worst = bad;
        }
        assert_eq!(bad, 0, "boot t{i:02}: {bad} cells differ: {ex:#?}");
    }
    eprintln!("boot: worst frame differs in {worst} cells");
}
