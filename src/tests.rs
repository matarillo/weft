use super::{
    diff, git,
    git::{File, Options, Repo},
    graph,
};
use git::Commit;
fn commit(id: &str, parents: &[&str]) -> Commit {
    Commit {
        id: id.into(),
        parents: parents.iter().map(|p| p.to_string()).collect(),
        ..Default::default()
    }
}
#[test]
fn main_keeps_left_lane_and_worktree_follows_head() {
    let repo = Repo {
        log: vec![
            commit("tip", &["merge"]),
            commit("merge", &["base", "topic"]),
            commit("topic", &["base"]),
            commit("base", &[]),
        ],
        head: "tip".into(),
        refs: vec![
            ("refs/heads/main".into(), "merge".into()),
            ("refs/heads/topic".into(), "topic".into()),
        ],
        files: vec![File::default()],
        ..Default::default()
    };
    let r = graph::layout(&repo, false, false);
    assert!(r[0].pending && r[1].head && r[2].merge);
    assert_eq!(r[0].lane.x, r[1].lane.x);
    assert_eq!(r[2].lane.x, 0);
    assert_eq!(r[4].lane.x, 0);
    assert_ne!(r[3].lane.x, 0);
}
#[test]
fn split_pairs_lines_and_restarts_numbers_at_hunk() {
    let data = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -4,3 +7,2 @@\n-old\n-extra\n+new\n same\n@@ -90 +100 @@\n-last\n+next\n";
    let lines = diff::parse(data, true);
    assert_eq!(lines.len(), 6);
    assert_eq!((lines[1].old, lines[1].new), (4, 7));
    assert_eq!(lines[1].right.as_deref(), Some("+new"));
    assert_eq!((lines[2].old, lines[2].new), (5, 0));
    assert_eq!((lines[5].old, lines[5].new), (90, 100));
    assert_eq!(diff::parse(data, false).len(), 8);
}
#[test]
fn repository_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let run = |args: &[&str]| git(dir, args).unwrap();
    run(&["init", "-b", "main"]);
    run(&["config", "user.name", "開発者"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "commit.gpgSign", "false"]);
    run(&["config", "core.hooksPath", "no-hooks"]);
    let load = || Repo::load(dir, &Options::default()).unwrap();
    assert!(load().log.is_empty());
    let path = "日本語 [1].txt";
    std::fs::write(dir.join(path), "hello\n").unwrap();
    assert_eq!(load().files[0].kind, '?');
    run(&["add", "--", path]);
    run(&["commit", "-m", "初回\n\n複数行\n本文"]);
    let repo = load();
    assert_eq!(repo.log[0].body, "複数行\n本文");
    let changed = git::changed(dir, &repo.head).unwrap();
    assert_eq!(changed[0].path, path);
    assert_eq!(changed[0].kind, 'A');
    assert!(
        git::patch(dir, &repo.head, &changed[0], false)
            .unwrap()
            .contains("+hello")
    );
    std::fs::write(dir.join(path), "staged\n").unwrap();
    run(&["add", "--", path]);
    std::fs::write(dir.join(path), "unstaged\n").unwrap();
    let preview =
        |include, delta| super::amend::patch(dir, &repo.head, None, include, delta).unwrap();
    assert!(preview(false, false).contains("+hello"));
    assert!(preview(true, true).contains("-hello"));
    assert!(preview(true, false).contains("+staged"));
    assert!(!preview(true, false).contains("+unstaged"));
    run(&["update-ref", "refs/remotes/origin/main", &repo.head]);
    assert!(super::amend::publication(dir, &repo.head).contains("origin/main"));
    assert!(super::amend::verify(dir, &repo.head, "").is_err());
    let tree = run(&["rev-parse", "HEAD^{tree}"]);
    run(&["commit", "--amend", "--only", "-m", "修正"]);
    assert_eq!(run(&["rev-parse", "HEAD^{tree}"]), tree);
    let repo = load();
    assert_eq!(repo.log[0].title, "修正");
    assert_eq!(repo.files.len(), 2);
    for f in &repo.files {
        let data = git::patch(dir, "", f, false).unwrap();
        assert!(data.contains(if f.staged { "+staged" } else { "+unstaged" }));
    }
    run(&["restore", "--staged", "--", path]);
    assert_eq!(load().files.len(), 1);
    std::fs::write(dir.join(path), "included\n").unwrap();
    run(&["add", "--", path]);
    std::fs::write(dir.join(path), "still local\n").unwrap();
    run(&["commit", "--amend", "-m", "ファイルも修正"]);
    let amended = load();
    assert_eq!(amended.files.len(), 1);
    assert!(!amended.files[0].staged);
    assert_eq!(run(&["show", &format!("HEAD:{path}")]).trim(), "included");
    assert_eq!(run(&["rev-list", "--count", "HEAD"]).trim(), "1");
}
