use crate::git::{File, Result, bounded_patch, git};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub label: String,
}

impl Entry {
    pub fn summary(&self) -> (&str, &str) {
        self.label
            .split_once(": ")
            .map_or((self.label.as_str(), ""), |(context, name)| (name, context))
    }
}

pub fn list(dir: &Path) -> Result<Vec<Entry>> {
    git(
        dir,
        &[
            "stash",
            "list",
            "--no-show-signature",
            "--format=%H%x09%cd  %gs",
            "--date=format-local:%Y/%m/%d %H:%M",
        ],
    )?
    .lines()
    .map(|line| {
        let (id, label) = line.split_once('\t').ok_or("退避一覧を読み取れません。")?;
        Ok(Entry {
            id: id.into(),
            label: label.into(),
        })
    })
    .collect()
}

pub struct Preview {
    pub files: Vec<File>,
    pub diff: String,
}

// Preserve both versions even when a staged edit has been undone in the worktree.
pub fn inspect(dir: &Path, id: &str) -> Result<Preview> {
    let parents = git(dir, &["rev-list", "--parents", "-1", id, "--"])?;
    let ids: Vec<_> = parents.split_whitespace().collect();
    let [work, base, index, rest @ ..] = ids.as_slice() else {
        return Err("退避した変更の構成を確認できません。".into());
    };
    let mut preview = Preview {
        files: vec![],
        diff: String::new(),
    };
    for (title, revisions, staged, untracked) in [
        ("ステージ済み", vec![*base, *index], true, false),
        ("未ステージ", vec![*index, *work], false, false),
        ("未追跡", rest.to_vec(), false, true),
    ] {
        if revisions.is_empty() {
            continue;
        }
        let mut args = if untracked {
            vec!["show", "--format=", "--root", "--no-show-signature"]
        } else {
            vec!["diff"]
        };
        args.extend(["--no-renames", "--no-ext-diff", "--no-textconv"]);
        args.extend(revisions);
        args.push("--");
        let mut name_args = args.clone();
        name_args.splice(1..1, ["--name-status", "-z"]);
        let names = git(dir, &name_args)?;
        if names.is_empty() {
            continue;
        }
        let mut fields = names.split_terminator('\0');
        while let Some(status) = fields.next() {
            let path = fields.next().ok_or("退避したパスを確認できません。")?;
            preview.files.push(File {
                path: path.into(),
                kind: if untracked {
                    '?'
                } else {
                    status.chars().next().unwrap_or('M')
                },
                staged,
                ..Default::default()
            });
        }
        preview.diff.push_str(&format!("【{title}】\n"));
        preview.diff.push_str(&bounded_patch(dir, &args)?);
    }
    Ok(preview)
}

pub fn push(dir: &Path, name: &str, untracked: bool) -> Result<String> {
    save(dir, name, untracked, None)
}

pub fn push_selected(dir: &Path, name: &str, paths: &[String]) -> Result<String> {
    use std::{collections::HashSet, io::Write};

    if paths.is_empty() {
        return Err("退避するファイルを選択してください。".into());
    }
    // A path-limited stash still records the entire index as its second parent.
    let selected: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let mut seen = HashSet::new();
    let status = git(
        dir,
        &["status", "--porcelain=v1", "-z", "--no-renames", "-uall"],
    )?;
    let mut untracked = false;
    for row in status.split_terminator('\0') {
        let path = row.get(3..).ok_or("変更一覧を確認できません。")?;
        if !selected.contains(path) {
            if !row.starts_with([' ', '?']) {
                return Err(format!(
                    "選択外のステージ済み変更（{path}）も退避に含まれます。対象に追加するか、ステージを解除してください。"
                ));
            }
            continue;
        }
        if !seen.insert(path) {
            return Err(format!(
                "{path} はステージ済みの削除と未追跡が重なっています。先にステージを解除してください。"
            ));
        }
        if dir.join(path).is_dir() {
            return Err(format!("フォルダーをまとめて退避できません。{path}"));
        }
        untracked |= row.starts_with('?');
    }
    if seen != selected {
        return Err("退避対象が変わりました。ファイル一覧を確認してください。".into());
    }
    let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    for path in paths {
        write!(file, "{path}\0").map_err(|e| e.to_string())?;
    }
    save(dir, name, untracked, Some(file.path()))
}

fn save(dir: &Path, name: &str, untracked: bool, pathspec: Option<&Path>) -> Result<String> {
    git(dir, &["rev-parse", "--verify", "HEAD"])
        .map_err(|_| "最初のコミットを作成してから退避してください。")?;
    let before = list(dir)?;
    // Git 2.56's internal clean uses pathspec magic even for a full stash.
    // Inheriting --literal-pathspecs silently leaves untracked files behind.
    let mut args = vec![];
    if pathspec.is_none() {
        args.push("--no-literal-pathspecs");
    }
    args.extend(["stash", "push"]);
    if let Some(path) = pathspec {
        args.extend([
            "--pathspec-file-nul",
            "--pathspec-from-file",
            path.to_str().ok_or("一時ファイル名を読み取れません。")?,
        ]);
    }
    if untracked {
        args.push("-u");
    }
    let name = name.trim();
    if !name.is_empty() {
        args.extend(["-m", name]);
    }
    git(dir, &args)?;
    let after = list(dir)?;
    if after == before {
        return Err("退避する変更がありません。".into());
    }
    if after.get(1..) != Some(before.as_slice()) {
        return Err("退避一覧が変わりました。処理結果を確認してください。".into());
    }
    Ok(after[0].id.clone())
}

pub fn apply(dir: &Path, id: &str, index: bool) -> Result<()> {
    let flag = if index { "--index" } else { "--no-index" };
    git(dir, &["stash", "apply", flag, id])
        .map(|_| ())
        .map_err(|e| format!("退避は残っています。反映済みの変更と競合を確認してください。\n{e}"))
}

pub fn drop_entry(dir: &Path, number: usize, id: &str) -> Result<()> {
    if list(dir)?.get(number).map(|e| e.id.as_str()) != Some(id) {
        return Err("退避一覧が変わりました。削除対象を再確認してください。".into());
    }
    git(dir, &["stash", "drop", &format!("stash@{{{number}}}")])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn init() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "テスト"],
            &["config", "user.email", "test@example.org"],
            &["config", "commit.gpgSign", "false"],
            &["config", "core.hooksPath", "no-hooks"],
            &["config", "core.autocrlf", "false"],
        ] {
            git(dir, args).unwrap();
        }
        fs::write(dir.join("a"), "base\n").unwrap();
        assert!(push(dir, "", true).is_err());
        git(dir, &["add", "a"]).unwrap();
        git(dir, &["commit", "-m", "base"]).unwrap();
        root
    }

    #[test]
    fn inspect_both_layers_and_restore_the_index() {
        let root = init();
        let dir = root.path();
        let extra = "追加 [1].txt";
        fs::write(dir.join(extra), "new\n").unwrap();
        fs::write(dir.join("a"), "index\n").unwrap();
        git(dir, &["add", "a"]).unwrap();
        fs::write(dir.join("a"), "base\n").unwrap();
        let id = push(dir, "途中", true).unwrap();
        let entries = list(dir).unwrap();
        assert_eq!(entries[0].id, id);
        assert!(entries[0].summary().0.contains("途中"));
        assert!(git(dir, &["status", "--porcelain"]).unwrap().is_empty());
        let preview = inspect(dir, &id).unwrap();
        assert_eq!(preview.files.len(), 3);
        assert!(preview.files[0].staged);
        assert_eq!(preview.files[2].kind, '?');
        assert_eq!(preview.files[2].path, extra);
        for text in ["+index", "-index", "+new"] {
            assert!(preview.diff.contains(text));
        }
        apply(dir, &id, true).unwrap();
        assert_eq!(git(dir, &["show", ":a"]).unwrap(), "index\n");
        assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "base\n");
        assert_eq!(fs::read_to_string(dir.join(extra)).unwrap(), "new\n");
        assert_eq!(list(dir).unwrap(), entries);
    }

    #[test]
    fn selection_uses_literal_file_names_and_keeps_other_edits() {
        let root = init();
        let dir = root.path();
        for path in ["x[1]", "x1"] {
            fs::write(dir.join(path), "base\n").unwrap();
        }
        git(dir, &["add", "-A"]).unwrap();
        git(dir, &["commit", "-m", "literal paths"]).unwrap();
        fs::write(dir.join("x[1]"), "index\n").unwrap();
        git(dir, &["add", "--", "x[1]"]).unwrap();
        for path in ["x[1]", "x1", "日本語 [2]", "日本語 2"] {
            fs::write(dir.join(path), "work\n").unwrap();
        }
        let paths = ["x[1]".to_string(), "日本語 [2]".to_string()];
        let id = push_selected(dir, "選択", &paths).unwrap();
        assert_eq!(fs::read_to_string(dir.join("x[1]")).unwrap(), "base\n");
        assert!(!dir.join("日本語 [2]").exists());
        for path in ["x1", "日本語 2"] {
            assert_eq!(fs::read_to_string(dir.join(path)).unwrap(), "work\n");
        }
        let preview = inspect(dir, &id).unwrap();
        assert!(preview.files.iter().all(|f| paths.contains(&f.path)));
        assert!(preview.files.iter().any(|f| f.kind == '?'));
        assert!(preview.diff.contains("+index"));
        assert!(preview.diff.contains("+work"));
    }

    #[test]
    fn selection_rejects_empty_paths_and_unselected_index_changes() {
        let root = init();
        let dir = root.path();
        fs::write(dir.join("new"), "untracked\n").unwrap();
        assert!(push_selected(dir, "", &[]).is_err());
        assert!(push_selected(dir, "", &[".".into()]).is_err());
        fs::write(dir.join("a"), "staged\n").unwrap();
        git(dir, &["add", "a"]).unwrap();
        assert!(push_selected(dir, "", &["new".into()]).is_err());
        assert!(list(dir).unwrap().is_empty());
        assert_eq!(git(dir, &["show", ":a"]).unwrap(), "staged\n");
        assert!(dir.join("new").exists());
    }

    #[test]
    fn changed_number_never_drops_a_different_stash_and_conflicts_keep_entries() {
        let root = init();
        let dir = root.path();
        fs::write(dir.join("a"), "first\n").unwrap();
        fs::write(dir.join("extra"), "new").unwrap();
        let first = push(dir, "first", false).unwrap();
        assert!(dir.join("extra").exists());
        assert!(push(dir, "noop", false).is_err());
        let latest = push(dir, "latest", true).unwrap();
        assert!(drop_entry(dir, 0, &first).is_err());
        assert_eq!(list(dir).unwrap()[0].id, latest);
        drop_entry(dir, 0, &latest).unwrap();
        fs::write(dir.join("a"), "conflict\n").unwrap();
        git(dir, &["commit", "-am", "competing change"]).unwrap();
        assert!(apply(dir, &first, false).is_err());
        assert!(!git(dir, &["ls-files", "-u"]).unwrap().is_empty());
        assert_eq!(list(dir).unwrap()[0].id, first);
    }
}
