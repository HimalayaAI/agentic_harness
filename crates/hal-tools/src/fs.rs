//! File tools: read, write, edit, grep, glob.

use crate::{CallInfo, Tool, ToolCtx, ToolOutput, ToolSpec, cap_output, str_arg};
use async_trait::async_trait;
use hal_proto::{Effects, ToolDef};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

fn spec(
    name: &str,
    desc: &str,
    schema: Value,
    effects: Effects,
    parallel: bool,
    cap: usize,
) -> ToolSpec {
    ToolSpec {
        def: ToolDef {
            name: name.into(),
            description: desc.into(),
            input_schema: schema,
        },
        effects,
        parallel_safe: parallel,
        timeout: Duration::from_secs(30),
        max_result_tokens: cap,
    }
}

fn rel(ctx: &ToolCtx, p: &Path) -> String {
    p.strip_prefix(&ctx.workspace)
        .unwrap_or(p)
        .display()
        .to_string()
}

// ---------------------------------------------------------------- read_file

pub struct ReadFile(ToolSpec);

impl ReadFile {
    pub fn new() -> Self {
        Self(spec(
            "read_file",
            "Read a text file, with line numbers, or a PDF, where offset and limit count pages. Reads 400 lines from `offset` (1-based) by default; \
             use offset/limit to page through large files. Read a file before editing it: edits are \
             rejected for files you haven't read since they last changed.",
            json!({"type":"object","additionalProperties":false,"required":["path"],"properties":{
                "path":{"type":"string","description":"File path, relative to the workspace or absolute"},
                "offset":{"type":"integer","minimum":1,"description":"First line to read (1-based)"},
                "limit":{"type":"integer","minimum":1,"maximum":2000,"description":"Max lines (default 400)"}}}),
            Effects::Read,
            true,
            8_000,
        ))
    }
}

impl Default for ReadFile {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for ReadFile {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        let p = ctx.resolve(str_arg(input, "path").unwrap_or(""));
        CallInfo {
            summary: format!("read {}", rel(ctx, &p)),
            paths: vec![p],
            command: None,
            host: None,
        }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let path = ctx.resolve(str_arg(&input, "path").unwrap_or(""));
        let offset = input
            .get("offset")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let limit = input.get("limit").and_then(Value::as_u64).unwrap_or(400) as usize;
        if path.is_dir() {
            return ToolOutput::err(
                "IS_DIRECTORY",
                format!(
                    "{} is a directory; it contains: {}",
                    rel(ctx, &path),
                    list_dir(&path, 30)
                ),
                "read a file inside it, or use glob",
            );
        }
        let bytes = match tokio::fs::read(&path).await {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return ToolOutput::err(
                    "NOT_FOUND",
                    format!("{} does not exist", path.display()),
                    "use glob to find the right path",
                );
            }
            Err(e) => return ToolOutput::err("IO_ERROR", e.to_string(), ""),
        };
        if crate::pdf::is_pdf(&bytes) {
            let got = tokio::task::spawn_blocking(move || crate::pdf::pages(&bytes)).await;
            return match got.unwrap_or_else(|_| Err("the PDF reader failed".into())) {
                Err(e) => ToolOutput::err("PDF", e, "go on without it"),
                Ok(p) if offset > p.len() => {
                    ToolOutput::err("NO_PAGE", format!("it has {} pages", p.len()), "")
                }
                Ok(p) => {
                    let mut out = crate::pdf::paged(&p, offset, limit);
                    let last = (offset - 1).saturating_add(limit).min(p.len());
                    if offset > 1 || last < p.len() {
                        out.push_str(&format!(
                            "[showing pages {offset}-{last} of {}; use offset/limit for more]\n",
                            p.len()
                        ));
                    }
                    ToolOutput::ok(cap_output(&out, self.0.max_result_tokens, ctx, "read"))
                }
            };
        }
        if bytes.iter().take(8000).any(|&b| b == 0) {
            return ToolOutput::err(
                "BINARY_FILE",
                format!("{} looks binary ({} bytes)", path.display(), bytes.len()),
                "inspect it with bash (file, xxd | head)",
            );
        }
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        let start = (offset - 1).min(total);
        let end = (start + limit).min(total);
        let mut out = String::new();
        for (i, l) in lines[start..end].iter().enumerate() {
            let l = if l.len() > 2000 {
                &l[..l.floor_char_boundary(2000)]
            } else {
                l
            };
            out.push_str(&format!("{:>6}\t{}\n", start + i + 1, l));
        }
        if start == 0 && end == total {
            ctx.note_seen(&path);
        } else {
            // A partial read still counts for edit freshness: the model chose the range.
            ctx.note_seen(&path);
            out.push_str(&format!(
                "[showing lines {}-{} of {total}; use offset/limit for more]\n",
                start + 1,
                end
            ));
        }
        if total == 0 {
            out = "[empty file]\n".into();
        }
        ToolOutput::ok(cap_output(&out, self.0.max_result_tokens, ctx, "read"))
    }
}

// --------------------------------------------------------------- write_file

pub struct WriteFile(ToolSpec);

impl WriteFile {
    pub fn new() -> Self {
        Self(spec(
            "write_file",
            "Create a new file, or fully replace a file you have already read. Prefer edit_file for \
             changes to existing files. Parent directories are created as needed.",
            json!({"type":"object","additionalProperties":false,"required":["path","content"],"properties":{
                "path":{"type":"string"},
                "content":{"type":"string","description":"Complete file contents"}}}),
            Effects::Write,
            false,
            500,
        ))
    }
}

impl Default for WriteFile {
    fn default() -> Self {
        Self::new()
    }
}

/// Freshness check shared by write and edit.
fn check_fresh(ctx: &ToolCtx, path: &Path) -> Result<(), ToolOutput> {
    let Ok(mtime) = std::fs::metadata(path).and_then(|m| m.modified()) else {
        return Ok(());
    };
    let seen = ctx.read_state.lock().unwrap().get(path).copied();
    match seen {
        None => Err(not_read(ctx, path)),
        Some(seen) if seen != mtime => Err(ToolOutput::err(
            "STALE",
            format!("{} changed since you last read it", path.display()),
            "read_file it again, then reapply your change",
        )),
        _ => Ok(()),
    }
}

/// Small text files that read_file would show without a prompt (inside the
/// workspace, not a secrets file) come back inline and count as read, so the
/// retry needs no extra read_file round trip.
const INLINE_MAX_BYTES: u64 = 32 * 1024;
const INLINE_MAX_LINES: usize = 400;

fn not_read(ctx: &ToolCtx, path: &Path) -> ToolOutput {
    let shown = rel(ctx, path);
    let inline = ctx.in_workspace(path)
        && !hal_policy::is_sensitive_file(path)
        && std::fs::metadata(path).is_ok_and(|m| m.len() <= INLINE_MAX_BYTES);
    if inline
        && let Ok(text) = std::fs::read_to_string(path)
        && text.lines().count() <= INLINE_MAX_LINES
    {
        ctx.note_seen(path);
        let mut out = format!(
            "NOT_READ: {shown} had not been read, so nothing was changed. Its current contents are \
             below and it now counts as read: retry the change using this exact text.\n"
        );
        for (i, l) in text.lines().enumerate() {
            out.push_str(&format!("{:>6}\t{}\n", i + 1, l));
        }
        return ToolOutput {
            text: out,
            is_error: true,
        };
    }
    ToolOutput::err(
        "NOT_READ",
        format!("{} exists but you haven't read it", path.display()),
        "read_file it first, then retry",
    )
}

/// Count `\n` escape sequences in text that has no real line breaks:
/// (all, structural). Structural ones are followed by indentation or another
/// `\n`, which real code almost never has inside a one-line string literal.
fn escaped_newlines(s: &str) -> (usize, usize) {
    if s.contains('\n') {
        return (0, 0);
    }
    let b = s.as_bytes();
    let (mut all, mut structural) = (0, 0);
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        if b[i + 1] == b'n' {
            all += 1;
            let rest = &b[i + 2..];
            if rest.starts_with(b" ") || rest.starts_with(b"\t") || rest.starts_with(b"\\n") {
                structural += 1;
            }
        }
        i += 2; // skip the escaped char, so `\\n` is not counted
    }
    (all, structural)
}

/// Local models sometimes JSON-encode a string twice, so a multi-line edit
/// arrives as one line full of literal `\n`. Conservative: needs indentation
/// after a `\n`, or several of them.
fn looks_double_escaped(s: &str) -> bool {
    let (all, structural) = escaped_newlines(s);
    structural >= 1 || all >= 3
}

/// Undo one layer of JSON string escaping; unknown escapes are kept as-is.
fn unescape_once(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mapped = match it.peek() {
            Some('n') => '\n',
            Some('t') => '\t',
            Some('r') => '\r',
            Some('"') => '"',
            Some('\\') => '\\',
            _ => {
                out.push('\\');
                continue;
            }
        };
        out.push(mapped);
        it.next();
    }
    out
}

const ESCAPE_NOTE: &str = "\nnote: it arrived double-escaped (literal \\n instead of line breaks) and HAL decoded it. \
     Put real line breaks in tool-call strings.";

/// Data files legitimately hold escaped strings on one line.
fn escape_repair_applies(path: &Path) -> bool {
    !matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("json" | "jsonl" | "ndjson" | "csv" | "tsv")
    )
}

#[async_trait]
impl Tool for WriteFile {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        let p = ctx.resolve(str_arg(input, "path").unwrap_or(""));
        let verb = if p.exists() { "overwrite" } else { "create" };
        CallInfo {
            summary: format!("{verb} {}", rel(ctx, &p)),
            paths: vec![p],
            command: None,
            host: None,
        }
    }
    fn precheck(&self, input: &Value, ctx: &ToolCtx) -> Option<ToolOutput> {
        check_fresh(ctx, &ctx.resolve(str_arg(input, "path").unwrap_or(""))).err()
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let path = ctx.resolve(str_arg(&input, "path").unwrap_or(""));
        let raw = str_arg(&input, "content").unwrap_or("");
        if let Err(e) = check_fresh(ctx, &path) {
            return e;
        }
        let existed = path.exists();
        // A whole file on one line with literal \n: decode, unless the file
        // already looks like that (then it's what the author meant).
        let repaired = escape_repair_applies(&path)
            && escaped_newlines(raw).0 >= 2
            && looks_double_escaped(raw)
            && !std::fs::read_to_string(&path).is_ok_and(|t| escaped_newlines(&t).0 > 0);
        let decoded;
        let content = if repaired {
            decoded = unescape_once(raw);
            decoded.as_str()
        } else {
            raw
        };
        if let Some(parent) = path.parent()
            && let Err(e) = tokio::fs::create_dir_all(parent).await
        {
            return ToolOutput::err("IO_ERROR", e.to_string(), "");
        }
        if let Err(e) = tokio::fs::write(&path, content).await {
            return ToolOutput::err("IO_ERROR", e.to_string(), "");
        }
        ctx.note_seen(&path);
        let n = content.lines().count();
        ToolOutput::ok(format!(
            "{} {} ({n} lines){}",
            if existed { "overwrote" } else { "created" },
            rel(ctx, &path),
            if repaired { ESCAPE_NOTE } else { "" }
        ))
    }
}

// ---------------------------------------------------------------- edit_file

pub struct EditFile(ToolSpec);

impl EditFile {
    pub fn new() -> Self {
        Self(spec(
            "edit_file",
            "Replace an exact string in a file you have read. `old_string` must match exactly once \
             (including whitespace and indentation) unless replace_all is true; include enough \
             surrounding lines to make it unique. Do not include read_file line-number prefixes.",
            json!({"type":"object","additionalProperties":false,"required":["path","old_string","new_string"],"properties":{
                "path":{"type":"string"},
                "old_string":{"type":"string","minLength":1},
                "new_string":{"type":"string"},
                "replace_all":{"type":"boolean","description":"Replace every occurrence (default false)"}}}),
            Effects::Write,
            false,
            500,
        ))
    }
}

impl Default for EditFile {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for EditFile {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        let p = ctx.resolve(str_arg(input, "path").unwrap_or(""));
        CallInfo {
            summary: format!("edit {}", rel(ctx, &p)),
            paths: vec![p],
            command: None,
            host: None,
        }
    }
    fn precheck(&self, input: &Value, ctx: &ToolCtx) -> Option<ToolOutput> {
        let path = ctx.resolve(str_arg(input, "path").unwrap_or(""));
        if !path.exists() {
            return Some(ToolOutput::err(
                "NOT_FOUND",
                format!("{} does not exist", path.display()),
                "use write_file to create it",
            ));
        }
        check_fresh(ctx, &path).err()
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let path = ctx.resolve(str_arg(&input, "path").unwrap_or(""));
        let old = str_arg(&input, "old_string").unwrap_or("");
        let new = str_arg(&input, "new_string").unwrap_or("");
        let all = input
            .get("replace_all")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !path.exists() {
            return ToolOutput::err(
                "NOT_FOUND",
                format!("{} does not exist", path.display()),
                "use write_file to create it",
            );
        }
        if let Err(e) = check_fresh(ctx, &path) {
            return e;
        }
        let text = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) => return ToolOutput::err("IO_ERROR", e.to_string(), ""),
        };
        // Double-escape repair, using the file as the oracle: old_string is
        // decoded only if that is what makes it match; new_string only if
        // the file itself has no literal `\n` sequences (otherwise the
        // literal form may be intended).
        let mut repaired = false;
        let (mut old, mut new) = (old.to_string(), new.to_string());
        if escape_repair_applies(&path) {
            if !text.contains(&old) && looks_double_escaped(&old) {
                let d = unescape_once(&old);
                if text.contains(&d) {
                    old = d;
                    repaired = true;
                }
            }
            let file_has_literal = text.lines().any(|l| escaped_newlines(l).0 > 0);
            if looks_double_escaped(&new) && !file_has_literal {
                new = unescape_once(&new);
                repaired = true;
            }
        }
        let (old, new) = (old.as_str(), new.as_str());
        if old == new {
            return ToolOutput::err(
                "NO_CHANGE",
                "old_string and new_string are identical",
                "if a previous edit already applied, read_file to check the current text",
            );
        }
        let count = text.matches(old).count();
        let updated = match (count, all) {
            (0, _) => {
                return ToolOutput::err(
                    "NO_MATCH",
                    format!("old_string not found in {}", rel(ctx, &path)),
                    "read_file the region again and copy the text exactly, without line-number prefixes",
                );
            }
            (n, false) if n > 1 => {
                return ToolOutput::err(
                    "AMBIGUOUS",
                    format!("old_string matches {n} places"),
                    "add surrounding lines to make it unique, or set replace_all",
                );
            }
            (_, true) => text.replace(old, new),
            _ => text.replacen(old, new, 1),
        };
        if let Err(e) = tokio::fs::write(&path, &updated).await {
            return ToolOutput::err("IO_ERROR", e.to_string(), "");
        }
        ctx.note_seen(&path);
        ToolOutput::ok(format!(
            "edited {} ({count} replacement{}){}",
            rel(ctx, &path),
            if count == 1 { "" } else { "s" },
            if repaired { ESCAPE_NOTE } else { "" }
        ))
    }
}

// --------------------------------------------------------------------- grep

pub struct Grep(ToolSpec);

impl Grep {
    pub fn new() -> Self {
        Self(spec(
            "grep",
            "If you have bash, prefer `rg` or `grep -rn` there: it combines with pipes and other steps. \
             Search file contents with a regex (Rust regex syntax), respecting .gitignore. Returns \
             path:line: text, up to 50 matches by default. Narrow with `path` or `glob` when results \
             are truncated.",
            json!({"type":"object","additionalProperties":false,"required":["pattern"],"properties":{
                "pattern":{"type":"string"},
                "path":{"type":"string","description":"Directory or file to search (default: workspace)"},
                "glob":{"type":"string","description":"Only files matching this glob, e.g. *.rs"},
                "case_insensitive":{"type":"boolean"},
                "max_results":{"type":"integer","minimum":1,"maximum":500}}}),
            Effects::Read,
            true,
            4_000,
        ))
    }
}

impl Default for Grep {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for Grep {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        let p = ctx.resolve(str_arg(input, "path").unwrap_or("."));
        CallInfo {
            summary: format!(
                "grep '{}' in {}",
                str_arg(input, "pattern").unwrap_or(""),
                rel(ctx, &p)
            ),
            paths: vec![p],
            command: None,
            host: None,
        }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let pattern = str_arg(&input, "pattern").unwrap_or("").to_owned();
        let ci = input
            .get("case_insensitive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let re = match regex::RegexBuilder::new(&pattern)
            .case_insensitive(ci)
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                return ToolOutput::err(
                    "INVALID_ARGS",
                    format!("bad regex: {e}"),
                    "escape special characters like ( [ .",
                );
            }
        };
        let root = ctx.resolve(str_arg(&input, "path").unwrap_or("."));
        if let Some(e) = missing_root(ctx, &input, &root) {
            return e;
        }
        let glob = str_arg(&input, "glob").map(str::to_owned);
        let max = input
            .get("max_results")
            .and_then(Value::as_u64)
            .unwrap_or(50) as usize;
        let ws = ctx.workspace.clone();
        let res = tokio::task::spawn_blocking(move || {
            grep_blocking(&root, &ws, &re, glob.as_deref(), max)
        })
        .await;
        match res {
            Ok(Ok(s)) => ToolOutput::ok(cap_output(&s, self.0.max_result_tokens, ctx, "grep")),
            Ok(Err(e)) => ToolOutput::err("INVALID_ARGS", e, ""),
            Err(e) => ToolOutput::err("IO_ERROR", e.to_string(), ""),
        }
    }
}

fn walker(root: &Path, glob: Option<&str>) -> Result<ignore::Walk, String> {
    let mut b = ignore::WalkBuilder::new(root);
    b.hidden(false)
        .git_ignore(true)
        .require_git(false)
        .filter_entry(|e| e.file_name() != ".git");
    if let Some(g) = glob {
        let mut ob = ignore::overrides::OverrideBuilder::new(root);
        ob.add(g).map_err(|e| format!("bad glob: {e}"))?;
        b.overrides(ob.build().map_err(|e| e.to_string())?);
    }
    Ok(b.build())
}

/// The files a search looks at: what git ignores is left out.
pub fn files(root: &Path) -> impl Iterator<Item = std::path::PathBuf> {
    walker(root, None)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
}

fn grep_blocking(
    root: &Path,
    ws: &Path,
    re: &regex::Regex,
    glob: Option<&str>,
    max: usize,
) -> Result<String, String> {
    let mut out = Vec::new();
    let mut total = 0usize;
    let mut files = 0usize;
    for entry in walker(root, glob)?.flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        if bytes.iter().take(8000).any(|&b| b == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut hit = false;
        for (i, line) in text.lines().enumerate() {
            if re.is_match(line) {
                total += 1;
                hit = true;
                if out.len() < max {
                    let l = line.trim();
                    let l = if l.len() > 200 {
                        format!("{}…", &l[..l.floor_char_boundary(200)])
                    } else {
                        l.to_owned()
                    };
                    let p = entry.path().strip_prefix(ws).unwrap_or(entry.path());
                    out.push(format!("{}:{}: {}", p.display(), i + 1, l));
                }
            }
        }
        files += hit as usize;
    }
    if total == 0 {
        return Ok("no matches".into());
    }
    let mut s = out.join("\n");
    if total > out.len() {
        s.push_str(&format!(
            "\n[showing {} of {total} matches in {files} files; narrow with path/glob]",
            out.len()
        ));
    }
    Ok(s)
}

// --------------------------------------------------------------------- glob

pub struct Glob(ToolSpec);

impl Glob {
    pub fn new() -> Self {
        Self(spec(
            "glob",
            "If you have bash, prefer `find`, `ls` or `git ls-files` there. Find files by glob pattern (e.g. **/*.rs, src/**/mod.rs), respecting .gitignore. \
             Newest first, up to 200 paths.",
            json!({"type":"object","additionalProperties":false,"required":["pattern"],"properties":{
                "pattern":{"type":"string"},
                "path":{"type":"string","description":"Directory to search (default: workspace)"}}}),
            Effects::Read,
            true,
            4_000,
        ))
    }
}

impl Default for Glob {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for Glob {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn describe(&self, input: &Value, ctx: &ToolCtx) -> CallInfo {
        let p = ctx.resolve(str_arg(input, "path").unwrap_or("."));
        CallInfo {
            summary: format!("glob {}", str_arg(input, "pattern").unwrap_or("")),
            paths: vec![p],
            command: None,
            host: None,
        }
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let raw = str_arg(&input, "pattern").unwrap_or("").trim().to_owned();
        // Models often pass "a/*.yml, b/*.json": treat commas as alternatives.
        let pattern = if raw.contains(',') && !raw.contains('{') {
            format!(
                "{{{}}}",
                raw.split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        } else {
            raw.clone()
        };
        let root = ctx.resolve(str_arg(&input, "path").unwrap_or("."));
        if let Some(e) = missing_root(ctx, &input, &root) {
            return e;
        }
        let hint_root = root.clone();
        let matcher = match globset::GlobBuilder::new(&pattern)
            .literal_separator(true)
            .build()
        {
            Ok(g) => g.compile_matcher(),
            Err(e) => return ToolOutput::err("INVALID_ARGS", format!("bad glob: {e}"), ""),
        };
        let ws = ctx.workspace.clone();
        let res = tokio::task::spawn_blocking(move || {
            let mut hits: Vec<(std::time::SystemTime, String)> = Vec::new();
            for e in walker(&root, None).map_err(|e| e.to_string())?.flatten() {
                if !e.file_type().is_some_and(|t| t.is_file()) {
                    continue;
                }
                let relp = e.path().strip_prefix(&root).unwrap_or(e.path());
                if matcher.is_match(relp) {
                    let m = e
                        .metadata()
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    hits.push((
                        m,
                        e.path()
                            .strip_prefix(&ws)
                            .unwrap_or(e.path())
                            .display()
                            .to_string(),
                    ));
                }
            }
            hits.sort_by_key(|h| std::cmp::Reverse(h.0));
            let total = hits.len();
            let mut s: Vec<String> = hits.into_iter().take(200).map(|h| h.1).collect();
            if total > 200 {
                s.push(format!("[showing 200 of {total}; narrow the pattern]"));
            }
            Ok::<_, String>(if s.is_empty() {
                no_match_hint(&hint_root, &ws, &raw)
            } else {
                s.join("\n")
            })
        })
        .await;
        match res {
            Ok(Ok(s)) => ToolOutput::ok(cap_output(&s, self.0.max_result_tokens, ctx, "glob")),
            Ok(Err(e)) => ToolOutput::err("INVALID_ARGS", e, ""),
            Err(e) => ToolOutput::err("IO_ERROR", e.to_string(), ""),
        }
    }
}

/// A search `path` that doesn't exist: say so, and show what does, instead
/// of reporting "no matches" from an empty walk.
fn missing_root(ctx: &ToolCtx, input: &Value, root: &Path) -> Option<ToolOutput> {
    if root.exists() {
        return None;
    }
    let given = str_arg(input, "path").unwrap_or(".");
    Some(ToolOutput::err(
        "NOT_FOUND",
        format!(
            "search path '{given}' does not exist (resolved to {})",
            root.display()
        ),
        format!(
            "paths are relative to the workspace root; omit `path` to search all of it. \
             The workspace root contains: {}",
            list_dir(&ctx.workspace, 30)
        ),
    ))
}

fn list_dir(p: &Path, max: usize) -> String {
    let mut names: Vec<String> = std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .map(|e| {
                    let n = e.file_name().to_string_lossy().to_string();
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        format!("{n}/")
                    } else {
                        n
                    }
                })
                .filter(|n| n != ".git/")
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let more = names.len().saturating_sub(max);
    names.truncate(max);
    let mut s = names.join("  ");
    if more > 0 {
        s.push_str(&format!("  (+{more} more)"));
    }
    if s.is_empty() { "(empty)".into() } else { s }
}

/// Explain an empty glob: `*` doesn't cross directories, and show what the
/// deepest existing directory in the pattern actually contains.
fn no_match_hint(root: &Path, ws: &Path, pattern: &str) -> String {
    let literal: Vec<&str> = pattern
        .split('/')
        .take_while(|seg| !seg.contains(['*', '?', '[', '{', ',']))
        .collect();
    let mut dir = root.to_path_buf();
    for seg in &literal {
        let next = dir.join(seg);
        if next.is_dir() {
            dir = next;
        } else {
            break;
        }
    }
    let show = |p: &Path, base: &Path| {
        let s = p
            .strip_prefix(base)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| p.display().to_string());
        if s.is_empty() { ".".to_string() } else { s }
    };
    // Directory names are shown relative to the workspace; the example
    // pattern stays relative to the search path, since that is how it's matched.
    let mut s = format!(
        "no files matched '{pattern}'.\n{}/ contains: {}",
        show(&dir, ws),
        list_dir(&dir, 30)
    );
    if root != ws {
        s.push_str(&format!(
            "\nnote: the pattern is matched relative to path '{}'",
            show(root, ws)
        ));
        let base = root.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if literal.first().is_some_and(|f| *f == base) {
            s.push_str(&format!(
                ", so it should not start with '{base}/'. Drop that prefix, or omit `path`."
            ));
        }
    }
    if !pattern.contains("**") {
        s.push_str(&format!(
            "\nhint: '*' does not match across '/'. To search subdirectories use '**', e.g. '{}/**'",
            show(&dir, root)
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_ctx;

    #[tokio::test]
    async fn edit_requires_fresh_read_and_unique_match() {
        let (_d, ctx) = test_ctx();
        std::fs::write(ctx.workspace.join("a.txt"), "x = 1\ny = 1\n").unwrap();
        let e = EditFile::new();
        let r = e
            .run(
                json!({"path":"a.txt","old_string":"1","new_string":"2"}),
                &ctx,
            )
            .await;
        assert!(r.is_error && r.text.starts_with("NOT_READ"), "{}", r.text);
        ReadFile::new().run(json!({"path":"a.txt"}), &ctx).await;
        let r = e
            .run(
                json!({"path":"a.txt","old_string":"1","new_string":"2"}),
                &ctx,
            )
            .await;
        assert!(r.text.starts_with("AMBIGUOUS"), "{}", r.text);
        let r = e
            .run(
                json!({"path":"a.txt","old_string":"y = 1","new_string":"y = 2"}),
                &ctx,
            )
            .await;
        assert!(!r.is_error, "{}", r.text);
        assert_eq!(
            std::fs::read_to_string(ctx.workspace.join("a.txt")).unwrap(),
            "x = 1\ny = 2\n"
        );
        // External change makes the read stale.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(ctx.workspace.join("a.txt"), "changed\n").unwrap();
        let r = e
            .run(
                json!({"path":"a.txt","old_string":"changed","new_string":"z"}),
                &ctx,
            )
            .await;
        assert!(r.text.starts_with("STALE"), "{}", r.text);
    }

    #[tokio::test]
    async fn write_creates_but_wont_clobber_unread() {
        let (_d, ctx) = test_ctx();
        let w = WriteFile::new();
        let r = w
            .run(
                json!({"path":"src/new.rs","content":"fn main() {}\n"}),
                &ctx,
            )
            .await;
        assert!(!r.is_error && r.text.starts_with("created"), "{}", r.text);
        std::fs::write(ctx.workspace.join("other.rs"), "keep").unwrap();
        let r = w
            .run(json!({"path":"other.rs","content":"oops"}), &ctx)
            .await;
        assert!(r.text.starts_with("NOT_READ"));
    }

    #[tokio::test]
    async fn read_pages_and_grep_glob_find() {
        let (_d, ctx) = test_ctx();
        let body: String = (1..=1000).map(|i| format!("row {i}\n")).collect();
        std::fs::create_dir_all(ctx.workspace.join("d")).unwrap();
        std::fs::write(ctx.workspace.join("d/big.txt"), &body).unwrap();
        std::fs::write(ctx.workspace.join(".gitignore"), "ignored/\n").unwrap();
        std::fs::create_dir_all(ctx.workspace.join("ignored")).unwrap();
        std::fs::write(ctx.workspace.join("ignored/x.txt"), "row 77\n").unwrap();
        let r = ReadFile::new()
            .run(json!({"path":"d/big.txt","offset":500,"limit":2}), &ctx)
            .await;
        assert!(
            r.text.contains("   500\trow 500") && r.text.contains("lines 500-501 of 1000"),
            "{}",
            r.text
        );
        let g = Grep::new().run(json!({"pattern":"^row 77$"}), &ctx).await;
        assert_eq!(g.text, "d/big.txt:77: row 77");
        let gl = Glob::new().run(json!({"pattern":"**/*.txt"}), &ctx).await;
        assert_eq!(gl.text, "d/big.txt");
        let miss = Glob::new()
            .run(json!({"pattern":"d/*.yml, d/*.json"}), &ctx)
            .await;
        assert!(
            miss.text.contains("d/ contains: big.txt") && miss.text.contains("'**'"),
            "{}",
            miss.text
        );
        let dir = ReadFile::new().run(json!({"path":"d"}), &ctx).await;
        assert!(dir.is_error && dir.text.contains("big.txt"), "{}", dir.text);
    }

    #[test]
    fn double_escape_detection_is_conservative() {
        // The failure seen from qwen3:8b on the median eval.
        let bad = r"    if len(s) % 2 == 0:\n        return (s[mid-1] + s[mid]) / 2\n    else:\n        return s[mid]";
        assert!(looks_double_escaped(bad));
        assert_eq!(
            unescape_once(bad),
            "    if len(s) % 2 == 0:\n        return (s[mid-1] + s[mid]) / 2\n    else:\n        return s[mid]"
        );
        // Legit one-line code with an escape inside a string literal.
        assert!(!looks_double_escaped(r#"print("a\nb")"#));
        assert!(!looks_double_escaped(r#"sep = "\n""#));
        // An escaped backslash before n is not a newline escape.
        assert!(!looks_double_escaped(r"path = 'C:\\new\\  x'"));
        // Real newlines present: never touched.
        assert!(!looks_double_escaped("a\n    b\\n    c"));
        // Fully double-encoded: quotes and backslashes come back too.
        assert_eq!(
            unescape_once(r#"x = \"a\\nb\"\n    y"#),
            "x = \"a\\nb\"\n    y"
        );
    }

    #[tokio::test]
    async fn edit_repairs_double_escaped_new_string() {
        let (_d, ctx) = test_ctx();
        let f = ctx.workspace.join("stats.py");
        std::fs::write(&f, "def median(xs):\n    s = sorted(xs)\n    return s[0]\n").unwrap();
        ReadFile::new().run(json!({"path":"stats.py"}), &ctx).await;
        let r = EditFile::new()
            .run(
                json!({"path":"stats.py","old_string":"    return s[0]",
                       "new_string":r"    if s:\n        return s[0]\n    return None"}),
                &ctx,
            )
            .await;
        assert!(
            !r.is_error && r.text.contains("double-escaped"),
            "{}",
            r.text
        );
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "def median(xs):\n    s = sorted(xs)\n    if s:\n        return s[0]\n    return None\n"
        );
    }

    #[tokio::test]
    async fn edit_keeps_literal_escapes_when_file_uses_them() {
        let (_d, ctx) = test_ctx();
        let f = ctx.workspace.join("gen.py");
        std::fs::write(&f, "TPL = \"def f():\\n    pass\"\nX = 1\n").unwrap();
        ReadFile::new().run(json!({"path":"gen.py"}), &ctx).await;
        let r = EditFile::new()
            .run(
                json!({"path":"gen.py","old_string":"X = 1",
                       "new_string":r#"Y = "def g():\n    pass""#}),
                &ctx,
            )
            .await;
        assert!(
            !r.is_error && !r.text.contains("double-escaped"),
            "{}",
            r.text
        );
        assert!(
            std::fs::read_to_string(&f)
                .unwrap()
                .contains(r#"Y = "def g():\n    pass""#)
        );
    }

    #[tokio::test]
    async fn edit_decodes_old_string_only_when_that_makes_it_match() {
        let (_d, ctx) = test_ctx();
        let f = ctx.workspace.join("a.py");
        std::fs::write(&f, "if x:\n    y()\n").unwrap();
        ReadFile::new().run(json!({"path":"a.py"}), &ctx).await;
        let r = EditFile::new()
            .run(
                json!({"path":"a.py","old_string":r"if x:\n    y()","new_string":"if x:\n    z()"}),
                &ctx,
            )
            .await;
        assert!(!r.is_error, "{}", r.text);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "if x:\n    z()\n");
    }

    #[tokio::test]
    async fn write_repairs_one_line_files_but_not_json() {
        let (_d, ctx) = test_ctx();
        let w = WriteFile::new();
        let r = w
            .run(
                json!({"path":"t.py","content":r"import os\ndef f():\n    return 1\n"}),
                &ctx,
            )
            .await;
        assert!(r.text.contains("double-escaped"), "{}", r.text);
        assert_eq!(
            std::fs::read_to_string(ctx.workspace.join("t.py")).unwrap(),
            "import os\ndef f():\n    return 1\n"
        );
        let j = r#"{"code": "def f():\n    return 1\n"}"#;
        let r = w.run(json!({"path":"d.json","content":j}), &ctx).await;
        assert!(!r.text.contains("double-escaped"), "{}", r.text);
        assert_eq!(
            std::fs::read_to_string(ctx.workspace.join("d.json")).unwrap(),
            j
        );
    }

    #[tokio::test]
    async fn not_read_inlines_small_files_and_counts_as_read() {
        let (_d, ctx) = test_ctx();
        std::fs::write(ctx.workspace.join("cart.py"), "from p import calc\n").unwrap();
        let e = EditFile::new();
        let input = json!({"path":"cart.py","old_string":"calc","new_string":"compute"});
        let r = e.precheck(&input, &ctx).expect("must fail before a read");
        assert!(
            r.text.starts_with("NOT_READ") && r.text.contains("     1\tfrom p import calc"),
            "{}",
            r.text
        );
        assert!(e.precheck(&input, &ctx).is_none(), "now counts as read");
        assert!(!e.run(input, &ctx).await.is_error);

        // Secrets files are never inlined.
        std::fs::write(ctx.workspace.join(".env"), "TOKEN=hunter2\n").unwrap();
        let r = e
            .precheck(
                &json!({"path":".env","old_string":"a","new_string":"b"}),
                &ctx,
            )
            .unwrap();
        assert!(!r.text.contains("hunter2"), "{}", r.text);
    }

    #[tokio::test]
    async fn search_in_missing_path_says_so() {
        let (_d, ctx) = test_ctx();
        std::fs::create_dir_all(ctx.workspace.join("services")).unwrap();
        std::fs::write(ctx.workspace.join("services/billing.yml"), "port: 1\n").unwrap();
        let r = Glob::new()
            .run(json!({"pattern":"services/*.yml","path":"workspace"}), &ctx)
            .await;
        assert!(r.is_error && r.text.starts_with("NOT_FOUND"), "{}", r.text);
        assert!(
            r.text.contains("services"),
            "lists the real root: {}",
            r.text
        );
        let r = Grep::new()
            .run(json!({"pattern":"port","path":"nope"}), &ctx)
            .await;
        assert!(r.text.starts_with("NOT_FOUND"), "{}", r.text);
    }

    #[tokio::test]
    async fn glob_hint_names_dirs_relative_to_workspace() {
        let (_d, ctx) = test_ctx();
        std::fs::create_dir_all(ctx.workspace.join("services/billing")).unwrap();
        std::fs::write(ctx.workspace.join("services/billing/app.yml"), "port: 1\n").unwrap();
        let r = Glob::new()
            .run(
                json!({"pattern":"services/billing/**/*config.*","path":"services"}),
                &ctx,
            )
            .await;
        assert!(
            r.text.contains("services/ contains: billing/"),
            "{}",
            r.text
        );
        assert!(
            r.text.contains("should not start with 'services/'"),
            "{}",
            r.text
        );
    }
}
