//! Looking at finished studies: a source's quotes in place, and what changed
//! between two of them.

use super::{Claim, Study, Verdict, clean, plain, says_the_same};
use anyhow::{Result, bail};

/// Source `n` of the answer, with each quote marked in the text around it.
pub fn source(s: &Study, n: usize) -> Result<Vec<String>> {
    let (_, quotes) = s.told();
    let Some(of) = n.checked_sub(1).and_then(|i| quotes.get(i)) else {
        bail!("{} has sources 1 to {}", s.id, quotes.len());
    };
    let mut out = vec![];
    for q in of {
        let from = s.source(&q.source);
        if out.is_empty() {
            let name = from.map_or(q.source.clone(), |f| clean(&f.label(q.line)));
            out.push(format!("[{n}] {name}"));
        }
        let what: Vec<&str> = s
            .claims
            .iter()
            .filter(|c| c.cites.iter().any(|o| o.quote == q.quote))
            .map(|c| c.text.as_str())
            .collect();
        out.push(String::new());
        out.extend(what.iter().map(|t| format!("Quoted for: {t}")));
        out.push(format!("  \u{2026}{}\u{2026}", plain(&q.around)));
    }
    Ok(out)
}

/// What `new` says that `old` didn't, and the other way round.
pub fn compare(old: &Study, new: &Study) -> Vec<String> {
    let mut out = vec![];
    for (s, name) in [(old, "Before"), (new, "Now")] {
        out.push(format!("{name}, {} ({}): {}", s.started, s.id, s.question));
        out.extend(s.answer.iter().map(|(t, _)| format!("  {t}")));
        if s.answer.is_empty() {
            out.push("  no short answer".into());
        }
    }
    if clean(&old.question) != clean(&new.question) {
        out.push("These are different questions, so much of this will differ.".into());
    }
    let held =
        |s: &Study| -> Vec<Claim> { s.with(Verdict::Supported).map(|(_, c)| c.clone()).collect() };
    let (a, b) = (held(old), held(new));
    let only = |x: &[Claim], y: &[Claim]| -> Vec<String> {
        x.iter()
            .filter(|c| !y.iter().any(|o| near(c, o)))
            .map(|c| c.text.clone())
            .collect()
    };
    let origins = |s: &Study| -> Vec<String> {
        let mut v = vec![];
        for (_, c) in s.with(Verdict::Supported) {
            for q in &c.cites {
                let l = s.source(&q.source).map(|s| clean(&s.origin));
                v.extend(l.filter(|l| !v.contains(l)));
            }
        }
        v
    };
    let (p, q) = (origins(old), origins(new));
    let minus = |x: &[String], y: &[String]| -> Vec<String> {
        x.iter().filter(|o| !y.contains(o)).cloned().collect()
    };
    let same = a.len() - only(&a, &b).len();
    for (head, l) in [
        ("Only now", only(&b, &a)),
        ("Only before", only(&a, &b)),
        ("Sources used only now", minus(&q, &p)),
        ("Sources used only before", minus(&p, &q)),
    ] {
        if !l.is_empty() {
            out.extend([String::new(), head.into()]);
            out.extend(l.iter().map(|t| format!("- {t}")));
        }
    }
    out.extend([
        String::new(),
        format!("{same} checked claims in both. Claims are compared by their words, so the same fact in other words shows up twice."),
    ]);
    out
}

/// Studies number their sources anew, so only the quotes and words count.
fn near(a: &Claim, b: &Claim) -> bool {
    let quote = |c: &Claim| -> Vec<String> { c.cites.iter().map(|q| plain(&q.quote)).collect() };
    let within = |x: &str, y: &str| x == y || (y.len() >= 25 && x.contains(y));
    let shared = quote(a).iter().any(|x| {
        let b = quote(b);
        b.iter().any(|y| within(x, y) || within(y, x))
    });
    let bare = |c: &Claim| Claim {
        cites: vec![],
        ..c.clone()
    };
    shared || says_the_same(&bare(a), &bare(b))
}
