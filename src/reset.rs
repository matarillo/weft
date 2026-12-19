use super::*;
use git::Result;
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Soft,
    Mixed,
    Hard,
    Keep,
    Merge,
}
impl Mode {
    pub fn flag(self) -> &'static str {
        match self {
            Self::Soft => "--soft",
            Self::Mixed => "--mixed",
            Self::Hard => "--hard",
            Self::Keep => "--keep",
            Self::Merge => "--merge",
        }
    }
}
#[derive(Clone)]
pub struct State {
    pub dir: PathBuf,
    pub branch: String,
    pub head: String,
    index: String,
    stamp: String,
    publication: String,
}
impl State {
    pub fn new(repo: &Repo) -> Self {
        Self {
            dir: repo.dir.clone(),
            branch: repo.branch.clone(),
            head: repo.head.clone(),
            index: repo.index.clone(),
            stamp: repo.stamp.clone(),
            publication: repo.publication.clone(),
        }
    }
    fn verify(&self) -> Result<()> {
        if self.branch == "HEAD" || self.branch.is_empty() || self.head.is_empty() {
            return Err("コミットのあるローカルブランチで操作してください。".into());
        }
        sync::verify(&self.dir, &self.branch, &self.head, &self.index)?;
        amend::verify(&self.dir, &self.head, &self.publication)?;
        if sync::stamp(&self.dir)? != self.stamp || !git(&self.dir, &["ls-files", "-u"])?.is_empty()
        {
            return Err("作業状態が変わりました。更新して再確認してください。".into());
        }
        Ok(())
    }
}
pub struct Plan {
    pub state: State,
    pub target: String,
    pub title: String,
    pub removed: Vec<String>,
    pub added: usize,
    pub warning: String,
    pub soft: Vec<String>,
    pub mixed: Vec<String>,
    pub unstaged: Vec<String>,
    pub discarded: Vec<String>,
    pub collisions: Vec<String>,
    pub remaining: Vec<String>,
    pub staged: usize,
    obstacle_stamp: Vec<(u64, Option<std::time::SystemTime>)>,
}
pub(crate) fn obstacles(dir: &Path, target: &str) -> Result<Vec<String>> {
    // Include ignored paths. A file can also obstruct an ancestor or child path.
    let tree = git(dir, &["ls-tree", "-r", "--name-only", "-z", target])?;
    let paths: BTreeSet<_> = tree.split_terminator('\0').map(str::to_lowercase).collect();
    let others = git(dir, &["ls-files", "--others", "-z"])?;
    Ok(others
        .split_terminator('\0')
        .filter(|name| {
            let path = name.trim_end_matches('/').to_lowercase();
            let prefix = format!("{path}/");
            paths.contains(&path)
                || path
                    .match_indices('/')
                    .any(|(i, _)| paths.contains(&path[..i]))
                || paths
                    .range(prefix.clone()..)
                    .next()
                    .is_some_and(|p| p.starts_with(&prefix))
        })
        .map(str::to_owned)
        .collect())
}
fn obstacle_stamp(
    dir: &Path,
    paths: &[String],
) -> Result<Vec<(u64, Option<std::time::SystemTime>)>> {
    paths
        .iter()
        .map(|p| {
            let m = dir.join(p).symlink_metadata().map_err(|e| e.to_string())?;
            Ok((m.len(), m.modified().ok()))
        })
        .collect()
}
fn simulated(dir: &Path, target: &str, args: &[&str]) -> Result<String> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let run = |args: &[&str]| -> Result<String> {
        let out = git::command(dir, args)
            .env("GIT_INDEX_FILE", temp.path().join("index"))
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    run(&["read-tree", target])?;
    run(args)
}
fn mixed_files(dir: &Path, target: &str) -> Result<Vec<String>> {
    // Only the worktree column matters. The simulated index is compared to the real HEAD.
    let status = simulated(
        dir,
        target,
        &["status", "--porcelain=v1", "-z", "--no-renames", "-uall"],
    )?;
    Ok(status
        .split_terminator('\0')
        .filter(|line| line.as_bytes()[1] != b' ')
        .map(|line| line[3..].to_owned())
        .collect())
}
impl Plan {
    pub fn load(state: State, target: String, files: Vec<File>) -> Result<Self> {
        state.verify()?;
        let dir = &state.dir;
        let head = &state.head;
        let title = git(
            dir,
            &[
                "show",
                "-s",
                "--no-show-signature",
                "--format=%s",
                &target,
                "--",
            ],
        )?;
        let range = format!("{target}..{head}");
        let removed: Vec<_> = git(
            dir,
            &["log", "--no-show-signature", "--format=%h %s", &range, "--"],
        )?
        .lines()
        .map(str::to_owned)
        .collect();
        let count = |args: &[&str]| {
            git(dir, args)?
                .trim()
                .parse::<usize>()
                .map_err(|e| e.to_string())
        };
        let added = count(&["rev-list", "--count", &format!("{head}..{target}"), "--"])?;
        let local = count(&["rev-list", "--count", &range, "--not", "--remotes", "--"])?;
        let published = removed.len().saturating_sub(local);
        let warning = if published > 0 {
            format!(
                "リモート追跡ブランチに含まれる {published} 件が履歴から外れます。共有済みの変更を打ち消すにはリバートを検討してください。"
            )
        } else if !removed.is_empty() {
            state.publication.clone()
        } else {
            String::new()
        };
        let soft = git(
            dir,
            &[
                "diff",
                "--cached",
                "--no-renames",
                "--name-only",
                "-z",
                &target,
                "--",
            ],
        )?
        .split_terminator('\0')
        .map(str::to_owned)
        .collect();
        let mixed = mixed_files(dir, &target)?;
        let collisions = obstacles(dir, &target)?;
        let obstacle_stamp = obstacle_stamp(dir, &collisions)?;
        let remaining = files
            .iter()
            .filter(|f| f.kind == '?' && !collisions.contains(&f.path))
            .map(|f| f.path.clone())
            .collect();
        let unstaged = files
            .iter()
            .filter(|f| !f.staged)
            .map(|f| f.path.clone())
            .collect();
        let staged = files.iter().filter(|f| f.staged).count();
        let discarded = files
            .into_iter()
            .filter(|f| f.kind != '?')
            .map(|f| {
                format!(
                    "{}  {}  {}",
                    if f.staged {
                        "ステージ済み"
                    } else {
                        "未ステージ"
                    },
                    f.kind,
                    f.path
                )
            })
            .collect();
        Ok(Self {
            state,
            target,
            title: title.trim_end().into(),
            removed,
            added,
            warning,
            soft,
            mixed,
            unstaged,
            staged,
            discarded,
            obstacle_stamp,
            collisions,
            remaining,
        })
    }
    pub fn diff(&self, mode: Mode) -> Result<String> {
        self.state.verify()?;
        let dir = &self.state.dir;
        let staged = |base: &str| {
            git(
                dir,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--cached",
                    base,
                    "--",
                ],
            )
        };
        let work = || git(dir, &["diff", "--no-ext-diff", "--no-textconv", "--"]);
        let result = match mode {
            Mode::Soft => format!(
                "ステージ済み\n{}\n未ステージ\n{}",
                staged(&self.target)?,
                work()?
            ),
            Mode::Mixed => simulated(
                dir,
                &self.target,
                &["diff", "--no-ext-diff", "--no-textconv", "--"],
            )?,
            _ => format!(
                "現在のステージ済み\n{}\n現在の未ステージ\n{}",
                staged("HEAD")?,
                work()?
            ),
        };
        Ok(git::limit_preview(&result, false))
    }
    pub fn risky(&self, mode: Mode) -> bool {
        (mode == Mode::Hard && !self.discarded.is_empty())
            || (mode == Mode::Merge && self.staged > 0)
            || (matches!(mode, Mode::Hard | Mode::Merge | Mode::Keep)
                && !self.collisions.is_empty())
    }
    pub fn apply(&self, mode: Mode, confirmed: bool) -> Result<Backup> {
        if self.risky(mode) && !confirmed {
            return Err("破棄対象の確認が必要です。".into());
        }
        self.state.verify()?;
        let dir = &self.state.dir;
        let tree = git(dir, &["write-tree"])?;
        let index = if self.staged > 0 {
            git(
                dir,
                &[
                    "-c",
                    "user.name=Weft",
                    "-c",
                    "user.email=weft@localhost",
                    "commit-tree",
                    tree.trim(),
                    "-p",
                    &self.state.head,
                    "-m",
                    "Weft: staged before reset",
                ],
            )?
        } else {
            String::new()
        };
        let work = if matches!(mode, Mode::Hard | Mode::Merge | Mode::Keep)
            && !self.discarded.is_empty()
        {
            git(dir, &["stash", "create", "Weft reset backup"])?
        } else {
            String::new()
        };
        let name = format!(
            "refs/weft/recovery/{}-{}/{}",
            jiff::Timestamp::now().as_nanosecond(),
            &mode.flag()[2..],
            self.state.branch
        );
        self.state.verify()?;
        if matches!(mode, Mode::Hard | Mode::Merge | Mode::Keep)
            && (obstacles(dir, &self.target)? != self.collisions
                || obstacle_stamp(dir, &self.collisions)? != self.obstacle_stamp)
        {
            return Err("未追跡ファイルが変わりました。再確認してください。".into());
        }
        for (key, id) in [
            ("index", index.trim()),
            ("work", work.trim()),
            ("before", &self.state.head),
        ] {
            if !id.is_empty() {
                git(dir, &["update-ref", &format!("{name}/{key}"), id, ""])?;
            }
        }
        git(dir, &["reset", mode.flag(), &self.target, "--"])?;
        Ok(Backup {
            branch: self.state.branch.clone(),
            before: self.state.head.clone(),
            after: self.target.clone(),
            tree: tree.trim().into(),
            mode,
        })
    }
}
#[derive(Clone)]
pub struct Backup {
    pub branch: String,
    pub before: String,
    pub after: String,
    pub mode: Mode,
    tree: String,
}
impl Backup {
    pub fn undo(&self, state: &State) -> Result<()> {
        state.verify()?;
        let dir = &state.dir;
        if state.branch != self.branch
            || state.head != self.after
            || !matches!(self.mode, Mode::Soft | Mode::Mixed)
        {
            return Err("現在のブランチではこのリセットを取り消せません。".into());
        }
        let expected = if self.mode == Mode::Mixed {
            git(dir, &["rev-parse", "HEAD^{tree}"])?.trim().to_string()
        } else {
            self.tree.clone()
        };
        if git(dir, &["write-tree"])?.trim() != expected {
            return Err("ステージ内容が変わりました。復旧履歴を確認してください。".into());
        }
        git(
            dir,
            &[
                "update-ref",
                "-m",
                "Weft: undo reset",
                "HEAD",
                &self.before,
                &self.after,
            ],
        )?;
        if self.mode == Mode::Mixed
            && let Err(e) = git(dir, &["read-tree", &self.tree])
        {
            git(dir, &["update-ref", "HEAD", &self.after, &self.before])?;
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "test"],
            &["config", "user.email", "test@example.com"],
            &["config", "commit.gpgSign", "false"],
            &["config", "core.hooksPath", "no-hooks"],
        ] {
            git(d, args).unwrap();
        }
        std::fs::write(d.join("x"), "first").unwrap();
        git(d, &["add", "x"]).unwrap();
        git(d, &["commit", "-m", "one"]).unwrap();
        std::fs::write(d.join("x"), "second").unwrap();
        git(d, &["commit", "-am", "two"]).unwrap();
        tmp
    }
    fn load(d: &Path) -> Repo {
        Repo::load(d, &Options::default()).unwrap()
    }
    fn plan(d: &Path) -> Plan {
        let r = load(d);
        Plan::load(State::new(&r), r.log[1].id.clone(), r.files).unwrap()
    }
    #[test]
    fn reversible_resets_preserve_partial_stage() {
        let tmp = fixture();
        let d = tmp.path();
        std::fs::write(d.join("x"), "staged").unwrap();
        git(d, &["add", "x"]).unwrap();
        std::fs::write(d.join("x"), "work").unwrap();
        git(d, &["update-ref", "refs/remotes/origin/main", "HEAD"]).unwrap();
        for mode in [Mode::Soft, Mode::Mixed] {
            let p = plan(d);
            assert!(!p.warning.is_empty());
            assert_eq!(p.removed.len(), 1);
            assert_eq!(p.soft, ["x"]);
            assert_eq!(p.mixed, ["x"]);
            assert!(p.diff(mode).unwrap().contains("+work"));
            let backup = p.apply(mode, false).unwrap();
            let r = load(d);
            assert_eq!(r.head, p.target);
            assert_eq!(r.files.len(), if mode == Mode::Soft { 2 } else { 1 });
            backup.undo(&State::new(&r)).unwrap();
            assert_eq!(git(d, &["show", ":x"]).unwrap(), "staged");
            assert_eq!(std::fs::read_to_string(d.join("x")).unwrap(), "work");
        }
    }
    #[test]
    fn hard_requires_confirmation_and_rejects_stale_plan() {
        let tmp = fixture();
        let d = tmp.path();
        git(d, &["rm", "x"]).unwrap();
        git(d, &["commit", "-m", "remove"]).unwrap();
        std::fs::write(d.join("x"), "untracked").unwrap();
        let p = plan(d);
        assert_eq!(p.collisions, ["x"]);
        assert!(p.apply(Mode::Hard, false).is_err());
        std::fs::write(d.join("x"), "external edit").unwrap();
        assert!(p.apply(Mode::Hard, true).is_err());
        assert_eq!(
            std::fs::read_to_string(d.join("x")).unwrap(),
            "external edit"
        );
        plan(d).apply(Mode::Hard, true).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("x")).unwrap(), "second");
    }
    #[test]
    fn ignored_obstruction_and_backup_history() {
        let tmp = fixture();
        let d = tmp.path();
        std::fs::write(d.join(".gitignore"), "x\n").unwrap();
        git(d, &["rm", "--cached", "x"]).unwrap();
        git(d, &["add", ".gitignore"]).unwrap();
        git(d, &["commit", "-m", "ignore"]).unwrap();
        let p = plan(d);
        assert_eq!(p.collisions, ["x"]);
        std::fs::write(d.join("x"), "ignored edit").unwrap();
        assert!(p.apply(Mode::Hard, true).is_err());
        std::fs::write(d.join(".gitignore"), "x\ny\n").unwrap();
        git(d, &["add", ".gitignore"]).unwrap();
        std::fs::write(d.join(".gitignore"), "x\ny\nz\n").unwrap();
        plan(d).apply(Mode::Hard, true).unwrap();
        let history = git(
            d,
            &[
                "for-each-ref",
                "--format=%(refname) %(objecttype)",
                "refs/weft/recovery",
            ],
        )
        .unwrap();
        for name in ["before", "index", "work"] {
            assert!(history.contains(&format!("/{name} commit")), "{history}");
        }
    }
    #[test]
    fn advanced_modes_and_operation_guard() {
        for mode in [Mode::Keep, Mode::Merge] {
            let tmp = fixture();
            let d = tmp.path();
            let p = plan(d);
            std::fs::write(d.join(".git/MERGE_HEAD"), &p.target).unwrap();
            assert!(p.apply(mode, true).is_err());
            std::fs::remove_file(d.join(".git/MERGE_HEAD")).unwrap();
            p.apply(mode, false).unwrap();
            assert_eq!(load(d).head, p.target);
        }
    }
}
