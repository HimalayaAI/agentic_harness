//! Width-aware word wrapping into ratatui lines.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Wrap `text` to `width` columns. The first visual line gets `first`
/// prefix, continuation lines get `rest` (same display width).
pub fn wrap(
    text: &str,
    width: u16,
    style: Style,
    first: &str,
    rest: &str,
    prefix_style: Style,
) -> Vec<Line<'static>> {
    let width = width.max(10) as usize;
    let pw = first.width().max(rest.width());
    let avail = width.saturating_sub(pw).max(4);
    let mut out = Vec::new();
    let mut is_first = true;
    for para in text.split('\n') {
        let mut rows = wrap_para(para, avail);
        if rows.is_empty() {
            rows.push(String::new());
        }
        for row in rows {
            let p = if is_first { first } else { rest };
            is_first = false;
            out.push(Line::from(vec![
                Span::styled(p.to_string(), prefix_style),
                Span::styled(row, style),
            ]));
        }
    }
    out
}

pub fn wrap_para(s: &str, avail: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0usize;
    for word in split_keep_spaces(s) {
        let w = word.width();
        if cur_w + w <= avail {
            cur.push_str(word);
            cur_w += w;
            continue;
        }
        if !cur.trim().is_empty() {
            rows.push(cur.trim_end().to_string());
        }
        cur = String::new();
        cur_w = 0;
        let word = if rows.is_empty() {
            word
        } else {
            word.trim_start()
        };
        // Hard-break words longer than a row.
        for ch in word.chars() {
            let cw = ch.width().unwrap_or(0);
            if cur_w + cw > avail {
                rows.push(std::mem::take(&mut cur));
                cur_w = 0;
            }
            cur.push(ch);
            cur_w += cw;
        }
    }
    if !cur.is_empty() || rows.is_empty() {
        rows.push(cur.trim_end().to_string());
    }
    rows
}

fn split_keep_spaces(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_space = false;
    for (i, ch) in s.char_indices() {
        let sp = ch == ' ';
        if i > start && sp != in_space && !in_space {
            out.push(&s[start..i]);
            start = i;
        }
        in_space = sp;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// Truncate to `max` display columns with an ellipsis.
pub fn ellipsize(s: &str, max: usize) -> String {
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_words_and_long_tokens() {
        let rows = wrap_para("the quick brown fox jumps", 10);
        assert_eq!(rows, vec!["the quick", "brown fox", "jumps"]);
        let rows = wrap_para("aaaaaaaaaaaaaaaaaaaaaaa", 10);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.width() <= 10));
    }

    #[test]
    fn wide_chars_respect_width() {
        for r in wrap_para("नेपाल 日本語テキストのテスト", 8) {
            assert!(r.width() <= 8, "{r}");
        }
        assert_eq!(ellipsize("hello world", 6), "hello…");
    }
}
