//! A report as a Word file or a web page, made from the Markdown that
//! `report` writes: headings, bullets, quotes and paragraphs with *italic*,
//! `code`, <links> and escaped characters. No other program is needed.

use std::io::Write;

#[derive(Debug, PartialEq, Clone, Copy)]
enum Kind {
    Title,
    Heading,
    Bullet,
    Quote,
    Text,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Look {
    Plain,
    Italic,
    Code,
    Link,
}

type Line = (Kind, Vec<(Look, String)>);

fn read(md: &str) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    let mut gap = true;
    for l in md.lines() {
        if l.trim().is_empty() {
            gap = true;
            continue;
        }
        let (kind, text) = if let Some(t) = l.strip_prefix("## ") {
            (Kind::Heading, t)
        } else if let Some(t) = l.strip_prefix("# ") {
            (Kind::Title, t)
        } else if let Some(t) = l.trim_start().strip_prefix("> ") {
            (Kind::Quote, t)
        } else if let Some(t) = l.strip_prefix("- ") {
            (Kind::Bullet, t)
        } else {
            (Kind::Text, l)
        };
        let mut spans = inline(text);
        match out.last_mut() {
            // Lines without a blank one between them are one paragraph.
            Some((Kind::Text, last)) if kind == Kind::Text && !gap => {
                last.push((Look::Plain, " ".into()));
                last.append(&mut spans);
            }
            _ => out.push((kind, spans)),
        }
        gap = false;
    }
    out
}

fn inline(s: &str) -> Vec<(Look, String)> {
    let mut out: Vec<(Look, String)> = vec![];
    let mut now = String::new();
    let mut look = Look::Plain;
    let mut end = |now: &mut String, look: Look| {
        if !now.is_empty() {
            out.push((look, std::mem::take(now)));
        }
    };
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        let next = match (look, c) {
            // Code and links hold their text as it is.
            (Look::Plain | Look::Italic, '\\') => {
                now.extend(chars.next());
                continue;
            }
            (Look::Plain, '*') => Look::Italic,
            (Look::Plain, '`') => Look::Code,
            (Look::Plain, '<') => Look::Link,
            (Look::Italic, '*') | (Look::Code, '`') | (Look::Link, '>') => Look::Plain,
            _ => {
                now.push(c);
                continue;
            }
        };
        end(&mut now, look);
        look = next;
    }
    end(&mut now, look);
    out
}

fn esc(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // XML has no place for these.
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// One page without scripts or anything loaded from elsewhere. It prints
/// well, also to PDF.
pub fn html(md: &str) -> String {
    let lines = read(md);
    let title: String = lines
        .iter()
        .find(|(k, _)| *k == Kind::Title)
        .map(|(_, s)| s.iter().map(|(_, t)| esc(t)).collect())
        .unwrap_or_default();
    let mut body = String::new();
    let mut list = false;
    for (kind, spans) in &lines {
        let text: String = spans
            .iter()
            .map(|(look, t)| match look {
                Look::Plain => esc(t),
                Look::Italic => format!("<i>{}</i>", esc(t)),
                Look::Code => format!("<code>{}</code>", esc(t)),
                Look::Link if t.starts_with("https://") || t.starts_with("http://") => {
                    format!("<a href=\"{0}\">{0}</a>", esc(t))
                }
                Look::Link => esc(t),
            })
            .collect();
        let inside = matches!(kind, Kind::Bullet) || (list && *kind == Kind::Quote);
        if list != inside {
            body.push_str(if inside { "<ul>\n" } else { "</ul>\n" });
            list = inside;
        }
        body.push_str(&match kind {
            Kind::Title => format!("<h1>{text}</h1>\n"),
            Kind::Heading => format!("<h2>{text}</h2>\n"),
            Kind::Bullet => format!("<li>{text}</li>\n"),
            Kind::Quote if list => format!("<li class=\"q\">{text}</li>\n"),
            Kind::Quote => format!("<blockquote>{text}</blockquote>\n"),
            Kind::Text => format!("<p>{text}</p>\n"),
        });
    }
    if list {
        body.push_str("</ul>\n");
    }
    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n<title>{title}</title>\n<style>\n\
         body {{ max-width: 42em; margin: 2em auto; padding: 0 1em; font: 1.05em/1.5 Georgia, serif; overflow-wrap: anywhere; }}\n\
         h2 {{ margin-top: 1.6em; font-size: 1.2em; }}\n\
         .q, blockquote {{ list-style: none; color: #555; font-size: .92em; }}\n\
         @media print {{ body {{ max-width: none; margin: 0; }} a {{ color: inherit; }} h2 {{ break-after: avoid; }} }}\n\
         </style>\n</head>\n<body>\n{body}</body>\n</html>\n"
    )
}

/// A Word document.
pub fn docx(md: &str) -> std::io::Result<Vec<u8>> {
    const NS: &str = "http://schemas.openxmlformats.org";
    const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    let mut body = String::new();
    for (kind, spans) in read(md) {
        let style = match kind {
            Kind::Title => "Title",
            Kind::Heading => "Heading1",
            Kind::Bullet => "ListBullet",
            Kind::Quote => "Quote",
            Kind::Text => "Normal",
        };
        body.push_str(&format!(
            "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>"
        ));
        if kind == Kind::Bullet {
            body.push_str("<w:r><w:t>\u{2022}</w:t><w:tab/></w:r>");
        }
        for (look, t) in spans {
            let r = match look {
                Look::Plain => "",
                Look::Italic => "<w:rPr><w:i/></w:rPr>",
                Look::Code => {
                    "<w:rPr><w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\"/></w:rPr>"
                }
                Look::Link => "<w:rPr><w:color w:val=\"1F4E9E\"/></w:rPr>",
            };
            body.push_str(&format!(
                "<w:r>{r}<w:t xml:space=\"preserve\">{}</w:t></w:r>",
                esc(&t)
            ));
        }
        body.push_str("</w:p>");
    }
    let style = |id: &str, name: &str, p: &str, r: &str| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"{}><w:name w:val=\"{name}\"/>\
             <w:pPr>{p}</w:pPr><w:rPr>{r}</w:rPr></w:style>",
            if id == "Normal" {
                " w:default=\"1\""
            } else {
                ""
            }
        )
    };
    let after = |n: u32| format!("<w:spacing w:before=\"0\" w:after=\"{n}\"/>");
    let styles = [
        style("Normal", "Normal", &after(120), "<w:sz w:val=\"22\"/>"),
        style("Title", "Title", &after(240), "<w:b/><w:sz w:val=\"36\"/>"),
        style(
            "Heading1",
            "heading 1",
            "<w:keepNext/><w:spacing w:before=\"280\" w:after=\"100\"/><w:outlineLvl w:val=\"0\"/>",
            "<w:b/><w:sz w:val=\"26\"/>",
        ),
        style(
            "ListBullet",
            "List Bullet",
            &format!(
                "<w:tabs><w:tab w:val=\"left\" w:pos=\"360\"/></w:tabs>{}<w:ind w:left=\"360\" w:hanging=\"360\"/>",
                after(60)
            ),
            "<w:sz w:val=\"22\"/>",
        ),
        style(
            "Quote",
            "Quote",
            &format!("{}<w:ind w:left=\"720\"/>", after(120)),
            "<w:color w:val=\"555555\"/><w:sz w:val=\"20\"/>",
        ),
    ]
    .concat();
    let w = format!("xmlns:w=\"{NS}/wordprocessingml/2006/main\"");
    let rel = |t: &str, to: &str| {
        format!(
            "{HEAD}<Relationships xmlns=\"{NS}/package/2006/relationships\"><Relationship Id=\"rId1\" \
             Type=\"{NS}/officeDocument/2006/relationships/{t}\" Target=\"{to}\"/></Relationships>"
        )
    };
    let kind = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    zip(&[
        (
            "[Content_Types].xml",
            format!(
                "{HEAD}<Types xmlns=\"{NS}/package/2006/content-types\">\
                 <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
                 <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
                 <Override PartName=\"/word/document.xml\" ContentType=\"{kind}.document.main+xml\"/>\
                 <Override PartName=\"/word/styles.xml\" ContentType=\"{kind}.styles+xml\"/></Types>"
            ),
        ),
        ("_rels/.rels", rel("officeDocument", "word/document.xml")),
        ("word/_rels/document.xml.rels", rel("styles", "styles.xml")),
        (
            "word/document.xml",
            format!(
                "{HEAD}<w:document {w}><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/>\
                 <w:pgMar w:top=\"1300\" w:right=\"1300\" w:bottom=\"1300\" w:left=\"1300\" w:header=\"700\" \
                 w:footer=\"700\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
            ),
        ),
        (
            "word/styles.xml",
            format!("{HEAD}<w:styles {w}>{styles}</w:styles>"),
        ),
    ])
}

/// A zip file with these files in it, uncompressed.
fn zip(files: &[(&str, String)]) -> std::io::Result<Vec<u8>> {
    let mut out: Vec<u8> = vec![];
    let mut list: Vec<u8> = vec![];
    for (name, text) in files {
        let at = out.len() as u32;
        let size = (text.len() as u32).to_le_bytes();
        let mut head: Vec<u8> = vec![20, 0, 0, 0, 0, 0];
        // 1 January 1980, midnight: files made twice are the same.
        head.extend([0, 0, 0x21, 0]);
        head.extend(crc32fast::hash(text.as_bytes()).to_le_bytes());
        head.extend(size);
        head.extend(size);
        head.extend((name.len() as u16).to_le_bytes());
        head.extend([0, 0]);
        out.write_all(b"PK\x03\x04")?;
        out.write_all(&head)?;
        out.write_all(name.as_bytes())?;
        out.write_all(text.as_bytes())?;
        list.write_all(b"PK\x01\x02\x14\x00")?;
        list.write_all(&head)?;
        list.write_all(&[0; 10])?;
        list.write_all(&at.to_le_bytes())?;
        list.write_all(name.as_bytes())?;
    }
    let n = (files.len() as u16).to_le_bytes();
    let at = out.len() as u32;
    out.write_all(&list)?;
    out.write_all(b"PK\x05\x06\0\0\0\0")?;
    out.write_all(&n)?;
    out.write_all(&n)?;
    out.write_all(&(list.len() as u32).to_le_bytes())?;
    out.write_all(&at.to_le_bytes())?;
    out.write_all(&[0, 0])?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MD: &str = "# A \\*b\\* & c\n\n## Answer\n\nFast [1]\nslow [2]\n\n- one\n  > \u{201c}a \\< b\u{201d} (1, p. 2)\n\n\
                      \\[1\\] Wood (2023). *Speeds*. <https://a.example/x?a=1&b=2> `wood2023`\n";

    #[test]
    fn markdown_is_read_as_the_report_writes_it() {
        let l = read(MD);
        let kinds: Vec<Kind> = l.iter().map(|l| l.0).collect();
        assert_eq!(
            kinds,
            [
                Kind::Title,
                Kind::Heading,
                Kind::Text,
                Kind::Bullet,
                Kind::Quote,
                Kind::Text
            ]
        );
        assert_eq!(l[0].1, [(Look::Plain, "A *b* & c".to_string())]);
        assert_eq!(
            l[2].1.iter().map(|s| s.1.as_str()).collect::<String>(),
            "Fast [1] slow [2]"
        );
        assert!(l[5].1.contains(&(Look::Italic, "Speeds".into())));
        assert!(
            l[5].1
                .contains(&(Look::Link, "https://a.example/x?a=1&b=2".into()))
        );
        assert!(l[5].1.contains(&(Look::Code, "wood2023".into())));
    }

    #[test]
    fn nothing_from_a_source_becomes_markup() {
        let h = html("# <script>x</script>\n\n<javascript:alert(1)> \\<b\\>\n");
        assert!(
            !h.contains("<script") && !h.contains("href") && !h.contains("<b>"),
            "{h}"
        );
        let h = html(MD);
        assert!(h.contains("<a href=\"https://a.example/x?a=1&amp;b=2\">"));
        assert!(h.contains(
            "<ul>\n<li>one</li>\n<li class=\"q\">\u{201c}a &lt; b\u{201d} (1, p. 2)</li>\n</ul>"
        ));
        let d = docx(MD).unwrap();
        assert!(d.starts_with(b"PK\x03\x04"));
        let s = String::from_utf8_lossy(&d);
        assert!(s.contains("A *b* &amp; c</w:t>") && s.contains("a &lt; b"));
    }
}
