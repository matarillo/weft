use super::*;
use gpui_component::scroll::ScrollableElement;
use std::path::Path;
use ui::*;

pub struct Mode {
    pub target: String,
    pub include: bool,
}
pub fn publication(dir: &Path, head: &str) -> String {
    match git(
        dir,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(refname:short)",
            "--contains",
            head,
            "refs/remotes",
        ],
    ) {
        Ok(r) if !r.is_empty() => format!(
            "{} に存在します。更新後は強制プッシュが必要になる場合があります。",
            r.trim()
        ),
        Ok(_) if git(dir, &["remote"]).is_ok_and(|r| r.is_empty()) => String::new(),
        Ok(_)
            if git(dir, &["for-each-ref", "--count=1", "refs/remotes"])
                .is_ok_and(|s| !s.is_empty()) =>
        {
            String::new()
        }
        _ => "公開状況を確認できません。共有済みの場合は他の作業者に影響します。".into(),
    }
}
pub fn verify(dir: &Path, head: &str, warning: &str) -> git::Result<()> {
    let meta = PathBuf::from(git(dir, &["rev-parse", "--absolute-git-dir"])?.trim_end());
    if [
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
    ]
    .iter()
    .any(|p| meta.join(p).exists())
        || publication(dir, head) != warning
    {
        return Err(
            "進行中の操作またはリモートの状態が変わりました。更新して再確認してください。".into(),
        );
    }
    Ok(())
}
pub(crate) fn patch(
    dir: &Path,
    head: &str,
    parent: Option<&str>,
    include: bool,
    delta: bool,
) -> git::Result<String> {
    if delta && !include {
        return Ok("メッセージのみ更新します。".into());
    }
    let empty;
    let base = if delta {
        head
    } else if let Some(p) = parent {
        p
    } else {
        empty = git(dir, &["hash-object", "-w", "-t", "tree", "--stdin"])?;
        empty.trim()
    };
    let mut args = vec![
        "diff",
        "--stat",
        "--patch",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        base,
    ];
    args.push(if include { "--cached" } else { head });
    args.push("--");
    let data = git(dir, &args)?;
    Ok(if data.is_empty() {
        "ファイルの変更はありません。".into()
    } else {
        git::limit_preview(&data, false)
    })
}
pub struct Preview {
    title: Option<&'static str>,
    delta: bool,
    data: String,
}
impl Preview {
    pub fn reset(title: &'static str, data: String) -> Self {
        Self {
            title: Some(title),
            delta: false,
            data: if data.is_empty() {
                "追跡ファイルの差分はありません。".into()
            } else {
                data
            },
        }
    }

    pub fn view(&self, cx: &Cx) -> Div {
        row()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x14171c55))
            .justify_center()
            .child(
                col()
                    .w(relative(0.82))
                    .h(relative(0.84))
                    .bg(white())
                    .rounded_lg()
                    .shadow_lg()
                    .p_4()
                    .gap_3()
                    .child(
                        row()
                            .child(bold().child(self.title.unwrap_or("直前のコミットを修正")))
                            .children(
                                ["修正後の全体", "今回の変更のみ"]
                                    .into_iter()
                                    .enumerate()
                                    .filter(|_| self.title.is_none())
                                    .map(|(i, label)| {
                                        btn(cx, label, move |s, _, cx| s.preview_amend(i == 1, cx))
                                            .when(self.delta == (i == 1), primary)
                                    }),
                            )
                            .child(grow())
                            .child(btn(cx, "閉じる", |s, _, _| s.preview = None)),
                    )
                    .child(
                        mono()
                            .flex_1()
                            .min_h_0()
                            .id(("amend-patch", self.delta as usize))
                            .overflow_y_scrollbar()
                            .child(self.data.clone()),
                    ),
            )
    }
}
impl Weft {
    pub fn can_edit(&self) -> bool {
        self.repo.op.is_empty()
            && !self.repo.files.iter().any(|f| f.kind == 'U')
            && self.repo.log.iter().any(|c| c.id == self.repo.head)
    }
    pub fn edit(&mut self, include: bool, w: &mut Window, cx: &mut Cx) {
        if !self.can_edit() {
            return;
        }
        let c = self
            .repo
            .log
            .iter()
            .find(|c| c.id == self.repo.head)
            .unwrap();
        if self.amend.is_none() {
            self.draft = self.message.read(cx).value().to_string();
            let text = format!("{}\n\n{}", c.title, c.body);
            self.message.update(cx, |v, cx| v.set_value(text, w, cx));
        }
        self.amend = Some(Mode {
            target: c.id.clone(),
            include: include && self.repo.files.iter().any(|f| f.staged),
        });
        self.work.preview = false;
        self.changes = true;
        self.detail(cx);
        self.message.read(cx).focus_handle(cx).focus(w, cx);
    }
    pub fn commit_header(&self, cx: &Cx) -> Div {
        if !self.can_edit() {
            return bold().child("コミットメッセージ");
        }
        let mut header = col().flex_none().gap_1().child(
            row()
                .child(
                    btn(cx, "新規コミット", |s, w, cx| {
                        if s.amend.take().is_some() {
                            let draft = std::mem::take(&mut s.draft);
                            s.message.update(cx, |v, cx| v.set_value(draft, w, cx))
                        }
                    })
                    .when(self.amend.is_none(), primary),
                )
                .child(
                    btn(cx, "直前を修正", |s, w, cx| {
                        if s.amend.is_none() {
                            s.edit(true, w, cx)
                        }
                    })
                    .when(self.amend.is_some(), primary),
                ),
        );
        if let Some(mode) = &self.amend {
            let c = self.repo.log.iter().find(|c| c.id == mode.target).unwrap();
            header = header.child(
                div()
                    .truncate()
                    .bg(rgb(SEL))
                    .text_color(rgb(BLUE))
                    .px_2()
                    .child(format!("Amend   {}  {}", &c.id[..7], c.title)),
            );
            if !self.repo.publication.is_empty() {
                header = header.child(
                    small()
                        .bg(rgb(0xfff2db))
                        .child(self.repo.publication.clone()),
                )
            }
        }
        header
    }
    pub fn preview_amend(&mut self, delta: bool, cx: &mut Cx) {
        let Some(mode) = &self.amend else { return };
        let Some(c) = self.repo.log.iter().find(|c| c.id == mode.target) else {
            return;
        };
        let (head, parent, include, dir, index, branch) = (
            c.id.clone(),
            c.parents.first().cloned(),
            mode.include,
            self.repo.dir.clone(),
            self.repo.index.clone(),
            self.repo.branch.clone(),
        );
        self.busy = true;
        let task = cx.background_spawn(async move {
            sync::verify(&dir, &branch, &head, &index)?;
            patch(&dir, &head, parent.as_deref(), include, delta)
        });
        cx.spawn(async move |weak, cx| {
            let data = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                s.preview = Some(Preview {
                    title: None,
                    delta,
                    data: data.unwrap_or_else(|e| e),
                });
                cx.notify()
            });
        })
        .detach();
    }
}
