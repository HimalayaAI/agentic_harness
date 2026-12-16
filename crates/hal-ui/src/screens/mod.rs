//! Screens, ported from reference/screens.py and screens2.py. Each reference
//! screen is a function `fn(frame) -> Term` that draws exactly the mockup;
//! the live app renders the core ones from real state (see `core`).

use crate::term::Term;

pub mod backends_iam;
pub mod boot;
pub mod collab_tools;
pub mod core;
pub mod limits_more;
pub mod setup;
pub mod sheet;
pub mod teams_guests;

/// A reference screen: animation frame → grid.
pub type ScreenFn = fn(u32) -> Term;

/// Every screen by mockup id ("12_admin_users", …).
pub fn registry() -> Vec<(&'static str, ScreenFn)> {
    let mut v: Vec<(&'static str, ScreenFn)> = vec![("33_yeti_sheet", sheet::yeti_sheet)];
    v.extend(backends_iam::registry());
    v.extend(collab_tools::registry());
    v.extend(limits_more::registry());
    v.extend(teams_guests::registry());
    v.sort_by_key(|e| e.0);
    v
}

/// Look a screen up by id or by its number ("17" → "17_commons_hit").
pub fn by_id(id: &str) -> Option<(&'static str, ScreenFn)> {
    registry().into_iter().find(|(k, _)| {
        *k == id
            || k.split('_').next() == Some(id.trim_start_matches('0').to_string().as_str())
            || k.starts_with(&format!("{id}_"))
    })
}
