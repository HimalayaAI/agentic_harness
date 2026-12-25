//! Papers read before, as text, so a second study doesn't fetch them again.
//! Only public papers get here, by the address they came from. It is a cache:
//! deleting it loses nothing.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DAY: u64 = 24 * 3600;
/// Authors post new versions under the same address.
const FRESH: Duration = Duration::from_secs(30 * DAY);
const MAX_FILES: usize = 300;

fn dir() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("hal").join("papers"))
}

fn name(url: &str) -> String {
    format!("{}.txt", crate::evidence::hash(url))
}

pub fn get(url: &str) -> Option<String> {
    get_in(&dir()?, url)
}

pub fn keep(url: &str, text: &str) {
    if let Some(d) = dir() {
        // Without it the paper is only fetched again.
        let _ = keep_in(&d, url, text);
    }
}

fn get_in(dir: &Path, url: &str) -> Option<String> {
    let f = dir.join(name(url));
    let age = f.metadata().ok()?.modified().ok()?.elapsed().ok()?;
    let text = std::fs::read_to_string(f).ok().filter(|_| age < FRESH)?;
    // The address is the first line: a name is only part of its hash.
    let (from, text) = text.split_once('\n')?;
    (from == url
        && (text.starts_with("[page 1]\n") || text.starts_with(hal_tools::search::FULL_TEXT)))
    .then(|| text.to_string())
}

fn keep_in(dir: &Path, url: &str, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut old: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(dir)?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "txt"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    old.sort();
    for (_, f) in old.iter().take((old.len() + 1).saturating_sub(MAX_FILES)) {
        std::fs::remove_file(f)?;
    }
    // Whole or not at all, also when two studies run.
    let part = dir.join(format!("{}.{}", name(url), std::process::id()));
    std::fs::write(&part, format!("{url}\n{text}"))?;
    std::fs::rename(part, dir.join(name(url)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paper_is_kept_for_a_month() {
        let d = tempfile::tempdir().unwrap();
        let (url, text) = ("https://arxiv.org/pdf/1", "[page 1]\nSlopes.\n");
        assert_eq!(get_in(d.path(), url), None);
        keep_in(d.path(), url, text).unwrap();
        assert_eq!(get_in(d.path(), url).as_deref(), Some(text));
        assert_eq!(get_in(d.path(), "https://arxiv.org/pdf/2"), None);
        let f = std::fs::File::options()
            .write(true)
            .open(d.path().join(name(url)))
            .unwrap();
        f.set_modified(SystemTime::now() - FRESH * 2).unwrap();
        assert_eq!(get_in(d.path(), url), None);
        for i in 0..MAX_FILES + 5 {
            keep_in(d.path(), &i.to_string(), text).unwrap();
        }
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), MAX_FILES);
    }
}
