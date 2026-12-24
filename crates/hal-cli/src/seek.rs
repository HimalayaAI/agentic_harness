//! Where in the repo a question may be answered: HAL looks for the
//! question's own words before the model does. Small models search for
//! phrases they made up and stop at the first hit, which also hides a second
//! file that says something else.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 512 << 10;
/// PDFs take a program each to read.
const MAX_PDFS: usize = 25;
const TIME: Duration = Duration::from_secs(5);
/// Words this many lines apart belong together.
const WINDOW: usize = 12;
/// A word in no more files than this can point to one by itself.
const FEW: usize = 5;

/// A place worth reading: the file, and its best line (from 1), or page of
/// a PDF.
#[derive(Debug, PartialEq)]
pub struct Place {
    pub path: PathBuf,
    pub line: usize,
}

/// "deleted" and "deletes" are the same word here, roughly.
fn stem(w: &str) -> String {
    for end in ["ing", "ed", "es", "s"] {
        if let Some(s) = w.strip_suffix(end)
            && s.chars().count() >= 4
        {
            return s.trim_end_matches('e').into();
        }
    }
    w.trim_end_matches('e').into()
}

pub fn words(s: &str) -> impl Iterator<Item = String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(|w| stem(&w.to_lowercase()))
}

/// The question's words that say what it is about.
pub fn wanted(question: &str) -> HashSet<String> {
    const COMMON: &str = "the and are was were for from with that this what when where which who whom whose why how \
        does did has have had can could should would will may might must not many much long often there their they \
        them its his her our your you into onto over under about after before between than then been being any all \
        some more most other such only same very just also each every use used using happens happen";
    let common: HashSet<String> = words(COMMON).collect();
    words(question).filter(|w| !common.contains(w)).collect()
}

/// The files that hold most of the question's words close together, best
/// first; then, if there is room, files that share only one word with it, if
/// few files have that word. `secret` files are never opened.
pub fn places(
    root: &Path,
    question: &str,
    secret: &dyn Fn(&Path) -> bool,
    max: usize,
) -> Vec<Place> {
    let want = wanted(question);
    if want.is_empty() {
        return vec![];
    }
    let until = Instant::now() + TIME;
    let mut in_files: HashMap<String, usize> = HashMap::new();
    let mut hits: Vec<(PathBuf, Vec<(usize, String)>)> = vec![];
    let mut seen = 0usize;
    let mut pdfs = 0usize;
    for p in hal_tools::fs::files(root).take(MAX_FILES) {
        if Instant::now() > until {
            break;
        }
        // Copies HAL saved (older versions didn't hide them from git).
        let own = p
            .strip_prefix(root)
            .is_ok_and(|r| r.starts_with(".hal/out"));
        let pdf = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        if own || secret(&p) || (!pdf && std::fs::metadata(&p).is_ok_and(|m| m.len() > MAX_BYTES)) {
            continue;
        }
        let lines: Vec<String> = if pdf {
            pdfs += 1;
            if pdfs > MAX_PDFS {
                continue;
            }
            match hal_tools::pdf::read(&p) {
                Ok(pages) => pages, // a page counts as a line
                Err(_) => continue,
            }
        } else {
            match std::fs::read_to_string(&p) {
                Ok(t) => t.lines().map(str::to_string).collect(),
                Err(_) => continue, // not text
            }
        };
        seen += 1;
        let found: Vec<(usize, String)> = lines
            .iter()
            .enumerate()
            .flat_map(|(i, l)| words(l).map(move |w| (i, w)))
            .filter(|(_, w)| want.contains(w))
            .collect();
        let distinct: HashSet<&String> = found.iter().map(|(_, w)| w).collect();
        for w in distinct {
            *in_files.entry(w.clone()).or_default() += 1;
        }
        if !found.is_empty() {
            hits.push((p, found));
        }
    }
    // A word in every file says little.
    let worth = |w: &String| (1.0 + seen as f64 / in_files[w] as f64).ln();
    let mut ranked: Vec<(f64, bool, Place)> = hits
        .into_iter()
        .filter_map(|(path, found)| {
            let pdf = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
            let window = if pdf { 1 } else { WINDOW };
            let best = (0..found.len())
                .map(|a| {
                    let near: HashSet<&String> = found[a..]
                        .iter()
                        .take_while(|(l, _)| l - found[a].0 < window)
                        .map(|(_, w)| w)
                        .collect();
                    (near.iter().map(|w| worth(w)).sum::<f64>(), near.len(), a)
                })
                .max_by(|a, b| a.0.total_cmp(&b.0).then(b.2.cmp(&a.2)))?;
            // One shared word is often chance, but a file that answers in
            // other words may share no more ("climbing", "ascent").
            let near = best.1 >= 2.min(want.len());
            let rare = in_files[&found[best.2].1] <= FEW;
            (near || rare).then(|| {
                let line = found[best.2].0 + 1;
                (best.0, near, Place { path, line })
            })
        })
        .collect();
    ranked.sort_by(|a, b| {
        (b.1.cmp(&a.1))
            .then(b.0.total_cmp(&a.0))
            .then_with(|| a.2.path.cmp(&b.2.path))
    });
    ranked.into_iter().take(max).map(|(_, _, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_file_on_the_subject_and_no_secret_one() {
        let d = tempfile::tempdir().unwrap();
        let w = |n: &str, t: &str| {
            std::fs::create_dir_all(d.path().join(n).parent().unwrap()).unwrap();
            std::fs::write(d.path().join(n), t).unwrap()
        };
        w(
            "docs/storage.md",
            "# Storage\nUploads are kept for 30 days and then deleted.\n",
        );
        w("docs/faq.md", "How long do you keep my uploads? 14 days.\n");
        w(".env", "uploads kept days deleted\n");
        w(".hal/out/read-1.txt", "uploads kept 30 days deleted\n");
        w("other.md", "Nothing here is deleted.\n");
        w(
            "big.md",
            &format!("uploads\n{}days\n", "filler\n".repeat(50)),
        );
        std::fs::write(d.path().join("x.bin"), [0u8, 159, 146, 150]).unwrap();
        let got = places(
            d.path(),
            "How many days are uploads kept before they are deleted?",
            &hal_policy::is_sensitive_file,
            5,
        );
        let names: Vec<_> = got
            .iter()
            .map(|p| (p.path.file_name().unwrap().to_str().unwrap(), p.line))
            .collect();
        assert_eq!(names[..2], [("storage.md", 2), ("faq.md", 1)]);
        assert!(!names.iter().any(|n| [".env", "read-1.txt"].contains(&n.0)));
        // One shared word is enough while few files have it.
        let one = |max| places(d.path(), "Is a filler ever kept?", &|_| false, max);
        assert!(one(5).iter().any(|p| p.path.ends_with("docs/storage.md")));
        for i in 0..FEW {
            w(&format!("n{i}.md"), "kept\n");
        }
        assert!(!one(20).iter().any(|p| p.path.ends_with("docs/storage.md")));
        assert!(places(d.path(), "why is that?", &|_| false, 5).is_empty());
    }

    #[test]
    fn a_pdf_is_found_by_page() {
        if !hal_tools::pdf::available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let pdf = hal_tools::pdf::sample(&["Contents", "Hikers slow down on steep slopes."]);
        std::fs::write(d.path().join("paper.pdf"), pdf).unwrap();
        std::fs::write(d.path().join("bad.pdf"), "%PDF-steep slopes").unwrap();
        let got = places(d.path(), "Do steep slopes slow hikers?", &|_| false, 5);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].line, 2, "the page");
    }
}
