//! Screen 33: the yeti sheet, every pose animating (`hal yeti`).
//! reference screens2.yeti_sheet.

use crate::kit::COLS;
use crate::sprites::{self, Pose};
use crate::term::*;

pub const CARD_W: i32 = 37;
pub const CARD_H: i32 = 17;

pub fn yeti_sheet(f: u32) -> Term {
    let ks = Pose::ALL;
    let rows_n = (ks.len() as i32 + 2) / 3;
    let mut t = Term::new(COLS, rows_n * CARD_H + 4);
    t.segs(
        2,
        1,
        &[
            ("◆ The Yeti", WHITE, true, None),
            (
                "  — original pixel design · brand-blue scarf · one animation per function",
                DIM,
                false,
                None,
            ),
        ],
    );
    let spin = ['◐', '◓', '◑', '◒'][(f % 4) as usize];
    for (i, k) in ks.iter().enumerate() {
        let p = k.info();
        let (cx, cy) = (1 + (i as i32 % 3) * CARD_W, 3 + (i as i32 / 3) * CARD_H);
        t.boxed(
            cx,
            cy,
            CARD_W - 1,
            CARD_H - 1,
            BORDER,
            Some(p.fn_),
            TURQ,
            None,
            DIM,
            None,
        );
        sprites::draw(&mut t, cx + 1, cy + 1, *k, f);
        let verb: String = p.verb.chars().take(31).collect();
        let sp = format!("{spin} ");
        let vb = format!("{verb}…");
        t.segs(
            cx + 2,
            cy + 13,
            &[(&sp, TURQ, false, None), (&vb, WHITE, true, None)],
        );
        let blurb: String = p.blurb.chars().take(33).collect();
        t.put(cx + 2, cy + 14, &blurb, DIM, None, false);
    }
    t
}
