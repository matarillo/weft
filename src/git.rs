use std::{
    path::{Path, PathBuf},
    process::Command,
};
pub type Result<T> = std::result::Result<T, String>;

pub(crate) fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .args([
            "--literal-pathspecs",
            "-c",
            "color.ui=false",
            "-c",
            "core.quotepath=false",
        ])
        .args(args);
    cmd
}
pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = command(dir, args).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()
            + " "
            + String::from_utf8_lossy(&out.stdout).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
#[derive(Default, Debug)]
pub struct Commit {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    pub date: String,
    pub short_date: String,
    pub title: String,
    pub body: String,
}
#[derive(Clone, Default, Debug)]
pub struct File {
    pub path: String,
    pub kind: char,
    pub staged: bool,
    pub stats: String,
}
#[derive(Default)]
pub struct Repo {
    pub dir: PathBuf,
    pub head: String,
    pub branch: String,
    pub refs: Vec<(String, String)>,
    pub log: Vec<Commit>,
    pub files: Vec<File>,
    pub stashes: Vec<crate::stash::Entry>,
    pub tracking: String,
    pub op: String,
    pub rebase: Option<crate::rebase::Progress>,
    pub index: String,
    pub stamp: String,
    pub publication: String,
}
#[derive(Default, Clone)]
pub struct Options {
    pub local: bool,
    pub first: bool,
    pub filter: String,
    pub limit: usize,
}
impl Repo {
    pub fn load(dir: &Path, opt: &Options) -> Result<Self> {
        let root = PathBuf::from(git(dir, &["rev-parse", "--show-toplevel"])?.trim_end());
        let dir = &root;
        let stamp = crate::sync::stamp(dir)?;
        let head = git(dir, &["rev-parse", "--verify", "HEAD"])
            .unwrap_or_default()
            .trim()
            .to_owned();
        let branch = git(dir, &["symbolic-ref", "-q", "--short", "HEAD"])
            .unwrap_or_else(|_| "HEAD".into())
            .trim()
            .to_owned();
        let refs: Vec<_> = git(
            dir,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname) %(*objectname)",
                "refs/heads",
                "refs/remotes",
                "refs/tags",
            ],
        )?
        .lines()
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            let name = p.next()?;
            if name.ends_with("/HEAD") {
                return None;
            }
            Some((name.to_owned(), p.next_back()?.to_owned()))
        })
        .collect();
        let mut log = vec![];
        let today = jiff::Zoned::now().date();
        let yesterday = today.yesterday().unwrap().strftime("%Y/%m/%d").to_string();
        let today = today.strftime("%Y/%m/%d").to_string();
        if !head.is_empty() || !refs.is_empty() {
            let limit = format!("-n{}", opt.limit.max(1000));
            let mut args = vec![
                "log",
                "--date-order",
                "--no-show-signature",
                "-z",
                "--format=%H%x00%P%x00%an%x00%ae%x00%ad%x00%s%x00%b",
                "--date=format-local:%Y/%m/%d %H:%M",
                &limit,
            ];
            if opt.first {
                args.push("--first-parent")
            }
            if !opt.filter.is_empty() {
                args.push(&opt.filter)
            } else {
                args.push("--branches");
                if !opt.local {
                    args.push("--remotes")
                }
                if !head.is_empty() {
                    args.push("HEAD")
                }
            }
            args.push("--");
            let data = git(dir, &args)?;
            let fields: Vec<_> = data.split_terminator('\0').collect();
            for f in fields.as_chunks::<7>().0 {
                log.push(Commit {
                    id: f[0].into(),
                    parents: f[1].split_whitespace().map(String::from).collect(),
                    author: f[2].into(),
                    email: f[3].into(),
                    date: f[4].into(),
                    short_date: if f[4].starts_with(&today) {
                        f[4][11..].into()
                    } else if f[4].starts_with(&yesterday) {
                        format!("昨日 {}", &f[4][11..])
                    } else {
                        f[4][5..10].into()
                    },
                    title: f[5].into(),
                    body: f[6].trim_end().into(),
                });
            }
        }
        let index = git(dir, &["ls-files", "--stage", "-z"])?;
        let status = git(
            dir,
            &["status", "--porcelain=v1", "-z", "--no-renames", "-uall"],
        )?;
        let mut files = vec![];
        for line in status.split_terminator('\0') {
            let (xy, path) = line.split_at(3);
            if xy.contains('U') || matches!(xy, "AA " | "DD ") {
                files.push(File {
                    path: path.into(),
                    kind: 'U',
                    ..Default::default()
                });
                continue;
            }
            for (i, kind) in xy.chars().take(2).enumerate() {
                if kind != ' ' && !(i == 0 && kind == '?') {
                    files.push(File {
                        path: path.into(),
                        kind,
                        staged: i == 0,
                        stats: String::new(),
                    })
                }
            }
        }
        for staged in [false, true] {
            if !files
                .iter()
                .any(|f| f.staged == staged && !matches!(f.kind, '?' | 'U'))
            {
                continue;
            }
            let mut args = vec!["diff", "--no-renames", "--no-ext-diff", "--numstat", "-z"];
            if staged {
                args.push("--cached");
            }
            let data = git(dir, &args)?;
            let stats: std::collections::HashMap<_, _> = data
                .split_terminator('\0')
                .filter_map(|entry| {
                    let mut fields = entry.splitn(3, '\t');
                    let (a, b, path) = (fields.next()?, fields.next()?, fields.next()?);
                    Some((
                        path,
                        if a == "-" {
                            "バイナリ".into()
                        } else {
                            format!("+{a}  −{b}")
                        },
                    ))
                })
                .collect();
            for f in files.iter_mut().filter(|f| f.staged == staged) {
                if let Some(stat) = stats.get(f.path.as_str()) {
                    f.stats = stat.clone();
                }
            }
        }
        let tracking = git(
            dir,
            &[
                "for-each-ref",
                "--format=%(upstream:short) %(upstream:track)",
                &format!("refs/heads/{branch}"),
            ],
        )?
        .trim()
        .to_owned();
        let stashes = crate::stash::list(dir)?;
        let op = operation(dir)?;
        let publication = if head.is_empty() {
            String::new()
        } else {
            crate::amend::publication(dir, &head)
        };
        Ok(Self {
            publication,
            rebase: if op == "rebase" {
                crate::rebase::progress(dir)
            } else {
                None
            },
            dir: root,
            head,
            branch,
            refs,
            log,
            files,
            stashes,
            tracking,
            op,
            index,
            stamp,
        })
    }
}
pub fn operation(dir: &Path) -> Result<String> {
    let meta = PathBuf::from(git(dir, &["rev-parse", "--absolute-git-dir"])?.trim_end());
    Ok([
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ]
    .into_iter()
    .find(|(p, _)| meta.join(p).exists())
    .map_or("", |(_, op)| op)
    .into())
}
pub fn changed(dir: &Path, id: &str) -> Result<Vec<File>> {
    let stats = git(
        dir,
        &[
            "show",
            "--format=",
            "--no-ext-diff",
            "--no-renames",
            "--diff-merges=first-parent",
            "--numstat",
            "-z",
            id,
            "--",
        ],
    )?;
    let names = git(
        dir,
        &[
            "show",
            "--format=",
            "--no-ext-diff",
            "--no-renames",
            "--diff-merges=first-parent",
            "--name-status",
            "-z",
            id,
            "--",
        ],
    )?;
    let mut result = vec![];
    let mut fields = names.split_terminator('\0');
    for stat in stats.split_terminator('\0') {
        let mut p = stat.splitn(3, '\t');
        let stats = format!("+{}  −{}", p.next().unwrap_or(""), p.next().unwrap_or(""));
        let kind = fields.next().and_then(|s| s.chars().next()).unwrap_or('M');
        if let Some(path) = fields.next() {
            result.push(File {
                path: path.into(),
                kind,
                stats,
                ..Default::default()
            })
        }
    }
    Ok(result)
}
pub fn patch(dir: &Path, id: &str, f: &File, ignore: bool) -> Result<String> {
    if f.kind == '?' {
        use std::io::Read;
        let path = dir.join(&f.path);
        if !path.is_file() || path.is_symlink() {
            return Ok("プレビューなし".into());
        }
        let mut data = vec![];
        std::fs::File::open(path)
            .and_then(|s| s.take(512001).read_to_end(&mut data))
            .map_err(|e| e.to_string())?;
        if data.contains(&0) {
            return Ok("バイナリファイル".into());
        }
        let omitted = data.len() > 512000;
        data.truncate(512000);
        return Ok(limit_preview(
            &format!(
                "@@ -0,0 +1 @@\n+{}",
                String::from_utf8_lossy(&data)
                    .trim_end_matches('\n')
                    .replace('\n', "\n+")
            ),
            omitted,
        ));
    }
    let mut args = if id.is_empty() {
        vec!["diff"]
    } else {
        vec!["show", "--format=", "--diff-merges=first-parent", id]
    };
    if f.staged {
        args.push("--cached")
    }
    if ignore {
        args.push("-w")
    }
    args.extend([
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--",
        &f.path,
    ]);
    bounded_patch(dir, &args)
}
pub(crate) fn bounded_patch(dir: &Path, args: &[&str]) -> Result<String> {
    use std::{io::Read, process::Stdio};
    const LIMIT: usize = 8 * 1024 * 1024;
    let mut child = command(dir, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stderr = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut error = String::new();
        let _ = stderr.read_to_string(&mut error);
        error
    });
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .unwrap()
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes);
    let omitted = bytes.len() > LIMIT;
    if omitted || read.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let error = errors.join().unwrap_or_default();
    read.map_err(|e| e.to_string())?;
    if !omitted && !status.success() {
        return Err(error);
    }
    bytes.truncate(LIMIT);
    Ok(limit_preview(&String::from_utf8_lossy(&bytes), omitted))
}

pub(crate) fn limit_preview(data: &str, mut omitted: bool) -> String {
    let mut result = String::new();
    for (i, line) in data.split_terminator('\n').enumerate() {
        if i >= 49999 {
            omitted = true;
            break;
        }
        if let Some((end, _)) = line.char_indices().nth(2000) {
            result.push_str(&line[..end]);
            result.push('…');
            omitted = true;
        } else {
            result.push_str(line);
        }
        result.push('\n');
    }
    if omitted {
        result.insert_str(
            0,
            "【プレビューを一部省略】ファイル単位の操作には省略部分も含まれます。\n",
        );
    }
    result
}
