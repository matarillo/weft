use super::*;
use gpui_component::scroll::ScrollableElement;
use ui::*;

pub enum Form {
    Branch(String),
    Start(rebase::Plan),
    Dirty,
    Resume { action: &'static str, patch: String },
}

impl Weft {
    pub fn plan_rebase(&mut self, target: String, cx: &mut Cx) {
        self.menu = None;
        if self.busy {
            return;
        }
        if !self.can_reset() {
            self.error = true;
            self.status = "進行中の操作を完了し、ローカルブランチを選択してください。".into();
        } else if !self.repo.files.is_empty() {
            self.rebase_form = Some(Form::Dirty);
        } else {
            self.prepare_rebase(target, false, cx);
        }
    }
    fn prepare_rebase(&mut self, target: String, fetch: bool, cx: &mut Cx) {
        let dir = self.repo.dir.clone();
        let branch = self.repo.branch.clone();
        let head = self.repo.head.clone();
        self.load_rebase(
            move || {
                if fetch {
                    git(&dir, &["fetch", "--all"])?;
                }
                rebase::Plan::load(&dir, &branch, &head, &target).map(Form::Start)
            },
            cx,
        );
    }
    fn load_rebase(
        &mut self,
        load: impl FnOnce() -> git::Result<Form> + Send + 'static,
        cx: &mut Cx,
    ) {
        self.busy = true;
        self.status = "リベースの対象を確認中…".into();
        let task = cx.background_spawn(async move { load() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                s.status.clear();
                s.error = result.is_err();
                match result {
                    Ok(form) => s.rebase_form = Some(form),
                    Err(e) => s.status = e,
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn review_rebase(&mut self, action: &'static str, cx: &mut Cx) {
        let Some(p) = self.repo.rebase.as_ref() else {
            return;
        };
        if action != "--skip" {
            self.rebase_form = Some(Form::Resume {
                action,
                patch: String::new(),
            });
            return;
        }
        let dir = self.repo.dir.clone();
        let id = p.id.clone();
        self.load_rebase(
            move || {
                let patch = git::bounded_patch(
                    &dir,
                    &[
                        "show",
                        "--no-show-signature",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--stat",
                        "--patch",
                        &id,
                        "--",
                    ],
                )?;
                Ok(Form::Resume { action, patch })
            },
            cx,
        );
    }
    fn apply_rebase(&mut self, cx: &mut Cx) {
        let task: LocalTask = match self.rebase_form.take() {
            Some(Form::Start(plan)) => {
                self.opt.filter.clear();
                Box::new(move |dir| plan.start(dir))
            }
            Some(Form::Resume { action, .. }) => {
                let Some(p) = self.repo.rebase.clone() else {
                    return;
                };
                let stamp = self.repo.stamp.clone();
                Box::new(move |dir| p.resume(dir, action, &stamp))
            }
            _ => return,
        };
        self.execute_task(vec![], false, None, Some(task), cx);
    }
    pub fn rebase_banner(&self, cx: &Cx) -> Div {
        let count = self.repo.files.iter().filter(|f| f.kind == 'U').count();
        let progress = self.repo.rebase.as_ref();
        let label = progress.map_or("", |p| &p.label);
        col()
            .flex_none()
            .p_2()
            .gap_1()
            .bg(rgb(0xfff2db))
            .child(
                row()
                    .child(grow().child(format!("リベース中  {label}")))
                    .child(small().child(format!("未解決 {count} 件"))),
            )
            .child(
                row()
                    .when(count == 0 && progress.is_some(), |e| {
                        e.child(primary(btn(cx, "続行", |s, _, cx| {
                            s.review_rebase("--continue", cx)
                        })))
                    })
                    .when(progress.is_some(), |e| {
                        e.child(btn(cx, "中止…", |s, _, cx| {
                            s.review_rebase("--abort", cx)
                        }))
                    })
                    .when(progress.is_some_and(|p| !p.id.is_empty()), |e| {
                        e.child(btn(cx, "スキップ…", |s, _, cx| {
                            s.review_rebase("--skip", cx)
                        }))
                    }),
            )
    }
    pub fn rebase_view(&self, form: &Form, cx: &Cx) -> Div {
        let mut body = col().gap_2().flex_none();
        let mut footer = row()
            .flex_none()
            .child(btn(cx, "キャンセル", |s, _, _| s.rebase_form = None))
            .child(grow());
        let title = match form {
            Form::Branch(target) => {
                let short = target.trim_start_matches("refs/heads/").to_string();
                let target = target.clone();
                body = body.child(format!("現在のブランチ　{}", self.repo.branch));
                let label = short.clone();
                footer = footer
                    .child(btn(
                        cx,
                        "このブランチに切り替え…",
                        move |s, _, _| {
                            s.rebase_form = None;
                            s.ask("ブランチを切り替え", &["switch", "--", &short], &short)
                        },
                    ))
                    .when(self.can_reset(), |e| {
                        e.child(btn(
                            cx,
                            "現在のブランチをここにリベース…",
                            move |s, _, cx| {
                                s.rebase_form = None;
                                s.plan_rebase(target.clone(), cx)
                            },
                        ))
                    });
                format!("ブランチ　{label}")
            }
            Form::Dirty => {
                body = body.child(
                    "現在の変更をコミットまたは退避してから、再度リベースを選んでください。",
                );
                footer = footer
                    .child(btn(cx, "変更を見る", |s, _, cx| {
                        s.rebase_form = None;
                        s.changes = true;
                        s.detail(cx)
                    }))
                    .child(btn(cx, "退避…", |s, w, cx| {
                        s.rebase_form = None;
                        s.open_batch(w, cx)
                    }));
                "作業中の変更があります".into()
            }
            Form::Start(p) => {
                let branch = &p.branch;
                let remote = p.target.strip_prefix("refs/remotes/");
                let name = remote
                    .or_else(|| p.target.strip_prefix("refs/heads/"))
                    .unwrap_or("指定コミット");
                let base = &p.base[..7];
                let onto = &p.onto[..7];
                let head = &p.head[..7];
                let n = p.commits.len();
                let graph = if n == 0 {
                    format!("現在      {head}  {branch}\n実行後    {head} ── {onto}  {branch}")
                } else {
                    format!(
                        "現在        {base} ── {onto}  {name}\n                   └── {head}  {branch}\n実行後の例  {base} ── {onto} ── 再適用 {n} 件  {branch}"
                    )
                };
                body=body.child(format!("取り込み先　{name}  {onto}"))
                    .child(mono().bg(rgb(BG)).p_3().child(graph))
                    .child("取り込み先は動きません。リモートには送信しません。開始前の先端は復旧履歴に残ります。")
                    .when(n==0,|e|e.child("早送りのみです。再作成するコミットはありません。"))
                    .when(n>0,|e|e.child(bold().child(format!("再適用の候補  {n} 件")))
                        .child(small().child("再作成したコミットの ID は変わります。取り込み済みの変更は省略される場合があります。"))
                        .when(!p.warning.is_empty(),|e|e.child(div().p_2().bg(rgb(0xfff2db)).child(p.warning.clone())))
                        .child(mono().child(p.commits.join("\n"))));
                if remote.is_some() {
                    body =
                        body.child(small().child("リモート追跡ブランチは最後に取得した状態です。"));
                    let target = p.target.clone();
                    footer =
                        footer.child(btn(cx, "フェッチして再確認", move |s, _, cx| {
                            s.rebase_form = None;
                            s.prepare_rebase(target.clone(), true, cx)
                        }));
                }
                footer = footer.child(primary(btn(
                    cx,
                    if n == 0 {
                        "早送りする"
                    } else {
                        "リベースする"
                    },
                    |s, _, cx| s.apply_rebase(cx),
                )));
                format!("{branch} を {name} の上にリベース")
            }
            Form::Resume { action, patch } => {
                let (label, note) = match *action {
                    "--skip" => (
                        "このコミットをスキップ",
                        "競合していない変更も含めて、以下のコミット全体と現在の解決作業を取り消します。",
                    ),
                    "--abort" => (
                        "リベースを中止",
                        "現在の解決作業や編集中の変更を破棄し、開始前の位置へ戻します。",
                    ),
                    _ => ("リベースを続行", "ステージした内容でリベースを続けます。"),
                };
                body = body
                    .child(note)
                    .when(!patch.is_empty(), |e| e.child(mono().child(patch.clone())));
                footer = footer.child(btn(cx, label, |s, _, cx| s.apply_rebase(cx)));
                label.into()
            }
        };
        row()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x14171c55))
            .justify_center()
            .child(
                col()
                    .w(px(640.))
                    .max_h(relative(0.9))
                    .rounded_lg()
                    .shadow_lg()
                    .bg(white())
                    .gap_3()
                    .p_4()
                    .child(bold().text_size(px(16.)).child(title))
                    .child(
                        div()
                            .min_h_0()
                            .id("rebase-body")
                            .overflow_y_scrollbar()
                            .child(body.pr_3()),
                    )
                    .child(footer),
            )
    }
}
