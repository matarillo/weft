use super::*;
use std::fs;

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for args in [
        &["init", "-b", "main"][..],
        &["config", "user.name", "Weft"],
        &["config", "user.email", "weft@example.test"],
        &["config", "commit.gpgSign", "false"],
        &["config", "core.hooksPath", "no-hooks"],
    ] {
        git(dir, args).unwrap();
    }
    fs::write(dir.join("日本 語.txt"), "one\n").unwrap();
    git(dir, &["add", "."]).unwrap();
    git(dir, &["commit", "-m", "base"]).unwrap();
    temp
}
#[test]
fn detects_same_head_branch_and_changed_index() {
    let temp = fixture();
    let dir = temp.path();
    let repo = Repo::load(dir, &Options::default()).unwrap();
    let check = || verify(dir, &repo.branch, &repo.head, &repo.index);
    check().unwrap();
    git(dir, &["switch", "-c", "same-tip"]).unwrap();
    assert!(check().is_err());
    git(dir, &["switch", "main"]).unwrap();
    check().unwrap();
    fs::write(dir.join("日本 語.txt"), "two\nthree\n").unwrap();
    let modified = stamp(dir).unwrap();
    assert_ne!(modified, repo.stamp);
    fs::write(dir.join("日本 語.txt"), "two\n").unwrap();
    assert_ne!(modified, stamp(dir).unwrap());
    git(dir, &["add", "."]).unwrap();
    assert!(check().is_err());
    let staged = Repo::load(dir, &Options::default()).unwrap();
    assert_eq!(staged.files[0].stats, "+1  −1");
    git(dir, &["commit", "-m", "updated"]).unwrap();
    assert!(verify(dir, "main", &repo.head, &staged.index).is_err());
}

#[test]
fn previews_local_bare_remote_and_differently_named_upstream() {
    let temp = fixture();
    let dir = temp.path();
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "--bare"]).unwrap();
    git(
        dir,
        &["remote", "add", "origin", remote.path().to_str().unwrap()],
    )
    .unwrap();
    let head = || git(dir, &["rev-parse", "HEAD"]).unwrap().trim().to_string();
    let plan = push_plan(dir, "main", &head()).unwrap();
    assert_eq!(
        plan.args,
        [
            "push",
            "--set-upstream",
            "origin",
            "refs/heads/main:refs/heads/main"
        ]
    );
    assert!(plan.note.contains("base"));
    git(
        dir,
        &["push", "-u", "origin", "main:refs/heads/integration"],
    )
    .unwrap();
    git(dir, &["commit", "--allow-empty", "-m", "new-only"]).unwrap();
    let plan = push_plan(dir, "main", &head()).unwrap();
    assert_eq!(
        plan.args,
        ["push", "origin", "refs/heads/main:refs/heads/integration"]
    );
    assert!(plan.note.contains("new-only"));
    assert!(!plan.note.contains("base"));
    assert!(push_plan(dir, "HEAD", &head()).is_err());
    let args = plan.args.iter().map(String::as_str).collect::<Vec<_>>();
    verify_push_target(dir, &args, plan.push_url.as_deref()).unwrap();
    git(
        dir,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "different-location",
        ],
    )
    .unwrap();
    assert!(verify_push_target(dir, &args, plan.push_url.as_deref()).is_err());
}
