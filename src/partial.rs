use crate::git::{File, Result};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_LINES: usize = 50_000;
const MAX_LINE_CHARS: usize = 2_000;

pub(crate) struct Snapshot {
    file: File,
    raw: String,
    index: Vec<u8>,
}

fn command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.current_dir(dir).env("GIT_TERMINAL_PROMPT", "0").args([
        "--literal-pathspecs",
        "-c",
        "color.ui=false",
        "-c",
        "core.quotePath=false",
    ]);
    cmd
}

fn output(cmd: &mut Command) -> Result<Vec<u8>> {
    let result = cmd.output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).trim().to_owned());
    }
    Ok(result.stdout)
}

fn index(dir: &Path) -> Result<Vec<u8>> {
    output(command(dir).args(["ls-files", "--stage", "-z"]))
}

fn diff(dir: &Path, f: &File) -> Result<String> {
    let mut cmd = command(dir);
    cmd.args([
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--unified=3",
        "--patch",
    ]);
    if f.staged {
        cmd.arg("--cached");
    }
    let mut child = cmd
        .args(["--", &f.path])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    let result = child
        .stdout
        .take()
        .expect("diff stdout")
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes);
    if result.is_err() || bytes.len() > MAX_BYTES {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    result.map_err(|e| e.to_string())?;
    let too_large = || "差分が表示上限を超えています";
    if bytes.len() > MAX_BYTES {
        return Err(too_large().into());
    }
    if !status.success() {
        return Err(format!("差分を読み込めませんでした ({status})"));
    }
    let raw = String::from_utf8(bytes).map_err(|_| "UTF-8 テキストのみ部分操作できます")?;
    let mut lines = raw.split_terminator('\n');
    if lines
        .by_ref()
        .take(MAX_LINES)
        .any(|line| line.chars().nth(MAX_LINE_CHARS).is_some())
        || lines.next().is_some()
    {
        return Err(too_large().into());
    }
    let (header, _) = raw
        .split_once("\n@@ ")
        .ok_or("通常のテキスト変更のみ部分操作できます")?;
    let mode = header
        .lines()
        .nth(1)
        .filter(|line| line.starts_with("index "))
        .and_then(|line| line.rsplit_once(' '))
        .map(|(_, mode)| mode);
    if !matches!(mode, Some("100644" | "100755"))
        || header.lines().count() != 4
        || !header.lines().nth(2).is_some_and(|s| s.starts_with("--- "))
        || !header.lines().nth(3).is_some_and(|s| s.starts_with("+++ "))
    {
        return Err("ファイルの種類やモードが変わる差分は部分操作できません".into());
    }
    Ok(raw)
}

struct IndexLock {
    index: PathBuf,
    lock: Option<PathBuf>,
}

impl IndexLock {
    fn acquire(dir: &Path) -> Result<Self> {
        let path = output(command(dir).args([
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "index",
        ]))?;
        let path = std::str::from_utf8(&path).map_err(|e| e.to_string())?;
        let index = PathBuf::from(path.trim_end_matches(['\r', '\n']));
        let mut lock = index.as_os_str().to_owned();
        lock.push(".lock");
        let lock = PathBuf::from(lock);
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
            .map_err(|e| format!("インデックスをロックできません: {e}"))?;
        let guard = Self {
            index,
            lock: Some(lock),
        };
        fs::copy(&guard.index, guard.path()).map_err(|e| e.to_string())?;
        Ok(guard)
    }

    fn path(&self) -> &Path {
        self.lock.as_deref().expect("index lock")
    }

    fn commit(mut self) -> Result<()> {
        fs::rename(self.path(), &self.index).map_err(|e| e.to_string())?;
        self.lock = None;
        Ok(())
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        if let Some(lock) = &self.lock {
            let _ = fs::remove_file(lock);
        }
    }
}

impl Snapshot {
    pub(crate) fn load(dir: &Path, file: &File) -> Result<Self> {
        if file.kind != 'M' {
            return Err("追跡済みの通常テキスト変更のみ部分操作できます".into());
        }
        let entries = index(dir)?;
        let raw = diff(dir, file)?;
        if index(dir)? != entries {
            return Err("読み込み中にインデックスが変更されました".into());
        }
        Ok(Self {
            file: file.clone(),
            raw,
            index: entries,
        })
    }

    pub(crate) fn display(&self) -> &str {
        &self.raw
    }

    pub(crate) fn patch(&self, selected: &BTreeSet<usize>) -> Result<String> {
        self.make_patch(selected, self.file.staged)
    }

    pub(crate) fn discard_patch(&self, selected: &BTreeSet<usize>) -> Result<String> {
        if self.file.staged {
            return Err("未ステージの変更だけを部分的に破棄できます。".into());
        }
        self.make_patch(selected, true)
    }

    fn make_patch(&self, selected: &BTreeSet<usize>, reverse: bool) -> Result<String> {
        let mut lines = self.raw.split_terminator('\n').enumerate();
        let (mut before, mut after) = (String::new(), String::new());
        for (_, line) in lines.by_ref().take(4) {
            if let Some(path) = line.strip_prefix("--- ") {
                before = path.to_owned();
            }
            if let Some(path) = line.strip_prefix("+++ ") {
                after = path.to_owned();
            }
        }
        let mut patch = if reverse {
            format!("--- {after}\n+++ {before}\n")
        } else {
            format!("--- {before}\n+++ {after}\n")
        };
        let headers_len = patch.len();
        let mut delta = 0isize;
        let mut lines = lines.peekable();
        let mut unterminated = false;
        while let Some((_, header)) = lines.next() {
            let mut ranges = header.split_whitespace().skip(1);
            let source = ranges
                .nth(usize::from(reverse))
                .ok_or("差分の行番号がありません")?;
            let (start, count) = source[1..].split_once(',').unwrap_or((&source[1..], "1"));
            let start = start.parse::<isize>().map_err(|e| e.to_string())?;
            let anchor = start + isize::from(count == "0");
            let mut body = String::new();
            let (mut removed, mut added, mut context) = (0isize, 0isize, 0isize);
            let mut rows = Vec::new();
            while let Some(&(id, line)) = lines.peek() {
                if line.starts_with("@@ ") {
                    break;
                }
                lines.next();
                let no_newline = lines.peek().is_some_and(|(_, s)| s.starts_with("\\ "));
                let marker = no_newline.then(|| lines.next().unwrap().1);
                rows.push((id, line, marker));
            }
            let ordered = rows
                .chunk_by(|a, b| a.1.starts_with(' ') == b.1.starts_with(' '))
                .flat_map(|group| {
                    let mut ordered = Vec::with_capacity(group.len());
                    if group[0].1.starts_with(' ') {
                        ordered.extend_from_slice(group);
                    } else {
                        // Pair replacements in the same order as the split diff. An untouched
                        // removal must stay beside its corresponding addition in the index.
                        let source = if reverse { '+' } else { '-' };
                        let mut before = group
                            .iter()
                            .copied()
                            .filter(|row| row.1.starts_with(source));
                        let mut after = group
                            .iter()
                            .copied()
                            .filter(|row| !row.1.starts_with(source));
                        loop {
                            let pair = [before.next(), after.next()];
                            if pair == [None, None] {
                                break;
                            }
                            ordered.extend(pair.into_iter().flatten());
                        }
                    }
                    ordered
                });
            for (id, line, marker) in ordered {
                let prefix = match (line.as_bytes().first(), reverse) {
                    (Some(b'+'), true) | (Some(b'-'), false) => {
                        if selected.contains(&id) {
                            removed += 1;
                            "-"
                        } else {
                            context += 1;
                            " "
                        }
                    }
                    (Some(b'-'), true) | (Some(b'+'), false) => {
                        if !selected.contains(&id) {
                            continue;
                        }
                        added += 1;
                        "+"
                    }
                    (Some(b' '), _) => {
                        context += 1;
                        " "
                    }
                    _ => return Err("差分の行を読み取れません".into()),
                };
                if prefix != "-" {
                    if unterminated {
                        return Err(
                            "改行のない末尾行の後に追加するには、末尾行の変更も選択してください"
                                .into(),
                        );
                    }
                    unterminated = marker.is_some();
                }
                body.push_str(prefix);
                body.push_str(&line[1..]);
                body.push('\n');
                if let Some(marker) = marker {
                    body.push_str(marker);
                    body.push('\n');
                }
            }
            if removed == 0 && added == 0 {
                continue;
            }
            let old_count = removed + context;
            let new_count = added + context;
            let old_start = anchor - isize::from(old_count == 0);
            let new_start = anchor + delta - isize::from(new_count == 0);
            patch.push_str(&format!(
                "@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
            ));
            patch.push_str(&body);
            delta += added - removed;
        }
        if patch.len() == headers_len {
            return Err("適用する変更を選択してください".into());
        }
        Ok(patch)
    }

    pub(crate) fn apply(&self, dir: &Path, selected: &BTreeSet<usize>) -> Result<()> {
        let patch = self.patch(selected)?;
        let lock = IndexLock::acquire(dir)?;
        self.validate(dir)?;
        let mut cmd = command(dir);
        cmd.env("GIT_INDEX_FILE", lock.path())
            .args(["apply", "--cached"]);
        Self::apply_patch(cmd, &patch)?;
        self.validate(dir)?;
        lock.commit()
    }

    pub(crate) fn discard(&self, dir: &Path, selected: &BTreeSet<usize>) -> Result<()> {
        let patch = self.discard_patch(selected)?;
        self.validate(dir)?;
        if !crate::git::operation(dir)?.is_empty() {
            return Err("進行中の操作を完了してください。".into());
        }
        crate::discard::backup(dir)?;
        // Hold the index stable while applying the reverse patch to the worktree only.
        let _guard = IndexLock::acquire(dir)?;
        self.validate(dir)?;
        let mut cmd = command(dir);
        cmd.arg("apply");
        Self::apply_patch(cmd, &patch)
    }

    fn apply_patch(mut cmd: Command, patch: &str) -> Result<()> {
        let mut child = cmd
            .args(["--unidiff-zero", "--whitespace=nowarn", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let write_result = child.stdin.take().unwrap().write_all(patch.as_bytes());
        let result = child.wait_with_output().map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err(String::from_utf8_lossy(&result.stderr).trim().to_owned());
        }
        write_result.map_err(|e| e.to_string())
    }

    fn validate(&self, dir: &Path) -> Result<()> {
        if index(dir)? != self.index || diff(dir, &self.file)? != self.raw {
            return Err(
                "差分またはインデックスが変更されました。再読み込みして選択してください。".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
        output(command(dir).args(args)).unwrap()
    }

    fn init() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        git(dir.path(), &["config", "user.name", "Weft"]);
        git(
            dir.path(),
            &["config", "user.email", "test@example.invalid"],
        );
        git(dir.path(), &["config", "core.autocrlf", "false"]);
        git(dir.path(), &["config", "core.hooksPath", "no-hooks"]);
        git(dir.path(), &["config", "commit.gpgSign", "false"]);
        dir
    }

    fn file(path: &str, staged: bool) -> File {
        File {
            path: path.into(),
            kind: 'M',
            staged,
            ..File::default()
        }
    }

    fn select(patch: &Snapshot, rows: &[&str]) -> BTreeSet<usize> {
        patch
            .display()
            .split_terminator('\n')
            .enumerate()
            .filter_map(|(i, line)| rows.contains(&line).then_some(i))
            .collect()
    }

    #[test]
    fn stages_selected_lines_and_reverses_them_without_touching_other_files() {
        let temp = init();
        let dir = temp.path();
        let name = "認証.txt";
        fs::write(dir.join(name), b"old\r\nlog=off\r\nlast\r\n").unwrap();
        fs::write(dir.join("tests.txt"), b"before\n").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        fs::write(dir.join("tests.txt"), b"after\n").unwrap();
        git(dir, &["add", "tests.txt"]);
        let work = b"fixed\r\nlog=on\r\nlast\r\n";
        fs::write(dir.join(name), work).unwrap();
        let snapshot = Snapshot::load(dir, &file(name, false)).unwrap();
        let ids = select(&snapshot, &["-old\r", "+fixed\r"]);
        assert_eq!(ids.len(), 2);
        snapshot.apply(dir, &ids).unwrap();
        let spec = format!(":{name}");
        assert_eq!(git(dir, &["show", &spec]), b"fixed\r\nlog=off\r\nlast\r\n");
        assert_eq!(git(dir, &["show", ":tests.txt"]), b"after\n");
        assert_eq!(fs::read(dir.join(name)).unwrap(), work);
        let staged = Snapshot::load(dir, &file(name, true)).unwrap();
        staged
            .apply(dir, &select(&staged, &["-old\r", "+fixed\r"]))
            .unwrap();
        assert_eq!(git(dir, &["show", &spec]), b"old\r\nlog=off\r\nlast\r\n");
        assert_eq!(fs::read(dir.join(name)).unwrap(), work);
        assert_eq!(git(dir, &["show", ":tests.txt"]), b"after\n");
    }

    #[test]
    fn discards_selected_replacement_without_touching_stage_or_neighbors() {
        let temp = init();
        let dir = temp.path();
        let path = dir.join("ログ.txt");
        fs::write(&path, "original\nlogging=off\nold\n").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        fs::write(&path, "fix\nlogging=off\nold\n").unwrap();
        git(dir, &["add", "."]);
        fs::write(&path, "fix\nlogging=on\nnew\n").unwrap();
        let snapshot = Snapshot::load(dir, &file("ログ.txt", false)).unwrap();
        let ids = select(&snapshot, &["-logging=off", "+logging=on"]);
        let patch = snapshot.discard_patch(&ids).unwrap();
        assert!(patch.contains("-logging=on\n+logging=off\n new\n"));
        let before = index(dir).unwrap();
        snapshot.discard(dir, &ids).unwrap();
        assert_eq!(index(dir).unwrap(), before);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "fix\nlogging=off\nnew\n"
        );
        let staged = Snapshot::load(dir, &file("ログ.txt", true)).unwrap();
        assert!(staged.discard(dir, &select(&staged, &["+fix"])).is_err());
        assert_eq!(index(dir).unwrap(), before);
    }

    #[test]
    fn rejects_discard_after_worktree_changed() {
        let temp = init();
        let dir = temp.path();
        let path = dir.join("a");
        fs::write(&path, "old\n").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        fs::write(&path, "new\n").unwrap();
        let snapshot = Snapshot::load(dir, &file("a", false)).unwrap();
        fs::write(&path, "new\nexternal\n").unwrap();
        assert!(
            snapshot
                .discard(dir, &select(&snapshot, &["-old", "+new"]))
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "new\nexternal\n");
        assert!(git(dir, &["for-each-ref", "refs/weft/recovery"]).is_empty());
    }

    #[test]
    fn commits_fix_and_test_while_leaving_debug_log_in_worktree() {
        let temp = init();
        let dir = temp.path();
        fs::write(dir.join("auth"), "bad\nlog=off\n").unwrap();
        git(dir, &["add", "auth"]);
        git(dir, &["commit", "-qm", "base"]);
        fs::write(dir.join("test"), "assert fixed\n").unwrap();
        git(dir, &["add", "test"]);
        let work = "fixed\nlog=on\n";
        fs::write(dir.join("auth"), work).unwrap();
        let snapshot = Snapshot::load(dir, &file("auth", false)).unwrap();
        snapshot
            .apply(dir, &select(&snapshot, &["-bad", "+fixed"]))
            .unwrap();
        let repo = crate::git::Repo::load(dir, &Default::default()).unwrap();
        crate::sync::verify(dir, &repo.branch, &repo.head, &repo.index).unwrap();
        git(dir, &["commit", "-qm", "fix"]);
        assert_eq!(git(dir, &["show", "HEAD:auth"]), b"fixed\nlog=off\n");
        assert_eq!(git(dir, &["show", "HEAD:test"]), b"assert fixed\n");
        assert_eq!(fs::read_to_string(dir.join("auth")).unwrap(), work);
        assert_eq!(git(dir, &["status", "--porcelain"]), b" M auth\n");
    }

    #[test]
    fn applies_only_the_middle_hunk_and_rejects_stale_selection() {
        let temp = init();
        let dir = temp.path();
        let old = (0..45).map(|i| format!("row {i}\n")).collect::<String>();
        let path = dir.join("multi.txt");
        fs::write(&path, &old).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        let work = old
            .replace("row 1\n", "first\n")
            .replace("row 20\n", "middle\n")
            .replace("row 40\n", "end\n");
        fs::write(&path, &work).unwrap();
        let snapshot = Snapshot::load(dir, &file("multi.txt", false)).unwrap();
        let ids = select(&snapshot, &["-row 20", "+middle"]);
        assert_eq!(
            snapshot
                .display()
                .lines()
                .filter(|s| s.starts_with("@@ "))
                .count(),
            3
        );
        fs::write(&path, format!("{work}later\n")).unwrap();
        assert!(snapshot.apply(dir, &ids).is_err());
        assert_eq!(git(dir, &["show", ":multi.txt"]), old.as_bytes());
        fs::write(&path, &work).unwrap();
        snapshot.apply(dir, &ids).unwrap();
        assert_eq!(
            git(dir, &["show", ":multi.txt"]),
            old.replace("row 20\n", "middle\n").as_bytes()
        );
    }

    #[test]
    fn preserves_missing_final_newline_when_applying_a_replacement() {
        let temp = init();
        let dir = temp.path();
        let path = dir.join("text");
        fs::write(&path, b"old").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        fs::write(&path, b"new").unwrap();
        let snapshot = Snapshot::load(dir, &file("text", false)).unwrap();
        assert!(snapshot.patch(&select(&snapshot, &["+new"])).is_err());
        snapshot
            .apply(dir, &select(&snapshot, &["-old", "+new"]))
            .unwrap();
        assert_eq!(git(dir, &["show", ":text"]), b"new");
    }

    #[test]
    fn applies_at_the_selected_offset_with_repeated_context() {
        let temp = init();
        let dir = temp.path();
        let path = dir.join("text");
        let repeated = "repeat\n".repeat(36);
        fs::write(&path, &repeated).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        let mut lines = vec!["repeat"; 36];
        lines[9] = "first";
        lines[24] = "second";
        fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
        let snapshot = Snapshot::load(dir, &file("text", false)).unwrap();
        let removal = snapshot
            .display()
            .lines()
            .enumerate()
            .filter(|(_, line)| *line == "-repeat")
            .nth(1)
            .unwrap()
            .0;
        let mut ids = select(&snapshot, &["+second"]);
        ids.insert(removal);
        snapshot.apply(dir, &ids).unwrap();
        lines[9] = "repeat";
        assert_eq!(
            git(dir, &["show", ":text"]),
            format!("{}\n", lines.join("\n")).as_bytes()
        );
    }

    #[test]
    fn declines_truncated_selection_before_writing_the_index() {
        let temp = init();
        let dir = temp.path();
        let path = dir.join("text");
        fs::write(&path, "base\n").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        fs::write(&path, format!("{}\n", "あ".repeat(MAX_LINE_CHARS + 1))).unwrap();
        let result = Snapshot::load(dir, &file("text", false));
        assert!(matches!(result, Err(reason) if reason.contains("表示上限")));
        assert_eq!(git(dir, &["show", ":text"]), b"base\n");
    }
}
