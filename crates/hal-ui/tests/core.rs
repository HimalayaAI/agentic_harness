//! The core screens through the whole chain: scripted events → Session →
//! screen, against the reference grids for every animation frame.

mod common;

use hal_ui::demo;

fn check(id: &str) {
    for f in 0..6 {
        let t = demo::render(id, f).unwrap();
        common::assert_screen(&format!("{id}.f{f}"), &t);
    }
}

#[test]
fn home_02() {
    check("02_home");
}

#[test]
fn working_03() {
    check("03_working");
}

#[test]
fn edit_permission_04() {
    check("04_edit_permission");
}

#[test]
fn summit_05() {
    check("05_summit_subagents");
}

#[test]
fn done_06() {
    check("06_summit_done");
}

#[test]
fn every_screen_resolves_and_renders() {
    let ids = demo::all_ids();
    assert_eq!(ids.len(), 38, "{ids:?}");
    for id in &ids {
        assert!(demo::render(id, 0).is_some(), "{id}");
    }
    assert_eq!(demo::resolve("17"), Some("17_commons_hit"));
    assert_eq!(demo::resolve("03"), Some("03_working"));
    assert_eq!(demo::resolve("1"), Some("01_boot"));
}
