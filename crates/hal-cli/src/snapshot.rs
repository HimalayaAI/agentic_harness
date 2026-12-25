//! The workspace's files at one moment, kept outside the repo, for test
//! cases made from real work (`capture.rs`).
//!
//! Git does the work, but nothing of the user's changes: a copy of the
//! index and an object folder of our own take every write, with the repo's
//! objects as a read-only source. No hooks and no filters run, files with
//! secrets are left out, and so are symlinks (they could lead out of the
//! repo).

use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Beyond these a snapshot would be slow, so there is none.
const MAX_FILES: usize = 20_000;
const MAX_NEW: usize = 1_000;
const MAX_NEW_BYTES: u64 = 16 << 20;
/// Largest set of files worth copying into a case.
const MAX_CASE_BYTES: u64 = 64 << 20;

/// A folder that is deleted with its last user.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(parent: &Path) -> Result<Self> {
        let p = parent.join(uuid::Uuid::new_v4().simple().to_string());
        std::fs::create_dir_all(&p)?;
        Ok(Self(p))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Where snapshots of one workspace go.
#[derive(Clone)]
pub struct Store {
    top: PathBuf,
    /// The workspace inside the repo: empty, or `sub/dir/`.
    prefix: String,
    index: PathBuf,
    objects: PathBuf,
    dir: PathBuf,
    /// The object name git uses for "nothing".
    zero: String,
    /// Turns off every configured filter.
    env: Vec<(String, String)>,
}

/// Git's names for the files of a snapshot.
pub type Tree = String;

/// One file: its mode and object.
pub type Files = BTreeMap<String, (String, String)>;

fn base(dir: &Path) -> Command {
    let mut c = Command::new("git");
    // HAL may itself have been started from a hook.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("GIT_") {
            c.env_remove(k);
        }
    }
    c.args([
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "core.fsync=none",
        "-c",
        "core.looseCompression=0",
    ])
    .env("GIT_OPTIONAL_LOCKS", "0")
    .env("GIT_NO_LAZY_FETCH", "1")
    .env("GIT_LITERAL_PATHSPECS", "1")
    .env("LC_ALL", "C")
    .current_dir(dir)
    .stdin(Stdio::null())
    .stderr(Stdio::null());
    c
}

fn run(c: &mut Command, input: Option<&[u8]>) -> Result<Vec<u8>> {
    c.stdout(Stdio::piped());
    if input.is_some() {
        c.stdin(Stdio::piped());
    }
    let mut child = c.spawn().context("running git")?;
    let feed = input.map(|i| {
        let (mut to, i) = (child.stdin.take().unwrap(), i.to_vec());
        std::thread::spawn(move || to.write_all(&i))
    });
    let mut out = vec![];
    child.stdout.take().unwrap().read_to_end(&mut out)?;
    if let Some(f) = feed {
        let _ = f.join();
    }
    if !child.wait()?.success() {
        bail!("git failed");
    }
    Ok(out)
}

fn text(v: Vec<u8>) -> String {
    String::from_utf8_lossy(&v).trim_end_matches('\n').into()
}

/// NUL-separated names. One that isn't UTF-8 can't be handled safely.
fn names(v: Vec<u8>) -> Result<Vec<String>> {
    Ok(String::from_utf8(v)
        .context("a file name isn't UTF-8")?
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect())
}

impl Store {
    /// None when `ws` isn't in a git repo this can work with. `dir` gets the
    /// objects.
    pub fn open(ws: &Path, dir: &Path) -> Result<Self> {
        let q = run(
            base(ws).args([
                "rev-parse",
                "--path-format=absolute",
                "--show-object-format",
                "--show-toplevel",
                "--git-path",
                "index",
                "--git-path",
                "objects",
            ]),
            None,
        )?;
        let q = text(q);
        let [format, top, index, objects] = q.lines().collect::<Vec<_>>()[..] else {
            bail!("not a work tree");
        };
        // A `:` would split the list of object folders.
        if objects.contains([':', '"']) {
            bail!("the repo's path has a colon");
        }
        let top = PathBuf::from(top);
        let sub = ws.canonicalize()?;
        let sub = sub.strip_prefix(top.canonicalize()?)?;
        let prefix = if sub.as_os_str().is_empty() {
            String::new()
        } else {
            format!("{}/", sub.to_str().context("a name isn't UTF-8")?)
        };
        // Filters are programs named in git's config. Empty ones don't run.
        let keys = run(
            base(ws).args(["config", "-z", "--name-only", "--get-regexp", r"^filter\."]),
            None,
        )
        .unwrap_or_default();
        let mut off = vec![];
        for k in names(keys)? {
            if let Some((f, _)) = k.rsplit_once('.') {
                for (x, v) in [
                    ("clean", ""),
                    ("smudge", ""),
                    ("process", ""),
                    ("required", "false"),
                ] {
                    off.push((format!("{f}.{x}"), v.to_string()));
                }
            }
        }
        off.sort();
        off.dedup();
        let mut env = vec![("GIT_CONFIG_COUNT".to_string(), off.len().to_string())];
        for (i, (k, v)) in off.into_iter().enumerate() {
            env.push((format!("GIT_CONFIG_KEY_{i}"), k));
            env.push((format!("GIT_CONFIG_VALUE_{i}"), v));
        }
        std::fs::create_dir_all(dir.join("objects"))?;
        Ok(Self {
            top,
            prefix,
            index: index.into(),
            objects: objects.into(),
            dir: dir.into(),
            zero: "0".repeat(if format == "sha256" { 64 } else { 40 }),
            env,
        })
    }

    fn git(&self, index: &Path) -> Command {
        let mut c = base(&self.top);
        c.env("GIT_INDEX_FILE", index)
            .env("GIT_OBJECT_DIRECTORY", self.dir.join("objects"))
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &self.objects)
            .envs(self.env.iter().map(|(k, v)| (k, v)));
        c
    }

    /// The files as they are now: committed or not, new ones too, without
    /// what git ignores and what `secret` names (given absolute paths).
    pub fn take(&self, secret: &dyn Fn(&Path) -> bool) -> Result<Tree> {
        let tmp = TempDir::new(&self.dir)?;
        let index = tmp.path().join("index");
        if self.index.exists() {
            std::fs::copy(&self.index, &index)?;
            // Git compares file times with the index's own, so the copy
            // keeps it: else a change made right after the last `git add`
            // would be missed.
            let t = std::fs::metadata(&self.index)?.modified()?;
            std::fs::File::options()
                .write(true)
                .open(&index)?
                .set_modified(t)?;
        }
        let list = |a: &[&str]| {
            let mut c = self.git(&index);
            c.args(a).arg("--");
            if !self.prefix.is_empty() {
                c.arg(&self.prefix);
            }
            names(run(&mut c, None)?)
        };
        let tracked = list(&["ls-files", "-z"])?;
        if tracked.len() > MAX_FILES {
            bail!("too many files");
        }
        let changed = list(&[
            "diff-files",
            "--name-only",
            "--no-renames",
            "--ignore-submodules=all",
            "-z",
        ])?;
        let new = list(&["ls-files", "-o", "--exclude-standard", "-z"])?;
        if changed.len() + new.len() > MAX_NEW {
            bail!("too many changed files");
        }
        let hidden = |p: &str| {
            // HAL's own output; the checks in .hal/ are the repo's.
            let own = p.strip_prefix(&self.prefix).unwrap_or(p);
            own.starts_with(".hal/out/") || secret(&self.top.join(p))
        };
        let mut gone: Vec<&String> = tracked.iter().filter(|p| hidden(p)).collect();
        let (mut add, mut bytes) = (vec![], 0);
        for p in changed.iter().chain(&new) {
            if hidden(p) {
                continue;
            }
            match std::fs::symlink_metadata(self.top.join(p)) {
                // `hash-object` reads one name a line.
                Ok(m) if m.is_file() && !p.contains('\n') && !p.starts_with('"') => {
                    use std::os::unix::fs::PermissionsExt;
                    bytes += m.len();
                    add.push((p, m.permissions().mode() & 0o111 != 0));
                }
                _ => gone.push(p),
            }
        }
        if bytes > MAX_NEW_BYTES {
            bail!("too much changed");
        }
        let mut edits = String::new();
        for p in gone {
            edits.push_str(&format!("0 {}\t{p}\0", self.zero));
        }
        if !add.is_empty() {
            let paths: String = add.iter().map(|(p, _)| format!("{p}\n")).collect();
            let ids = run(
                self.git(&index)
                    .args(["hash-object", "-w", "--no-filters", "--stdin-paths"]),
                Some(paths.as_bytes()),
            )?;
            let ids = text(ids);
            if ids.lines().count() != add.len() {
                bail!("a file went away");
            }
            for ((p, exec), id) in add.iter().zip(ids.lines()) {
                let mode = if *exec { "100755" } else { "100644" };
                edits.push_str(&format!("{mode} {id}\t{p}\0"));
            }
        }
        if !edits.is_empty() {
            run(
                self.git(&index)
                    .args(["update-index", "-z", "--index-info"]),
                Some(edits.as_bytes()),
            )?;
        }
        let mut c = self.git(&index);
        c.arg("write-tree");
        if !self.prefix.is_empty() {
            c.arg(format!("--prefix={}", self.prefix));
        }
        Ok(text(run(&mut c, None)?))
    }

    /// The regular files of a snapshot. Errors when they're too big to copy.
    pub fn files(&self, tree: &str) -> Result<Files> {
        let none = self.dir.join("no-index");
        let out = run(
            self.git(&none).args(["ls-tree", "-r", "-l", "-z", tree]),
            None,
        )?;
        let (mut files, mut bytes) = (Files::new(), 0);
        for e in names(out)? {
            let (meta, path) = e.split_once('\t').context("ls-tree")?;
            let [mode, _, id, size] = meta.split_whitespace().collect::<Vec<_>>()[..] else {
                bail!("ls-tree");
            };
            if mode.starts_with("100") {
                bytes += size.parse::<u64>().unwrap_or(0);
                files.insert(path.into(), (mode.into(), id.into()));
            }
        }
        if bytes > MAX_CASE_BYTES {
            bail!("too big for a test case");
        }
        Ok(files)
    }

    /// Write files out as they were, byte for byte. `to` must be new, so no
    /// link in it can lead elsewhere.
    pub fn write(&self, files: &Files, to: &Path) -> Result<()> {
        std::fs::create_dir_all(to)?;
        if files.is_empty() {
            return Ok(());
        }
        let ask: String = files.values().map(|(_, id)| format!("{id}\n")).collect();
        let mut child = self
            .git(&self.dir.join("no-index"))
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().unwrap();
        let feed = std::thread::spawn(move || stdin.write_all(ask.as_bytes()));
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let done = (|| {
            for (path, (mode, _)) in files {
                let mut head = String::new();
                out.read_line(&mut head)?;
                let size: u64 = head
                    .split_whitespace()
                    .nth(2)
                    .and_then(|s| s.parse().ok())
                    .context("an object is missing")?;
                let p = to.join(path);
                std::fs::create_dir_all(p.parent().unwrap_or(to))?;
                let mut f = std::fs::File::create(&p)?;
                std::io::copy(&mut (&mut out).take(size), &mut f)?;
                out.read_exact(&mut [0])?;
                if mode == "100755" {
                    use std::os::unix::fs::PermissionsExt;
                    f.set_permissions(std::fs::Permissions::from_mode(0o755))?;
                }
            }
            Ok(())
        })();
        if done.is_err() {
            let _ = child.kill();
        }
        drop(out);
        let _ = feed.join();
        let _ = child.wait();
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, cmd: &str) -> String {
        let o = Command::new("bash")
            .args(["-c", cmd])
            .current_dir(dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into()
    }

    fn secret(p: &Path) -> bool {
        hal_policy::is_sensitive_file(p)
    }

    /// Everything the user could notice, content and times included.
    fn state(ws: &Path) -> String {
        sh(
            ws,
            "sha256sum .git/index; stat -c '%n %y' .git/index; git stash list; git for-each-ref; \
             cat .git/HEAD; find .git/objects -type f | sort; \
             find . -path ./.git -prune -o -type f -print0 | sort -z | xargs -0 sha256sum",
        )
    }

    #[test]
    fn takes_uncommitted_files_and_leaves_the_repo_alone() {
        let (w, d) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ws = w.path();
        sh(
            ws,
            r#"git init -q; mkdir sub
            echo one > a; echo gone > gone; echo KEY=1 > .env.local; echo x > 'sub/ü b'; printf 'crlf\r\n' > w.txt
            printf 'x\n' > ignored; echo ignored > .gitignore; ln -s /etc/passwd link
            git add -A; git add -f ignored; git rm -q --cached ignored; git commit -qm 1
            echo stashed > a; git stash -q
            # Anything that ran would leave a trace.
            for h in post-index-change pre-commit post-checkout reference-transaction; do
              printf '#!/bin/sh\necho ran >> "%s/ran"\n' "$PWD/.git" > .git/hooks/$h; chmod +x .git/hooks/$h; done
            printf '* filter=evil text=auto\n' > .gitattributes
            git config filter.evil.clean "echo ran >> '$PWD/.git/ran'; cat"
            git config filter.evil.process "echo ran >> '$PWD/.git/ran'"
            git config filter.evil.required true
            git config core.fsmonitor "echo ran >> '$PWD/.git/ran'; false"
            echo two > a; rm gone; echo new > new; chmod +x new; echo SECRET > .env; echo k > id_rsa
            rm -f .git/ran"#,
        );
        let before = state(ws);
        let s = Store::open(ws, d.path()).unwrap();
        let t = s.take(&secret).unwrap();
        assert!(!ws.join(".git/ran").exists(), "a hook or filter ran");
        assert_eq!(state(ws), before);
        let files = s.files(&t).unwrap();
        assert_eq!(
            files.keys().collect::<Vec<_>>(),
            [
                ".gitattributes",
                ".gitignore",
                "a",
                "new",
                "sub/ü b",
                "w.txt"
            ]
        );
        let out = d.path().join("out");
        s.write(&files, &out).unwrap();
        let read = |p: &str| std::fs::read_to_string(out.join(p)).unwrap();
        assert_eq!((read("a"), read("new")), ("two\n".into(), "new\n".into()));
        assert_eq!(read("w.txt"), "crlf\r\n");
        assert_eq!(sh(&out, "test -x new && test ! -x a && echo ok"), "ok\n");
        // The secret isn't even stored as an object.
        let stored = sh(d.path(), "cat $(find objects -type f) | tr -d '\\0'");
        assert!(!stored.contains("SECRET") && !stored.contains("KEY=1"));
        // Same size, right after: still noticed.
        std::fs::write(ws.join("a"), "six\n").unwrap();
        let t2 = s.take(&secret).unwrap();
        let f2 = s.files(&t2).unwrap();
        assert!(t2 != t && f2["a"] != files["a"] && f2["new"] == files["new"]);
    }

    #[test]
    fn a_change_right_after_git_add_is_not_missed() {
        // Same size and same second as the index: git calls that racy.
        for _ in 0..20 {
            let (w, d) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            sh(w.path(), "git init -q; echo aa > f; git add f; echo bb > f");
            let s = Store::open(w.path(), d.path()).unwrap();
            let files = s.files(&s.take(&secret).unwrap()).unwrap();
            s.write(&files, &d.path().join("out")).unwrap();
            assert_eq!(
                std::fs::read_to_string(d.path().join("out/f")).unwrap(),
                "bb\n"
            );
        }
    }

    #[test]
    fn a_folder_of_a_repo_and_a_repo_without_commits_work() {
        let (w, d) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        sh(
            w.path(),
            "git init -q; mkdir -p in/x out; echo 1 > in/x/f; echo 2 > out/g",
        );
        let s = Store::open(&w.path().join("in"), d.path()).unwrap();
        let t = s.take(&secret).unwrap();
        assert_eq!(s.files(&t).unwrap().keys().collect::<Vec<_>>(), ["x/f"]);
        assert!(!w.path().join(".git/index").exists());
        assert!(Store::open(d.path(), d.path()).is_err(), "not a repo");
    }

    #[test]
    fn a_big_repo_is_skipped() {
        let (w, d) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        sh(
            w.path(),
            "git init -q; for i in $(seq 1001); do : > f$i; done",
        );
        let s = Store::open(w.path(), d.path()).unwrap();
        assert!(s.take(&secret).is_err());
        sh(w.path(), "rm f*; head -c 17000000 /dev/zero > big");
        assert!(s.take(&secret).is_err());
    }

    /// `HAL_TEST_REPO=/path cargo test -p hal snapshot_time -- --ignored --nocapture`
    #[test]
    #[ignore = "measures"]
    fn snapshot_time() {
        let ws = PathBuf::from(std::env::var_os("HAL_TEST_REPO").unwrap());
        let d = tempfile::tempdir().unwrap();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let s = Store::open(&ws, d.path()).unwrap();
            let r = s.take(&secret);
            println!("{:?} {:?}", t.elapsed(), r.map_err(|e| e.to_string()));
        }
    }
}
