use super::*;
use gpui_component::scroll::ScrollableElement;
use reset::{Mode, Plan, State};
use ui::*;

pub enum Overlay {
    Reset(Box<Form>),
    History(Vec<(String, String)>),
}
pub struct Form {
    plan: std::sync::Arc<Plan>,
    mode: Mode,
    quick: bool,
    restore: bool,
    confirmed: bool,
    advanced: bool,
    files: bool,
    commits: bool,
    draft: bool,
}
fn warning(message: impl Into<SharedString>) -> Div {
    div()
        .p_2()
        .rounded_md()
        .bg(rgb(0xfff2db))
        .text_color(rgb(0x824810))
        .child(message.into())
}
fn list(id: &'static str, items: &[String]) -> impl IntoElement {
    div()
        .id(id)
        .max_h(px(124.))
        .overflow_y_scrollbar()
        .bg(rgb(BG))
        .p_2()
        .text_size(px(12.))
        .child(items.join("\n"))
}
impl Weft {
    pub fn has_overlay(&self) -> bool {
        self.rebase_form.is_some()
            || self.batch.is_some()
            || self.menu.is_some()
            || self.overlay.is_some()
            || self.preview.is_some()
    }
    pub fn can_reset(&self) -> bool {
        !self.repo.head.is_empty()
            && self.repo.branch != "HEAD"
            && self.repo.op.is_empty()
            && !self.repo.files.iter().any(|f| f.kind == 'U')
    }
    pub fn plan_reset(&mut self, quick: bool, cx: &mut Cx) {
        if self.busy || !self.can_reset() {
            return;
        }
        let Some(c) = self.repo.log.get(self.selected) else {
            return;
        };
        let target = if quick {
            let Some(parent) = c.parents.first() else {
                return;
            };
            parent.clone()
        } else {
            c.id.clone()
        };
        let state = State::new(&self.repo);
        let files = self.repo.files.clone();
        self.busy = true;
        self.status = "リセットの影響を確認中…".into();
        let task = cx.background_spawn(async move { Plan::load(state, target, files) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                s.error = result.is_err();
                s.status.clear();
                match result {
                    Ok(plan) => {
                        let draft = if s.amend.is_some() {
                            !s.draft.is_empty()
                        } else {
                            !s.message.read(cx).value().is_empty()
                        };
                        s.overlay = Some(Overlay::Reset(Box::new(Form {
                            plan: std::sync::Arc::new(plan),
                            mode: if quick { Mode::Soft } else { Mode::Mixed },
                            quick,
                            restore: quick && !draft,
                            confirmed: false,
                            advanced: false,
                            files: false,
                            commits: false,
                            draft,
                        })))
                    }
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn form(&mut self) -> &mut Form {
        let Some(Overlay::Reset(form)) = &mut self.overlay else {
            unreachable!()
        };
        form
    }
    fn preview_reset(&mut self, cx: &mut Cx) {
        let f = self.form();
        let plan = f.plan.clone();
        let mode = f.mode;
        self.busy = true;
        let task = cx.background_spawn(async move { plan.diff(mode) });
        cx.spawn(async move |weak, cx| {
            let data = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                if s.overlay.is_none() {
                    cx.notify();
                    return;
                }
                let title = if matches!(mode, Mode::Soft | Mode::Mixed) {
                    "実行後の追跡ファイルの差分"
                } else {
                    "実行前の追跡ファイルの差分"
                };

                s.preview = Some(amend::Preview::reset(title, data.unwrap_or_else(|e| e)));
                cx.notify()
            });
        })
        .detach();
    }
    fn apply_reset(&mut self, cx: &mut Cx) {
        let Some(Overlay::Reset(form)) = self.overlay.take() else {
            return;
        };
        let message = if form.restore {
            self.repo
                .log
                .iter()
                .find(|c| c.id == form.plan.state.head)
                .map(|c| format!("{}\n\n{}", c.title, c.body))
        } else {
            None
        };
        let quick = form.quick;
        self.busy = true;
        self.status = "リセット中…".into();
        let task = cx.background_spawn(async move { form.plan.apply(form.mode, form.confirmed) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(b) => {
                        s.backup = Some(b);
                        if s.amend.take().is_some() {
                            s.pending_message = Some(std::mem::take(&mut s.draft))
                        }
                        if message.is_some() {
                            s.pending_message = message
                        }
                        s.changes = quick;
                        s.work.preview = false;
                        s.external_change = false;
                        s.opt.filter.clear();

                        s.reload_after_edit(cx);
                    }
                    Err(e) => {
                        s.error = true;
                        s.status = e
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn undo_reset(&mut self, cx: &mut Cx) {
        let Some(b) = self.backup.clone() else { return };
        let state = State::new(&self.repo);
        self.busy = true;
        let task = cx.background_spawn(async move { b.undo(&state) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(()) => {
                        s.backup = None;
                        s.opt.filter.clear();
                        s.reload_after_edit(cx)
                    }
                    Err(e) => {
                        s.status = e;
                        s.error = true
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn reset_notice(&self, cx: &Cx) -> Div {
        let mut bar = row();
        if let Some(b) = &self.backup
            && self.repo.head == b.after
            && self.repo.branch == b.branch
        {
            bar = bar.child(format!(
                "{} を {} にリセットしました",
                b.branch,
                &b.after[..7]
            ));
            if matches!(b.mode, Mode::Soft | Mode::Mixed) {
                bar = bar.child(btn(cx, "元に戻す", |s, _, cx| s.undo_reset(cx)).h(px(21.)))
            } else {
                let id = b.before.clone();
                bar = bar.child(
                    btn(
                        cx,
                        "リセット前のコミットを表示",
                        move |s, _, cx| s.locate_commit(&id, &id, cx),
                    )
                    .h(px(21.)),
                )
            }
            bar = bar.child(btn(cx, "×", |s, _, _| s.backup = None).h(px(21.)));
        }
        bar
    }
    pub fn recovery_history(&mut self, cx: &mut Cx) {
        let dir = self.repo.dir.clone();
        self.busy = true;
        let task = cx.background_spawn(async move {
            git(
                &dir,
                &[
                    "for-each-ref",
                    "--sort=-refname",
                    "--format=%(refname:strip=3) %(objectname) %(subject)",
                    "refs/weft/recovery",
                ],
            )
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(data) => {
                        let entries = data
                            .lines()
                            .filter_map(|line| {
                                let mut fields = line.splitn(3, ' ');
                                let (key, kind) = fields.next()?.rsplit_once('/')?;
                                let id = fields.next()?;
                                let (when, action) = key.split_once('-')?;
                                let date = jiff::Timestamp::from_nanosecond(when.parse().ok()?)
                                    .ok()?
                                    .to_zoned(jiff::tz::TimeZone::system());
                                Some((
                                    format!(
                                        "{}  {}  {}  {}  {}",
                                        date.strftime("%m/%d %H:%M"),
                                        action,
                                        if kind == "index" {
                                            "ステージ済み"
                                        } else if kind == "work" {
                                            "退避した変更"
                                        } else {
                                            "実行前"
                                        },
                                        &id[..7],
                                        fields.next().unwrap_or("")
                                    ),
                                    id.to_string(),
                                ))
                            })
                            .collect();
                        s.overlay = Some(Overlay::History(entries));
                    }
                    Err(e) => {
                        s.error = true;
                        s.status = e;
                    }
                }
                cx.notify();
            });
        })
        .detach()
    }
    pub fn reset_view(&self, overlay: &Overlay, cx: &Cx) -> Div {
        let (title,body,footer)=match overlay{
            Overlay::History(entries)=>("復旧履歴",col().gap_1()
                .child(small().child("クリックして内容を確認し、必要ならそのコミットからブランチを作成できます。"))
                .when(entries.is_empty(),|e|e.child("復旧履歴はありません。"))
                .children(entries.iter().enumerate().map(|(i,(label,id))|{
                    let id=id.clone();
                    click(cx,("backup",i),grow().child(label.clone()),move|s,_,cx|{s.overlay=None;s.locate_commit(&id,&id,cx)})
                })),row()),
            Overlay::Reset(f)=>f.content(self,cx)
        };
        row()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x14171c55))
            .justify_center()
            .child(
                col()
                    .w(px(590.))
                    .max_h(relative(0.92))
                    .rounded_lg()
                    .shadow_lg()
                    .bg(white())
                    .gap_3()
                    .p_4()
                    .child(
                        row()
                            .flex_none()
                            .child(bold().text_size(px(16.)).child(title))
                            .child(grow())
                            .child(btn(cx, "閉じる", |s, _, _| s.overlay = None)),
                    )
                    .child(
                        div()
                            .min_h_0()
                            .id("reset-body")
                            .overflow_y_scrollbar()
                            .child(body.flex_none().pr_3()),
                    )
                    .child(footer.flex_none()),
            )
    }
}
impl Form {
    fn content(&self, s: &Weft, cx: &Cx) -> (&'static str, Div, Div) {
        let p = &self.plan;
        let head = s.repo.log.iter().find(|c| c.id == p.state.head);
        let title = if self.quick {
            "直前のコミットを取り消す"
        } else {
            "ブランチをリセット"
        };
        let mut body = col()
            .gap_2()
            .child(bold().child(format!("{} の移動先", p.state.branch)))
            .child(div().truncate().child(format!(
                "現在　 {}   {}",
                &p.state.head[..7],
                head.map_or("", |c| &c.title)
            )))
            .child(div().truncate().text_color(rgb(BLUE)).child(format!(
                "移動先 {}   {}",
                &p.target[..7],
                p.title
            )))
            .child(btn(
                cx,
                format!(
                    "{} 履歴から外れるコミット  {} 件",
                    if self.commits { "▾" } else { "▸" },
                    p.removed.len()
                ),
                |s, _, _| {
                    let f = s.form();
                    f.commits = !f.commits
                },
            ))
            .when(self.commits, |e| e.child(list("removed", &p.removed)))
            .when(p.added > 0, |e| {
                e.child(warning(format!(
                    "現在の先祖ではありません。別の履歴から {} 件が加わります。",
                    p.added
                )))
            })
            .when(
                self.quick && head.is_some_and(|c| c.parents.len() > 1),
                |e| e.child(warning("マージコミットの第一親に戻します。")),
            )
            .when(!p.warning.is_empty(), |e| {
                e.child(warning(p.warning.clone()))
            })
            .child(bold().mt_1().child("変更をどうしますか？"));
        for (mode, label, detail) in [
            (
                Mode::Soft,
                "ステージした状態で残す",
                "現在のステージと作業ファイルを維持",
            ),
            (
                Mode::Mixed,
                "ステージを解除して残す",
                "作業ファイルを維持し、部分ステージも解除",
            ),
            (
                Mode::Hard,
                "変更を破棄する",
                "追跡ファイルとステージを移動先に合わせる",
            ),
            (
                Mode::Keep,
                "ローカルの変更を保持",
                "移動と競合する変更があれば中止",
            ),
            (
                Mode::Merge,
                "未ステージの変更を保持",
                "ステージ内容を置換し、競合時は中止",
            ),
        ] {
            if self.quick && mode == Mode::Hard {
                break;
            }
            if mode == Mode::Keep {
                body = body.child(btn(
                    cx,
                    if self.advanced {
                        "▾ 詳細オプション"
                    } else {
                        "▸ 詳細オプション"
                    },
                    |s, _, _| {
                        let f = s.form();
                        f.advanced = !f.advanced;
                        if matches!(f.mode, Mode::Keep | Mode::Merge) {
                            f.mode = Mode::Mixed;
                            f.confirmed = false;
                        }
                    },
                ));
                if !self.advanced {
                    break;
                }
            }
            let active = self.mode == mode;
            body = body.child(
                click(
                    cx,
                    mode.flag(),
                    row()
                        .w_full()
                        .child(if active { "●" } else { "○" })
                        .child(col().flex_1().child(label).child(small().child(detail)))
                        .child(mono().child(mode.flag())),
                    move |s, _, _| {
                        let f = s.form();
                        if f.mode != mode {
                            f.mode = mode;
                            f.confirmed = false;
                        }
                    },
                )
                .h(px(43.))
                .border_1()
                .border_color(rgb(if active { BLUE } else { RULE }))
                .when(active, |e| e.bg(rgb(SEL))),
            )
        }
        if self.quick {
            body = if self.draft {
                body.child(small().child("入力済みの下書きを保持します。"))
            } else {
                body.child(toggle(
                    cx,
                    "コミットメッセージを入力欄に戻す",
                    self.restore,
                    |s, _, _| {
                        let f = s.form();
                        f.restore = !f.restore
                    },
                ))
            }
        }
        let after = match self.mode {
            Mode::Soft => Some((&p.soft[..], &p.unstaged)),
            Mode::Mixed => Some((&[][..], &p.mixed)),
            Mode::Hard => Some((&[][..], &p.remaining)),
            _ => None,
        };
        if let Some((staged, unstaged)) = after {
            body = body.child(btn(
                cx,
                format!(
                    "{} 実行後　ステージ済み {} 件　未ステージ・未追跡 {} 件",
                    if self.files { "▾" } else { "▸" },
                    staged.len(),
                    unstaged.len()
                ),
                |s, _, _| {
                    let f = s.form();
                    f.files = !f.files
                },
            ));
            if self.files {
                if !staged.is_empty() {
                    body = body
                        .child(small().child("ステージ済み"))
                        .child(list("after-stage", staged))
                }
                if !unstaged.is_empty() {
                    body = body
                        .child(small().child("未ステージ・未追跡"))
                        .child(list("after-work", unstaged))
                }
            }
        } else {
            body = body.child(small().child("実行後の件数は Git のマージ判定によって変わります。"))
        }
        body = body.child(btn(
            cx,
            if matches!(self.mode, Mode::Soft | Mode::Mixed) {
                "実行後の追跡ファイルの差分を見る"
            } else {
                "実行前の追跡ファイルの差分を見る"
            },
            |s, _, cx| s.preview_reset(cx),
        ));
        let risky = p.risky(self.mode);
        if risky {
            body = body.child(warning(
                "以下の変更が失われる可能性があります。未追跡・無視対象は退避されません。",
            ));
            if !p.discarded.is_empty() {
                body = body.child(list("discard", &p.discarded))
            }
            if !p.collisions.is_empty() {
                body = body
                    .child(bold().child("移動先と衝突する未追跡・無視対象"))
                    .child(list("collisions", &p.collisions))
            }
            body = body.child(toggle(
                cx,
                "破棄される可能性がある変更を確認しました",
                self.confirmed,
                |s, _, _| {
                    let f = s.form();
                    f.confirmed = !f.confirmed
                },
            ))
        }
        let danger = self.mode == Mode::Hard || risky;
        let label = if self.quick {
            "取り消す"
        } else if self.mode == Mode::Hard {
            "変更を破棄してリセット"
        } else {
            "リセットする"
        };
        let footer = row()
            .child(mono().child(format!("git reset {} {}", self.mode.flag(), &p.target[..7])))
            .child(grow())
            .child(btn(cx, "キャンセル", |s, _, _| s.overlay = None))
            .when(risky && !self.confirmed, |e| {
                e.child(div().px_2().text_color(rgb(MUT)).child(label))
            })
            .when(!risky || self.confirmed, |e| {
                e.child(
                    primary(btn(cx, label, |s, _, cx| s.apply_reset(cx))).when(danger, |b| {
                        b.bg(rgb(0xb62631))
                            .border_color(rgb(0xb62631))
                            .hover(|b| b.bg(rgb(0x961625)).text_color(white()))
                    }),
                )
            });
        (title, body, footer)
    }
}
