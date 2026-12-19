use super::*;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
    time::Duration,
};

pub fn stamp(dir: &Path) -> git::Result<String> {
    // Porcelain alone doesn't change when an already modified file is saved again.
    let status = git(
        dir,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--no-renames",
            "-uall",
        ],
    )?;
    let refs = git(dir, &["for-each-ref", "--format=%(refname) %(objectname)"])?;
    let mut hasher = DefaultHasher::new();
    status.hash(&mut hasher);
    refs.hash(&mut hasher);
    for line in status.split_terminator('\0') {
        let path = match line.as_bytes().first() {
            Some(b'1') => line.splitn(9, ' ').nth(8),
            Some(b'u') => line.splitn(11, ' ').nth(10),
            Some(b'?') => line.get(2..),
            _ => None,
        };
        if let Some(path) = path
            && let Ok(meta) = dir.join(path).symlink_metadata()
        {
            meta.len().hash(&mut hasher);
            meta.modified().ok().hash(&mut hasher);
        }
    }
    Ok(hasher.finish().to_string())
}

pub fn verify(dir: &Path, branch: &str, head: &str, index: &str) -> git::Result<()> {
    let current =
        git(dir, &["symbolic-ref", "-q", "--short", "HEAD"]).unwrap_or_else(|_| "HEAD".into());
    let tip = git(dir, &["rev-parse", "--verify", "HEAD"]).unwrap_or_default();
    if current.trim() != branch
        || tip.trim() != head
        || git(dir, &["ls-files", "--stage", "-z"])? != index
    {
        return Err("ブランチ、HEAD またはステージ内容が変わりました。再確認してください。".into());
    }
    Ok(())
}

fn push_plan(dir: &Path, branch: &str, head: &str) -> git::Result<Dialog> {
    if branch.is_empty() || branch == "HEAD" || head.is_empty() {
        return Err("コミットのあるローカルブランチを選択してください".into());
    }
    let local = format!("refs/heads/{branch}");
    let upstream = git(
        dir,
        &[
            "for-each-ref",
            "--format=%(upstream:remotename)%00%(upstream:remoteref)",
            &local,
        ],
    )?;
    let (remote, target) = upstream.trim_end().split_once('\0').unwrap_or_default();
    let first = remote.is_empty();
    let (remote, target) = if first {
        ("origin", local.as_str())
    } else {
        (remote, target)
    };
    if remote.starts_with('-') || remote == "." || !target.starts_with("refs/heads/") {
        return Err("プッシュ先の設定を確認してください。".into());
    }
    let urls = git(dir, &["remote", "get-url", "--push", "--all", remote])?;
    if urls.lines().count() != 1 {
        return Err("複数の送信先が設定されています。個別に確認してください。".into());
    }
    let url = urls.trim_end();
    if url.starts_with('-') {
        return Err("送信先を確認してください。".into());
    }
    let remote_tip = git(dir, &["ls-remote", "--refs", url, target])?;
    let tip = remote_tip
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(_, name)| *name == target)
        .map(|(id, _)| id);
    let range = if let Some(tip) = tip {
        git(dir, &["merge-base", "--is-ancestor", tip, head]).map_err(|_| {
            "送信先に未取得または分岐した変更があります。フェッチして履歴を確認してください。"
                .to_string()
        })?;
        format!("{tip}..{head}")
    } else {
        head.into()
    };
    let count = git(dir, &["rev-list", "--count", &range, "--"])?;
    let log = git(dir, &["log", "-100", "--format=%h  %s", &range, "--"])?;
    let note = format!(
        "{branch} → {remote}/{}\n{}{} 件（先頭100件まで）\n\n{log}",
        &target[11..],
        if first {
            "上流を設定します。\n"
        } else {
            ""
        },
        count.trim()
    );
    let mut args = vec!["push".into()];
    if first {
        args.push("--set-upstream".into())
    }
    args.extend([remote.into(), format!("{local}:{target}")]);
    Ok(Dialog {
        title: "プッシュの確認".into(),
        args,
        note,
        push_url: Some(url.into()),
    })
}

pub fn verify_push_target(dir: &Path, args: &[&str], preview_url: Option<&str>) -> git::Result<()> {
    let [.., remote, _] = args else {
        return Err("送信先がありません".into());
    };
    let current = git(dir, &["remote", "get-url", "--push", "--all", remote])?;
    if Some(current.trim_end()) != preview_url {
        return Err("プッシュ先が変更されました。再確認してください。".into());
    }
    Ok(())
}

impl Weft {
    pub fn start_watch(&self, cx: &mut Cx) {
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let Ok(state) = weak.read_with(cx, |s, _| {
                    (!s.busy && s.dialog.is_none() && !s.has_overlay() && !s.repo.stamp.is_empty())
                        .then(|| (s.repo.dir.clone(), s.repo.stamp.clone(), s.epoch))
                }) else {
                    break;
                };
                let Some((dir, baseline, epoch)) = state else {
                    continue;
                };
                let next = cx
                    .background_executor()
                    .spawn(async move { stamp(&dir) })
                    .await;
                if next.is_ok_and(|stamp| stamp != baseline) {
                    let _ = weak.update(cx, |s, cx| {
                        if !s.busy
                            && s.dialog.is_none()
                            && !s.has_overlay()
                            && s.epoch == epoch
                            && s.repo.stamp == baseline
                        {
                            s.refresh(cx);
                        }
                    });
                }
            }
        })
        .detach();
    }

    pub fn preview_push(&mut self, cx: &mut Cx) {
        let (dir, branch, head) = (
            self.repo.dir.clone(),
            self.repo.branch.clone(),
            self.repo.head.clone(),
        );
        self.busy = true;
        self.status = "プッシュ先を確認中…".into();
        let job = cx.background_spawn(async move { push_plan(&dir, &branch, &head) });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                s.status.clear();
                s.error = false;
                match result {
                    Ok(d) => s.dialog = Some(d),
                    Err(e) => {
                        s.error = true;
                        s.status = e;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn pull_dialog(&mut self) {
        self.pull_mode = 0;
        self.autostash = false;
        self.ask(
            "プル",
            &["pull", "--ff-only"],
            &format!("{} ← {}", self.repo.branch, self.repo.tracking),
        );
    }
    pub fn update_pull(&mut self) {
        if let Some(d) = &mut self.dialog {
            d.args = vec![
                "pull".into(),
                ["--ff-only", "--no-rebase", "--rebase"][self.pull_mode].into(),
            ];
            if self.pull_mode == 1 {
                d.args.push("--ff".into());
            }
            if self.autostash {
                d.args.push("--autostash".into());
            }
        }
    }
}

#[cfg(test)]
#[path = "sync_tests.rs"]
mod tests;
