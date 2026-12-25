//! PDFs as text, page by page.
//!
//! A PDF is a program's worth of untrusted input, so poppler's `pdftotext`
//! reads it in a sandbox of its own: no network, no home folder, no
//! environment; the file goes in and text comes out. Without bubblewrap HAL
//! doesn't open PDFs.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

pub const MAX_BYTES: usize = 30 << 20;
/// Of text; a long book is cut here.
const MAX_TEXT: u64 = 4 << 20;

pub fn is_pdf(b: &[u8]) -> bool {
    b.starts_with(b"%PDF-")
}

/// The line before each page's text.
pub fn marker(page: usize) -> String {
    format!("[page {page}]")
}

/// The page a marker line starts.
pub fn page_of(line: &str) -> Option<usize> {
    line.trim()
        .strip_prefix("[page ")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// Pages `from` (1-based) onwards, `n` of them, each under its marker.
pub fn paged(pages: &[String], from: usize, n: usize) -> String {
    pages
        .iter()
        .enumerate()
        .skip(from.max(1) - 1)
        .take(n)
        .map(|(i, p)| format!("{}\n{}\n", marker(i + 1), p.trim_end()))
        .collect()
}

fn sandboxed() -> Command {
    let mut c = Command::new("bwrap");
    c.args(["--unshare-all", "--die-with-parent", "--new-session"]);
    c.args(["--clearenv", "--ro-bind", "/usr", "/usr"]);
    for d in ["/bin", "/sbin", "/lib", "/lib64", "/lib32"] {
        match std::fs::read_link(d) {
            Ok(to) => {
                c.arg("--symlink").arg(to).arg(d);
            }
            Err(_) => {
                c.args(["--ro-bind-try", d, d]);
            }
        }
    }
    for d in ["/nix/store", "/etc/fonts", "/etc/ld.so.cache"] {
        c.args(["--ro-bind-try", d, d]);
    }
    c.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    c.args(["--chdir", "/tmp", "--setenv", "LC_ALL", "C.UTF-8"]);
    c
}

/// Where the program is; inside the sandbox there is no PATH to search.
fn program(name: &str) -> Option<std::path::PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        // Checked where it leads, called by its own name: some systems have
        // one program behind many names.
        .find(|p| {
            p.canonicalize().is_ok_and(|to| {
                ["/usr", "/nix/store", "/bin"]
                    .iter()
                    .any(|d| to.starts_with(d))
            }) && ["/usr", "/nix/store", "/bin"]
                .iter()
                .any(|d| p.starts_with(d))
        })
}

/// The text of each page, then the rows of its tables. Blocks; at most
/// about 40 s.
pub fn pages(bytes: &[u8]) -> Result<Vec<String>, String> {
    let text = extract(bytes, &[])?;
    let mut pages: Vec<String> = text.split('\u{c}').map(plain).collect();
    while pages.last().is_some_and(|p| p.trim().is_empty()) {
        pages.pop();
    }
    if pages.is_empty() {
        return Err("the PDF has no text in it (scanned pages?)".into());
    }
    // In reading order a table's cells come one by one, and nobody can tell
    // which belong together. Laid out as printed, its rows are lines.
    if pages.iter().any(|p| p.contains("Table"))
        && let Ok(laid) = extract(bytes, &["-layout"])
    {
        for (page, laid) in pages.iter_mut().zip(laid.split('\u{c}')) {
            for t in tables(laid) {
                page.push_str(&format!("\n{}\n", plain(&t)));
            }
        }
    }
    Ok(pages)
}

/// The tables with numbers on a page laid out as printed, a line per row.
fn tables(page: &str) -> Vec<String> {
    static GAP: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\s{2,}").expect("valid"));
    static CAPTION: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*Table\s+\w+[.:\s]").expect("valid"));
    let number = |c: &str| {
        c.chars().any(|c| c.is_ascii_digit())
            && c.chars()
                .all(|c| c.is_ascii_digit() || "+-\u{2212}\u{2013}.,%*()\u{b1}<=/".contains(c))
    };
    let cells = |l: &str| -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for c in GAP.split(l.trim()).filter(|c| !c.is_empty()) {
            // Numbers in narrow columns are one space apart.
            let mut words: Vec<&str> = c.split(' ').collect();
            let mut tail = vec![];
            while words.last().is_some_and(|w| number(w)) {
                tail.extend(words.pop());
            }
            if !words.is_empty() {
                out.push(words.join(" "));
            }
            out.extend(tail.into_iter().rev().map(String::from));
        }
        out
    };
    let lines: Vec<&str> = page.lines().collect();
    let mut found = vec![];
    for (i, l) in lines
        .iter()
        .enumerate()
        .filter(|(_, l)| CAPTION.is_match(l))
    {
        let mut rows: Vec<String> = vec![];
        let mut head = String::new();
        let mut other = 0;
        for l in lines[i + 1..]
            .iter()
            .take(60)
            .filter(|l| !l.trim().is_empty())
        {
            if CAPTION.is_match(l) {
                break;
            }
            let c = cells(l);
            let numbers = c.iter().filter(|c| number(c)).count();
            // Text of another column next to the table would be read as part
            // of the row.
            if numbers >= 2 && c.iter().all(|c| c.chars().count() <= 45) {
                rows.push(c.join(" | "));
                other = 0;
            } else if rows.is_empty() && c.len() >= 2 {
                head = c.join(" | ");
            } else {
                other += 1;
                if other > 3 {
                    break;
                }
            }
        }
        if rows.len() >= 2 {
            let head = if head.is_empty() {
                head
            } else {
                format!("{head}\n")
            };
            found.push(format!("{}\n{head}{}", l.trim(), rows.join("\n")));
        }
    }
    found
}

fn extract(bytes: &[u8], how: &[&str]) -> Result<String, String> {
    if !is_pdf(bytes) {
        return Err("this isn't a PDF".into());
    }
    if bytes.len() > MAX_BYTES {
        return Err(format!("the PDF is over {} MB", MAX_BYTES >> 20));
    }
    if !hal_sandbox::available() {
        return Err(
            "reading PDFs needs bubblewrap (bwrap), to keep them away from your files".into(),
        );
    }
    let tool = program("pdftotext")
        .ok_or("reading PDFs needs pdftotext (package poppler or poppler-utils)")?;
    let limit = program("timeout").ok_or("reading PDFs needs timeout (package coreutils)")?;
    let mut child = sandboxed()
        .arg("--")
        .arg(limit)
        .args(["-k", "1", "20"])
        .arg(tool)
        .args(how)
        .args(["-enc", "UTF-8", "-q", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("can't start the PDF reader: {e}"))?;
    let mut stdin = child.stdin.take().expect("piped");
    let mut out = vec![];
    std::thread::scope(|s| {
        s.spawn(move || {
            // A reader that gives up closes the pipe; its exit says why.
            let _ = stdin.write_all(bytes);
        });
        let mut stdout = child.stdout.take().expect("piped").take(MAX_TEXT);
        let _ = stdout.read_to_end(&mut out);
    });
    let status = child.wait().map_err(|e| e.to_string())?;
    if out.is_empty() || (!status.success() && (out.len() as u64) < MAX_TEXT) {
        return Err("the PDF can't be read (broken, encrypted or too slow)".into());
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Words split at the end of a line are joined, and typeset letter pairs
/// spelled out, so a quote reads as the author wrote it.
fn plain(page: &str) -> String {
    let mut s = crate::web::tidy(page);
    for (a, b) in [
        ("\u{fb00}", "ff"),
        ("\u{fb01}", "fi"),
        ("\u{fb02}", "fl"),
        ("\u{fb03}", "ffi"),
        ("\u{fb04}", "ffl"),
        ("\u{ad}", ""),
    ] {
        s = s.replace(a, b);
    }
    static SPLIT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(\p{Ll})-\n(\p{Ll})").expect("valid"));
    SPLIT.replace_all(&s, "$1$2").into_owned()
}

/// A PDF on disk.
pub fn read(path: &Path) -> Result<Vec<String>, String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > MAX_BYTES as u64 {
        return Err(format!("the PDF is over {} MB", MAX_BYTES >> 20));
    }
    pages(&std::fs::read(path).map_err(|e| e.to_string())?)
}

/// A small PDF with these pages, for tests here and in other crates.
#[doc(hidden)]
pub fn sample(pages: &[&str]) -> Vec<u8> {
    let n = pages.len();
    let kids: String = (0..n).map(|i| format!("{} 0 R ", 4 + 2 * i)).collect();
    let mut objs = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        format!("<</Type/Pages/Count {n}/Kids[{kids}]>>"),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
    ];
    for (i, p) in pages.iter().enumerate() {
        let lines: String = p.lines().map(|l| format!("({l})' ")).collect();
        let s = format!("BT /F1 12 Tf 14 TL 50 700 Td {lines}ET");
        objs.push(format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Resources<</Font<</F1 3 0 R>>>>/Contents {} 0 R>>",
            5 + 2 * i
        ));
        objs.push(format!("<</Length {}>>stream\n{s}\nendstream", s.len()));
    }
    let mut out = "%PDF-1.4\n".to_string();
    let mut at = vec![];
    for (i, o) in objs.iter().enumerate() {
        at.push(out.len());
        out.push_str(&format!("{} 0 obj{o}endobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1));
    for a in &at {
        out.push_str(&format!("{a:010} 00000 n \n"));
    }
    out.push_str(&format!(
        "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF",
        at.len() + 1
    ));
    out.into_bytes()
}

/// Whether PDFs can be read on this machine.
pub fn available() -> bool {
    hal_sandbox::available() && program("pdftotext").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_keeps_its_rows() {
        let page = "   which is in line with previous findings.\n\n     Table 2. Final model\n                     a        b      c\n    \
                    Paved road     1.580 -0.00389   -0.00726\n    Off-road (light)  1.443 -0.00731   -0.00965\n\n   Fig 3 shows it.\n";
        assert_eq!(
            tables(page),
            [
                "Table 2. Final model\na | b | c\nPaved road | 1.580 | -0.00389 | -0.00726\nOff-road (light) | 1.443 | -0.00731 | -0.00965"
            ]
        );
        assert!(tables("Table 2 shows that speed fell.\nIt was slow.").is_empty());
    }

    #[test]
    fn pages_come_out_as_text_and_split_words_are_joined() {
        assert!(pages(b"hello").is_err());
        if !available() {
            return;
        }
        let p = pages(&sample(&["Walking up-\nhill is slow.", "Page two."])).unwrap();
        assert_eq!(p.len(), 2);
        assert!(p[0].contains("Walking uphill is slow."), "{p:?}");
        let t = paged(&p, 2, 5);
        assert_eq!(t, "[page 2]\nPage two.\n");
        assert_eq!(page_of(t.lines().next().unwrap()), Some(2));
        assert_eq!(page_of("[page x]"), None);
        assert!(pages(b"%PDF-1.4 broken").is_err());
        // The reader sees neither your files nor the network.
        let home = std::env::var("HOME").unwrap();
        let o = sandboxed()
            .args(["--", "/usr/bin/ls", &home])
            .output()
            .unwrap();
        assert!(!o.status.success());
    }
}
