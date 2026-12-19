use crate::git::{Result, command, git};
use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hasher},
    io::{Read, Write},
    path::Path,
};

/// A stash-shaped recovery commit includes both versions of a partially staged file.
/// Keep it outside refs/stash so that users' stash numbers do not change.
pub(crate) fn backup(dir: &Path) -> Result<()> {
    let head = git(dir, &["rev-parse", "--verify", "HEAD"])
        .map_err(|_| "初回コミット前は追跡ファイルを復旧用に保存できません。")?;
    let branch =
        git(dir, &["symbolic-ref", "-q", "--short", "HEAD"]).unwrap_or_else(|_| "HEAD".into());
    let work = git(dir, &["stash", "create", "Weft discard backup"])?;
    if work.trim().is_empty() {
        return Err("復旧用の変更を保存できません。状態を確認してください。".into());
    }
    let index = git(dir, &["rev-parse", &format!("{}^2", work.trim())])?;
    let name = format!(
        "refs/weft/recovery/{}-discard/{}",
        jiff::Timestamp::now().as_nanosecond(),
        branch.trim()
    );
    for (kind, id) in [("before", head), ("index", index), ("work", work)] {
        git(
            dir,
            &["update-ref", &format!("{name}/{kind}"), id.trim(), ""],
        )?;
    }
    Ok(())
}

// Git clean accepts a directory path even without -d. Never pass a directory,
// a path through a junction, or a file that has become a directory.
pub(crate) fn fingerprint(dir: &Path, path: &str) -> Result<Option<u64>> {
    let mut full = dir.to_owned();
    let mut components = path.split('/').peekable();
    while let Some(part) = components.next() {
        if matches!(part, "" | "." | "..") || part.contains(['\\', ':']) {
            return Err(format!("対象外のパスです: {path}"));
        }
        full.push(part);
        let meta = match full.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("{path}: {e}")),
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(format!("再解析ポイントは処理できません: {path}"));
            }
        }
        if components.peek().is_some() {
            if !meta.is_dir() {
                return Err(format!("親フォルダーが変更されています: {path}"));
            }
        } else if !meta.is_file() {
            return Err(format!("通常ファイルのみ処理できます: {path}"));
        }
    }
    let mut file = fs::File::open(full).map_err(|e| format!("{path}: {e}"))?;
    let mut hash = DefaultHasher::new();
    let mut buf = [0; 32768];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(Some(hash.finish()));
        }
        hash.write(&buf[..n]);
    }
}

fn inspect(
    dir: &Path,
    tracked: &[String],
    untracked: &[String],
    head: bool,
) -> Result<Vec<Option<u64>>> {
    let status = git(
        dir,
        &["status", "--porcelain=v2", "-z", "--no-renames", "-uall"],
    )?;
    let mut states = HashMap::new();
    for line in status.split_terminator('\0') {
        if let Some(path) = line.strip_prefix("? ") {
            states.insert(path, "?");
        } else if line.starts_with("1 ") {
            let fields: Vec<_> = line.splitn(9, ' ').collect();
            if fields.len() == 9
                && fields[2] == "N..."
                && fields[3..6]
                    .iter()
                    .all(|mode| matches!(*mode, "000000" | "100644" | "100755"))
            {
                states.insert(fields[8], fields[1]);
            }
        } else if line.starts_with("u ") {
            return Err("競合を解決してください。".into());
        }
    }
    let mut result = Vec::new();
    for (i, path) in tracked.iter().chain(untracked).enumerate() {
        let current = fingerprint(dir, path)?;
        let xy = states.get(path.as_str()).copied().unwrap_or("");
        let valid = if i < tracked.len() {
            xy.len() == 2
                && (head || !xy.ends_with('.'))
                && !(xy.starts_with('D') && current.is_some())
        } else {
            xy == "?" && current.is_some()
        };
        if !valid {
            return Err(format!(
                "変更状態が異なるか、安全に処理できないパスです: {path}"
            ));
        }
        result.push(current);
    }
    Ok(result)
}

fn restore(dir: &Path, paths: &[String], head: bool) -> Result<()> {
    let mut list = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    for path in paths {
        write!(list, "{path}\0").map_err(|e| e.to_string())?;
    }
    let mut cmd = command(dir, &["restore", "--worktree", "--pathspec-file-nul"]);
    if head {
        cmd.args(["--staged", "--source=HEAD"]);
    }
    let out = cmd
        .arg("--pathspec-from-file")
        .arg(list.path())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "一部の変更が復元された可能性があります。{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

// Keep each process below the Windows command line length limit.
fn batches(mut paths: &[String]) -> impl Iterator<Item = &[String]> {
    std::iter::from_fn(move || {
        if paths.is_empty() {
            return None;
        }
        let mut size = 0;
        let n = paths
            .iter()
            .take_while(|p| {
                size += p.len() + 3;
                size < 30000
            })
            .count()
            .max(1);
        let (chunk, rest) = paths.split_at(n);
        paths = rest;
        Some(chunk)
    })
}

fn clean(dir: &Path, paths: &[String], flag: &str) -> Result<()> {
    let mut args = vec!["clean", flag, "--"];
    args.extend(paths.iter().map(String::as_str));
    git(dir, &args)?;
    Ok(())
}

pub(crate) fn run(
    dir: &Path,
    tracked: &[String],
    untracked: &[String],
    head: bool,
) -> Result<String> {
    let initial = inspect(dir, tracked, untracked, head)?;
    for chunk in batches(untracked) {
        clean(dir, chunk, "-n")?;
    }
    if !tracked.is_empty() {
        backup(dir)?;
        if inspect(dir, tracked, untracked, head)? != initial {
            return Err("退避中に対象が変わりました。再確認してください。".into());
        }
        restore(dir, tracked, head)?;
    }
    let restored = tracked.len();
    if !untracked.is_empty() {
        let remove = || -> Result<()> {
            if inspect(dir, &[], untracked, false)? != initial[restored..] {
                return Err("未追跡ファイルが変わりました。再確認してください。".into());
            }
            let mut expected = initial[restored..].iter();
            for chunk in batches(untracked) {
                for path in chunk {
                    if Some(&fingerprint(dir, path)?) != expected.next() {
                        return Err(format!("対象が変わりました: {path}"));
                    }
                }
                clean(dir, chunk, "-f")?;
            }
            Ok(())
        };
        let removed = remove();
        let remaining: Vec<_> = untracked.iter().filter(|p| !matches!(dir.join(p).symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)).collect();
        if removed.is_err() || !remaining.is_empty() {
            let names = remaining
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join("、");
            return Err(format!(
                "復元 {restored} 件・削除 {} 件・未処理 {} 件　{names}\n{}",
                untracked.len() - remaining.len(),
                remaining.len(),
                removed.err().unwrap_or_default()
            ));
        }
    }
    Ok(format!(
        "復元 {restored} 件・未追跡ファイルの削除 {} 件",
        untracked.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "test"],
            &["config", "user.email", "test@example.com"],
            &["config", "commit.gpgSign", "false"],
            &["config", "core.hooksPath", "no-hooks"],
        ] {
            git(dir, args).unwrap();
        }
        fs::write(dir.join("x"), "original").unwrap();
        git(dir, &["add", "x"]).unwrap();
        git(dir, &["commit", "-m", "first"]).unwrap();
        tmp
    }

    #[test]
    fn restore_from_index_keeps_stage_and_recovery() {
        let temp = fixture();
        let dir = temp.path();
        fs::write(dir.join("x"), "stage").unwrap();
        git(dir, &["add", "x"]).unwrap();
        fs::write(dir.join("x"), "work").unwrap();
        run(dir, &["x".into()], &[], false).unwrap();
        assert_eq!(fs::read_to_string(dir.join("x")).unwrap(), "stage");
        assert_eq!(git(dir, &["show", ":x"]).unwrap(), "stage");
        assert!(git(dir, &["stash", "list"]).unwrap().is_empty());
        let refs = git(
            dir,
            &["for-each-ref", "--format=%(refname)", "refs/weft/recovery"],
        )
        .unwrap();
        for (suffix, expected) in [
            ("/before", "original"),
            ("/index", "stage"),
            ("/work", "work"),
        ] {
            let name = refs.lines().find(|s| s.ends_with(suffix)).unwrap();
            assert_eq!(git(dir, &["show", &format!("{name}:x")]).unwrap(), expected);
        }
    }

    #[test]
    fn mixed_discard_handles_deletion_addition_and_literal_names() {
        let temp = fixture();
        let dir = temp.path();
        fs::remove_file(dir.join("x")).unwrap();
        fs::write(dir.join("new file"), "added").unwrap();
        git(dir, &["add", "new file"]).unwrap();
        for path in ["test[1]", "test1", "別のパス", "ignored"] {
            fs::write(dir.join(path), "content").unwrap();
        }
        fs::write(dir.join(".gitignore"), "ignored\n").unwrap();
        run(
            dir,
            &["x".into(), "new file".into()],
            &["test[1]".into(), "別のパス".into()],
            true,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(dir.join("x")).unwrap(), "original");
        for path in ["new file", "test[1]", "別のパス"] {
            assert!(!dir.join(path).exists());
        }
        for path in ["test1", "ignored", ".gitignore"] {
            assert!(dir.join(path).exists());
        }
    }

    #[test]
    fn refuses_ignored_directories_and_overwriting_recreated_files() {
        let temp = fixture();
        let dir = temp.path();
        git(dir, &["rm", "x"]).unwrap();
        fs::write(dir.join("x"), "recreated").unwrap();
        fs::write(dir.join(".gitignore"), "x\n").unwrap();
        fs::create_dir(dir.join("folder")).unwrap();
        fs::write(dir.join("folder/sub"), "child").unwrap();
        assert!(run(dir, &["x".into()], &[], true).is_err());
        assert!(run(dir, &[], &["x".into()], false).is_err());
        assert!(run(dir, &[], &["folder".into()], false).is_err());
        assert!(dir.join("folder/sub").exists());
        assert_eq!(fs::read_to_string(dir.join("x")).unwrap(), "recreated");
    }

    #[test]
    fn unborn_can_clean_but_cannot_discard_staged() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        git(dir, &["init"]).unwrap();
        fs::write(dir.join("x"), "added").unwrap();
        fs::write(dir.join("tmp"), "extra").unwrap();
        git(dir, &["add", "x"]).unwrap();
        assert!(run(dir, &["x".into()], &["tmp".into()], true).is_err());
        assert!(dir.join("tmp").exists());
        run(dir, &[], &["tmp".into()], false).unwrap();
        assert!(!dir.join("tmp").exists());
        assert!(dir.join("x").exists());
    }
}
