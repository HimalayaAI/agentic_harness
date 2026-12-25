//! A study as a document with references: Markdown, and BibTeX for the
//! papers, pages and files it cites. Put together by code from the checked
//! record; no model writes any of it, so it can't invent a reference.

use super::{Cite, Claim, Study, Verdict, clean, doc, plain};
use crate::evidence::Source;
use anyhow::{Context, Result, bail};
use hal_tools::search::family;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Text from a source or a model, so that Markdown shows it as it is.
fn md(s: &str) -> String {
    let mut out = String::new();
    for c in clean(s).chars() {
        if "\\`*_[]<>|#$&~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// For a BibTeX value in braces.
fn tex(s: &str) -> String {
    let mut out = String::new();
    for c in plain(s).chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' | '}' | '%' | '&' | '#' | '_' | '$' => {
                out.push('\\');
                out.push(c);
            }
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            c => out.push(c),
        }
    }
    out
}

/// What is cited, once each, in the order of first use.
struct Refs<'a> {
    study: &'a Study,
    list: Vec<&'a Source>,
}

impl<'a> Refs<'a> {
    fn number(&mut self, c: &Cite) -> Option<usize> {
        let s = self.study.source(&c.source)?;
        let at = self.list.iter().position(|o| o.origin == s.origin);
        Some(match at {
            Some(i) => i + 1,
            None => {
                self.list.push(s);
                self.list.len()
            }
        })
    }

    fn marks(&mut self, cites: &[Cite]) -> String {
        let mut n: Vec<usize> = cites.iter().filter_map(|c| self.number(c)).collect();
        n.sort();
        n.dedup();
        n.iter().map(|n| format!("[{n}]")).collect()
    }

    fn claim(&mut self, out: &mut String, c: &Claim) {
        out.push_str(&format!("- {} {}\n", md(&c.text), self.marks(&c.cites)));
        for q in &c.cites {
            let n = self.number(q).unwrap_or(0);
            let place = self
                .study
                .source(&q.source)
                .and_then(|s| s.place(q.line))
                .map(|p| format!(", {p}"))
                .unwrap_or_default();
            out.push_str(&format!(
                "  > \u{201c}{}\u{201d} ({n}{place})\n",
                // The quote itself, marks and all.
                md_quote(&crate::eco::trunc(&plain(&q.quote), 500))
            ));
        }
    }

    /// BibTeX keys: wood2023improved.
    fn keys(&self) -> Vec<String> {
        let word = |s: &str| -> String {
            s.chars()
                .filter(char::is_ascii_alphanumeric)
                .collect::<String>()
                .to_lowercase()
        };
        let mut seen = HashSet::new();
        self.list
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let base = match &s.paper {
                    Some(p) => {
                        let who = p.authors.first().map_or("", |a| family(a));
                        let what = p.title.split_whitespace().map(word).find(|w| w.len() > 3);
                        let year = p.year.map(|y| y.to_string()).unwrap_or_default();
                        format!("{}{year}{}", word(who), what.unwrap_or_default())
                    }
                    None => String::new(),
                };
                let base = if base.is_empty() {
                    format!("source{}", i + 1)
                } else {
                    base
                };
                let mut key = base.clone();
                let mut n = 2;
                while !seen.insert(key.clone()) {
                    key = format!("{base}{n}");
                    n += 1;
                }
                key
            })
            .collect()
    }
}

fn md_quote(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            let mark = "\\`*_[]<>|#$&~".contains(c).then_some('\\');
            mark.into_iter().chain([c])
        })
        .collect()
}

fn reference(s: &Source, day: &str) -> String {
    let link = |u: &str| match u.contains(['<', '>', ' ']) {
        true => md_quote(u),
        false => format!("<{u}>"),
    };
    match &s.paper {
        Some(p) => {
            let mut who = p.authors.iter().take(6).map(|a| md(a)).collect::<Vec<_>>();
            if p.authors.len() > 6 {
                who.push("et al.".into());
            }
            let who = if who.is_empty() {
                "Unknown authors".into()
            } else {
                who.join(", ")
            };
            let year = p.year.map_or("n.d.".into(), |y| y.to_string());
            let mut r = format!("{who} ({year}). *{}*.", md(&p.title));
            if !p.venue.is_empty() {
                r.push_str(&format!(" {}.", md(&p.venue)));
            }
            r.push_str(&format!(" {}", link(&p.url)));
            r
        }
        None if s.kind == "url" => format!("{}, read {day}.", link(&s.origin)),
        None => {
            let mut r = match s.kind.as_str() {
                "command" => format!("Output of `{}`", plain(&s.origin).replace('`', "'")),
                _ => md_quote(&plain(&s.origin)),
            };
            if !s.commit.is_empty() {
                r.push_str(&format!(", at commit {}", md(&s.commit)));
            }
            if s.second_hand {
                r.push_str(" (second-hand)");
            }
            r + "."
        }
    }
}

fn entry(s: &Source, key: &str, day: &str) -> String {
    let mut f: Vec<(&str, String)> = vec![];
    let mut kind = "misc";
    match &s.paper {
        Some(p) => {
            f.push(("title", format!("{{{}}}", tex(&p.title))));
            let who: Vec<String> = p.authors.iter().map(|a| tex(a)).collect();
            f.push(("author", who.join(" and ")));
            f.push(("year", p.year.map(|y| y.to_string()).unwrap_or_default()));
            if !p.venue.is_empty() && !p.venue.to_lowercase().contains("arxiv") {
                kind = "article";
                f.push(("journal", tex(&p.venue)));
            }
            f.push(("doi", tex(&p.doi)));
            if !p.arxiv.is_empty() {
                f.push(("eprint", tex(&p.arxiv)));
                f.push(("archiveprefix", "arXiv".into()));
            }
            f.push(("url", tex(&p.url)));
        }
        None if s.kind == "url" => {
            f.push(("title", tex(&s.origin)));
            f.push(("url", tex(&s.origin)));
            f.push(("note", format!("Read {day}")));
        }
        None => {
            f.push(("title", tex(&s.origin)));
            if !s.commit.is_empty() {
                f.push(("note", format!("At commit {}", tex(&s.commit))));
            }
        }
    }
    let f: String = f
        .into_iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("  {k} = {{{v}}},\n"))
        .collect();
    format!("@{kind}{{{key},\n{f}}}\n")
}

/// The document and its references.
pub fn both(s: &Study) -> (String, String) {
    let day = s.started.split(' ').next().unwrap_or("").to_string();
    let mut r = Refs {
        study: s,
        list: vec![],
    };
    let mut out = format!("# {}\n\n", md(&s.question));
    let supported: Vec<&Claim> = s.with(Verdict::Supported).map(|(_, c)| c).collect();
    out.push_str("## Answer\n\n");
    if supported.is_empty() {
        out.push_str("No checked source answers this.\n");
    } else if s.answer.is_empty() {
        out.push_str("No short answer held up. These are the claims the sources support.\n");
    }
    if let Some(l) = s.no_answer() {
        out.push_str(&format!("{l}\n\n"));
    }
    for (text, on) in &s.answer {
        let cites: Vec<Cite> = on.iter().flat_map(|i| s.claims[*i].cites.clone()).collect();
        out.push_str(&format!("{} {}\n", md(text), r.marks(&cites)));
    }
    if let Some(l) = s.partly().filter(|_| !supported.is_empty()) {
        out.push_str(&format!("\n{}\n", md(&l)));
    }
    if !supported.is_empty()
        && let Some(t) = s.rests_on()
    {
        out.push_str(&format!("\nThis rests on: {t}.\n"));
    }
    if !supported.is_empty()
        && let Some(t) = s.thin()
    {
        out.push_str(&format!("\nThe evidence is thin: {t}.\n"));
    }
    if !s.conflicts.is_empty() {
        out.push_str("\n## Where the sources disagree\n\n");
        for c in &s.conflicts {
            out.push_str(&format!("{}:\n\n", md(&c.about)));
            for i in [c.a, c.b] {
                let c = &s.claims[i];
                out.push_str(&format!("- {} {}\n", md(&c.text), r.marks(&c.cites)));
            }
            out.push('\n');
        }
    }
    if !supported.is_empty() {
        out.push_str("\n## Evidence\n\n");
        for c in supported {
            r.claim(&mut out, c);
        }
    }
    let doubtful: Vec<&Claim> = [
        Verdict::Contradicted,
        Verdict::NotSupported,
        Verdict::Unchecked,
    ]
    .into_iter()
    .flat_map(|v| s.with(v).map(|(_, c)| c))
    .collect();
    let bare: Vec<&Claim> = s.with(Verdict::Unsourced).map(|(_, c)| c).collect();
    let open = s.open();
    if !(doubtful.is_empty() && bare.is_empty() && open.is_empty()) {
        out.push_str("\n## Not established\n\n");
        for c in doubtful {
            let why = match c.verdict {
                Verdict::Contradicted => "the quoted source says otherwise",
                Verdict::NotSupported => "the quoted passage doesn't support it",
                _ => "not checked",
            };
            out.push_str(&format!(
                "- {} {} ({why})\n",
                md(&c.text),
                r.marks(&c.cites)
            ));
        }
        for c in bare {
            out.push_str(&format!("- {} ({})\n", md(&c.text), md(&c.why)));
        }
        for p in open {
            out.push_str(&format!("- Not answered: {}\n", md(p)));
        }
    }
    out.push_str("\n## How this was made\n\n");
    out.push_str(&format!(
        "HAL {} on {day}{}. {} sources were read. A program looked up every quote in its source, and a \
         model checked that each quote supports its claim. No person has checked the result.\n",
        env!("CARGO_PKG_VERSION"),
        s.model
            .model
            .as_ref()
            .map(|m| format!(", with the model {}", md(m)))
            .unwrap_or_default(),
        s.sources.len(),
    ));
    match s.with(Verdict::Beside).count() {
        0 => {}
        1 => out.push_str("One quoted claim was left out as beside the question.\n"),
        n => out.push_str(&format!(
            "{n} quoted claims were left out as beside the question.\n"
        )),
    }
    let follows = (!s.follows.is_empty())
        .then(|| format!("Follows study {}. Asked as: {}", s.follows, s.typed));
    let notes = follows.into_iter().chain(s.checker_line());
    for l in notes.chain(s.searched_lines()) {
        out.push_str(&format!("\n{}\n", md_quote(&l)));
    }
    let keys = r.keys();
    if !r.list.is_empty() {
        out.push_str("\n## References\n\n");
        for (i, (s, k)) in r.list.iter().zip(&keys).enumerate() {
            // The key is for \cite; plain paragraphs keep the numbers as is.
            out.push_str(&format!("\\[{}\\] {} `{k}`\n\n", i + 1, reference(s, &day)));
        }
    }
    let bib: Vec<String> = r
        .list
        .iter()
        .zip(&keys)
        .map(|(s, k)| entry(s, k, &day))
        .collect();
    (out, bib.join("\n"))
}

/// The two files for `path`, neither of which may exist. `.docx` and `.html`
/// are written as such, anything else as Markdown.
pub fn free(path: &Path) -> Result<(PathBuf, PathBuf)> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let md = path.with_extension(match ext.to_ascii_lowercase().as_str() {
        "docx" => "docx",
        "html" | "htm" => "html",
        "pdf" => bail!(
            "HAL doesn't write PDF itself: write FILE.html or FILE.docx and print that to PDF"
        ),
        _ => "md",
    });
    let bib = path.with_extension("bib");
    if let Some(p) = [&md, &bib].into_iter().find(|p| p.exists()) {
        bail!("{} exists already; name another file", p.display());
    }
    Ok((md, bib))
}

/// Write `path` and the `.bib` next to it. Never over a file that exists.
pub fn write(s: &Study, path: &Path) -> Result<(PathBuf, PathBuf)> {
    let (md, bib) = free(path)?;
    let (text, refs) = both(s);
    let text = match md.extension().and_then(|e| e.to_str()) {
        Some("docx") => doc::docx(&text)?,
        Some("html") => doc::html(&text).into_bytes(),
        _ => text.into_bytes(),
    };
    for (p, t) in [(&md, text), (&bib, refs.into_bytes())] {
        std::fs::File::create_new(p)
            .and_then(|mut f| f.write_all(&t))
            .with_context(|| format!("can't write {}", p.display()))?;
    }
    Ok((md, bib))
}
