//! Every reference screen, drawn in each theme: no text may read worse than
//! it does in the reference dark theme (capped at 3:1, the WCAG floor for
//! large or bold text). A verdict over all 38 screens, not a spot check.

use hal_ui::screens::registry;
use hal_ui::theme::{ACCENTS, Shade, Theme, contrast};

#[test]
fn every_screen_stays_legible_in_every_theme() {
    let mut worst: Vec<(f64, String)> = vec![];
    for shade in [Shade::Dark, Shade::Light] {
        for (name, accent) in ACCENTS {
            let th = Theme { shade, accent };
            for (id, f) in registry() {
                let t = f(0);
                for y in 0..t.rows {
                    for x in 0..t.cols {
                        let c = t.cell(x, y);
                        if c.ch == ' ' || c.ink != hal_ui::Ink::Themed {
                            continue;
                        }
                        let bg = c.bg.unwrap_or(t.bg);
                        let before = contrast(c.fg, bg).min(3.0);
                        let (f2, b2) = th.cell(c.fg, bg);
                        let after = contrast(f2, b2);
                        if after + 0.05 < before {
                            worst.push((
                                before - after,
                                format!(
                                    "{} {name} {id} ({x},{y}) {:?}: {:.2} -> {:.2}",
                                    shade.label(),
                                    c.ch,
                                    before,
                                    after
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }
    worst.sort_by(|a, b| b.0.total_cmp(&a.0));
    assert!(
        worst.is_empty(),
        "{} cells read worse; worst:\n{}",
        worst.len(),
        worst
            .iter()
            .take(15)
            .map(|w| w.1.clone())
            .collect::<Vec<_>>()
            .join("\n")
    );
}
