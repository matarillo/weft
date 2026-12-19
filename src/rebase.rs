use crate::{amend, git, reset, sync};
use git::Result;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Plan {
    pub branch: String,
    pub head: String,
    pub target: String,
    pub onto: String,
    pub base: String,
    pub commits: Vec<String>,
    pub warning: String,
    stamp: String,
}
impl Plan {
    pub fn load(dir: &Path, branch: &str, head: &str, target: &str) -> Result<Self> {
        if head.is_empty()
            || branch.is_empty()
            || branch == "HEAD"
            || git(dir, &["symbolic-ref", "-q", "--short", "HEAD"])
                .unwrap_or_default()
                .trim()
                != branch
            || git(dir, &["rev-parse", "--verify", "HEAD"])?.trim() != head
        {
            return Err("現在のローカルブランチと HEAD を確認してください。".into());
        }
        let stamp = sync::stamp(dir)?;
        if !git(
            dir,
            &[
                "status",
                "--porcelain=v1",
                "-uall",
                "--ignore-submodules=none",
            ],
        )?
        .is_empty()
        {
            return Err("作業中の変更をコミットまたは退避してください。".into());
        }
        let onto = git(
            dir,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{target}^{{commit}}"),
            ],
        )?
        .trim()
        .to_owned();
        let base = git(dir, &["merge-base", head, &onto])
            .map_err(|_| "共通の祖先が見つかりません。")?
            .trim()
            .to_owned();
        if base == onto {
            return Err("このコミットはすでに取り込み済みです。".into());
        }
        let range = format!("{onto}..{head}");
        if !git(dir, &["rev-list", "--merges", "-1", &range])?.is_empty() {
            return Err("再適用する範囲にマージコミットがあります。".into());
        }
        let history = git(
            dir,
            &[
                "log",
                "--no-show-signature",
                "--reverse",
                "--format=%H %s",
                &range,
            ],
        )?;
        let warning = if let Some(first) = history.split_whitespace().next() {
            amend::publication(dir, first)
        } else {
            String::new()
        };
        // A linear replay means a remote containing any candidate also contains the first.
        amend::verify(dir, head, &amend::publication(dir, head))?;
        if let Some(path) = reset::obstacles(dir, &onto)?.first() {
            return Err(format!(
                "取り込み先と衝突するファイルを移動してください。 {path}"
            ));
        }
        let commits = history
            .lines()
            .filter_map(|line| {
                let (id, title) = line.split_once(' ')?;
                Some(format!("{}  {title}", &id[..7]))
            })
            .collect();
        Ok(Self {
            branch: branch.into(),
            head: head.into(),
            target: target.into(),
            onto,
            base,
            commits,
            warning,
            stamp,
        })
    }
    pub fn start(&self, dir: &Path) -> Result<String> {
        let plan = Self::load(dir, &self.branch, &self.head, &self.target)?;
        if plan.onto != self.onto
            || plan.warning != self.warning
            || plan.stamp != self.stamp
            || sync::stamp(dir)? != self.stamp
        {
            return Err(STALE.into());
        }
        let backup = format!(
            "refs/weft/recovery/{}-Rebase/head",
            jiff::Timestamp::now().as_nanosecond()
        );
        git(dir, &["update-ref", &backup, &self.head, ""])?;
        git(
            dir,
            &[
                "rebase",
                "--merge",
                "--no-rebase-merges",
                "--no-update-refs",
                "--no-autostash",
                "--no-fork-point",
                &self.onto,
            ],
        )?;
        Ok(format!(
            "{} を {} の上にリベースしました。",
            self.branch,
            &self.onto[..7]
        ))
    }
}
const STALE: &str = "作業状態が変わりました。更新して再確認してください。";
#[derive(Debug, Clone)]
pub struct Progress {
    pub label: String,
    pub id: String,
    token: String,
}
impl Progress {
    pub fn resume(&self, dir: &Path, action: &str, stamp: &str) -> Result<String> {
        if progress(dir).is_none_or(|p| p.token != self.token)
            || sync::stamp(dir)? != stamp
            || (action == "--skip" && self.id.is_empty())
        {
            return Err(STALE.into());
        }
        git(dir, &["rebase", action])
    }
}
pub fn progress(dir: &Path) -> Option<Progress> {
    let meta = PathBuf::from(
        git(dir, &["rev-parse", "--absolute-git-dir"])
            .ok()?
            .trim_end(),
    );
    let (folder, current, total) = [
        ("rebase-merge", "msgnum", "end"),
        ("rebase-apply", "next", "last"),
    ]
    .into_iter()
    .find(|(p, _, _)| meta.join(p).is_dir())?;
    let read = |p: &str| {
        std::fs::read_to_string(meta.join(folder).join(p))
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let n = read(current);
    let count = read(total);
    let id = git(dir, &["rev-parse", "--verify", "REBASE_HEAD"])
        .unwrap_or_default()
        .trim()
        .to_owned();
    let title = if id.is_empty() {
        String::new()
    } else {
        git(
            dir,
            &["log", "-1", "--no-show-signature", "--format=%s", &id],
        )
        .unwrap_or_default()
    };
    let label = if n.is_empty() || count.is_empty() {
        title.trim().into()
    } else {
        format!("{n} / {count}  {}", title.trim())
    };
    let token = format!(
        "{} {} {} {n} {count} {id}",
        read("orig-head"),
        read("onto"),
        read("head-name")
    );
    Some(Progress { label, id, token })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn commit(dir: &Path, path: &str, value: &str) {
        std::fs::write(dir.join(path), value).unwrap();
        git(dir, &["add", path]).unwrap();
        git(dir, &["commit", "-m", value]).unwrap();
    }
    fn fixture() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "test"],
            &["config", "user.email", "test@example.com"],
            &["config", "commit.gpgSign", "false"],
            &["config", "core.hooksPath", "no-hooks"],
            &["config", "rebase.updateRefs", "true"],
            &["config", "rebase.autoStash", "true"],
            &["config", "rerere.enabled", "false"],
        ] {
            git(d, args).unwrap();
        }
        commit(d, "a", "base");
        git(d, &["branch", "feature"]).unwrap();
        commit(d, "a", "upstream");
        git(d, &["switch", "feature"]).unwrap();
        tmp
    }
    fn oid(dir: &Path, name: &str) -> String {
        git(dir, &["rev-parse", name]).unwrap().trim().into()
    }
    fn plan(dir: &Path) -> Result<Plan> {
        Plan::load(dir, "feature", &oid(dir, "HEAD"), "refs/heads/main")
    }
    #[test]
    fn fast_forward_and_reject_stale_preview() {
        let tmp = fixture();
        let d = tmp.path();
        let p = plan(d).unwrap();
        assert!(p.commits.is_empty());
        std::fs::write(d.join("new"), "untracked").unwrap();
        assert!(p.start(d).is_err());
        std::fs::remove_file(d.join("new")).unwrap();
        git(d, &["branch", "-f", "main", "HEAD"]).unwrap();
        assert!(p.start(d).is_err());
        git(d, &["branch", "-f", "main", &p.onto]).unwrap();
        plan(d).unwrap().start(d).unwrap();
        assert_eq!(oid(d, "HEAD"), p.onto);
        assert!(plan(d).is_err());
    }
    #[test]
    fn replay_preserves_other_refs_and_recovery() {
        let tmp = fixture();
        let d = tmp.path();
        commit(d, "b", "first");
        let original = oid(d, "HEAD");
        git(d, &["branch", "other"]).unwrap();
        git(d, &["update-ref", "refs/remotes/origin/feature", "HEAD"]).unwrap();
        commit(d, "c", "second");
        let p = plan(d).unwrap();
        assert_eq!(p.commits.len(), 2);
        assert!(p.warning.contains("origin/feature"));
        p.start(d).unwrap();
        assert_eq!(oid(d, "HEAD~2"), p.onto);
        assert_eq!(oid(d, "main"), p.onto);
        assert_eq!(oid(d, "other"), original);
        assert_eq!(
            git(
                d,
                &[
                    "for-each-ref",
                    "--format=%(objectname)",
                    "refs/weft/recovery"
                ]
            )
            .unwrap()
            .trim(),
            p.head
        );
    }
    #[test]
    fn reject_merge_and_detached_head() {
        let tmp = fixture();
        let d = tmp.path();
        git(d, &["switch", "-c", "side"]).unwrap();
        commit(d, "b", "second");
        git(d, &["switch", "feature"]).unwrap();
        git(d, &["merge", "--no-ff", "-m", "merge", "side"]).unwrap();
        assert!(plan(d).unwrap_err().contains("マージ"));
        git(d, &["switch", "--detach"]).unwrap();
        assert!(plan(d).is_err());
    }
    #[test]
    fn conflict_can_resume_after_reloading() {
        for action in ["--abort", "--skip", "--continue"] {
            let tmp = fixture();
            let d = tmp.path();
            commit(d, "a", "feature");
            let p = plan(d).unwrap();
            assert!(p.start(d).is_err());
            let paused = progress(d).unwrap();
            assert_eq!(paused.id, p.head);
            assert!(paused.label.contains("1 / 1"));
            if action == "--continue" {
                let stamp = sync::stamp(d).unwrap();
                std::fs::write(d.join("a"), "resolved").unwrap();
                git(d, &["add", "a"]).unwrap();
                assert!(paused.resume(d, "--skip", &stamp).is_err());
            }
            progress(d)
                .unwrap()
                .resume(d, action, &sync::stamp(d).unwrap())
                .unwrap();
            assert!(progress(d).is_none());
            match action {
                "--abort" => assert_eq!(oid(d, "feature"), p.head),
                "--skip" => assert_eq!(oid(d, "feature"), p.onto),
                _ => assert_eq!(oid(d, "feature^"), p.onto),
            }
        }
    }
}
