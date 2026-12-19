use super::*;
use gpui_component::{input::Input, scroll::ScrollableElement};
use graph::COLORS;
use std::sync::{Arc, LazyLock};

static APP_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Ico,
        include_bytes!("../assets/weft.ico").to_vec(),
    ))
});

pub(crate) const BG: u32 = 0xf6f7f9;
pub(crate) const RULE: u32 = 0xe3e6eb;
pub(crate) const SEL: u32 = 0xe3edfd;
pub(crate) const MUT: u32 = 0x5f6776;
pub(crate) const BLUE: u32 = 0x2f6bd1;
pub(crate) fn row() -> Div {
    div().flex().items_center().gap(px(7.))
}
pub(crate) fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
pub(crate) fn grow() -> Div {
    div().flex_1().min_w_0().truncate()
}
pub(crate) fn band(h: f32) -> Div {
    row()
        .h(px(h))
        .flex_none()
        .px(px(12.))
        .border_b_1()
        .border_color(rgb(RULE))
}
pub(crate) fn bold() -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0x14171c))
}
pub(crate) fn small() -> Div {
    div().text_size(px(11.)).text_color(rgb(MUT))
}
pub(crate) fn mono() -> Div {
    div().font_family("Consolas").text_size(px(12.))
}
pub(crate) fn icon(i: usize) -> Svg {
    svg()
        .text_color(rgb(if i == 0 { 0xffffff } else { 0x3a404c }))
        .data(icons::ICONS[i])
        .size(px(16.))
        .flex_none()
}
pub(crate) fn click(
    cx: &Cx,
    id: impl Into<ElementId>,
    content: impl IntoElement,
    act: impl Fn(&mut Weft, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .rounded(px(6.))
        .h(px(28.))
        .px(px(9.))
        .flex_none()
        .whitespace_nowrap()
        .hover(|e| e.bg(rgb(0xe0e6ef)).text_color(rgb(0x14171c)))
        .child(content)
        .on_click(cx.listener(move |s, _, w, cx| {
            if !s.busy {
                act(s, w, cx);
                cx.notify()
            }
        }))
}
pub(crate) fn btn(
    cx: &Cx,
    label: impl Into<SharedString>,
    act: impl Fn(&mut Weft, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    click(cx, label.clone(), label, act)
        .border_1()
        .border_color(rgb(0xd4d9e1))
        .bg(white())
        .text_size(px(12.))
}
pub(crate) fn primary(b: Stateful<Div>) -> Stateful<Div> {
    b.bg(rgb(BLUE)).border_color(rgb(BLUE)).text_color(white())
}
pub(crate) fn toggle(
    cx: &Cx,
    label: &'static str,
    on: bool,
    act: impl Fn(&mut Weft, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    click(
        cx,
        label,
        row()
            .child(
                row()
                    .size(px(13.))
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgb(if on { BLUE } else { 0xa1a9b5 }))
                    .bg(rgb(if on { BLUE } else { 0xffffff }))
                    .text_color(white())
                    .child(if on { "✓" } else { "" }),
            )
            .child(label),
        act,
    )
    .border_1()
    .border_color(rgb(0xd4d9e1))
    .text_size(px(12.))
}
pub(crate) fn section(label: impl Into<SharedString>) -> Div {
    small()
        .font_weight(FontWeight::SEMIBOLD)
        .pt(px(14.))
        .pb(px(6.))
        .px(px(11.))
        .child(label.into())
}
pub(crate) fn avatar(author: &str) -> Div {
    row()
        .justify_center()
        .rounded_full()
        .size(px(18.))
        .flex_none()
        .text_size(px(10.))
        .bg(rgb(0xe3e7ee))
        .child(author.chars().next().unwrap_or('?').to_string())
}
pub(crate) fn badge(label: String, color: usize, solid: bool) -> Div {
    let c = COLORS[color];
    row()
        .rounded(px(4.))
        .h(px(19.))
        .px(px(5.))
        .max_w(px(158.))
        .truncate()
        .flex_none()
        .text_size(px(11.))
        .border_1()
        .border_color(rgba((c << 8) | 115))
        .bg(rgba((c << 8) | if solid { 255 } else { 32 }))
        .text_color(rgb(if solid {
            0x14171c
        } else {
            [0x1d5bc8, 0xa5560a, 0x17784a, 0xb02a64, 0x5b3fc4, 0x126d72][color]
        }))
        .child(label)
}
impl Weft {
    fn choose_folder(&mut self, cx: &mut Cx) {
        // Keep the UI event loop free and pause repository refreshes while choosing.
        self.busy = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |weak, cx| {
            let result = picker
                .await
                .map_err(|e| e.to_string())
                .and_then(|result| result.map_err(|e| e.to_string()));
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(Some(mut paths)) => {
                        if let Some(dir) = paths.pop() {
                            s.open_folder(dir, cx);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        s.error = true;
                        s.status = format!("フォルダーを選択できませんでした。{e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_folder(&mut self, dir: PathBuf, cx: &mut Cx) {
        self.reset_navigation();
        self.work.reset();
        self.external_change = false;
        self.viewer.maximized = false;
        self.anchor = None;
        self.loaded_file = None;
        self.repo = Repo {
            dir,
            ..Default::default()
        };
        self.rows.clear();
        self.files.clear();
        self.lines.clear();
        self.changes = false;
        self.amend = None;
        self.pending_message = None;
        self.preview = None;
        self.menu = None;
        self.overlay = None;
        self.rebase_form = None;
        self.batch = None;
        self.backup = None;
        self.draft.clear();
        self.reset_message = true;
        self.opt = Options {
            limit: 1000,
            ..Default::default()
        };
        self.refresh(cx);
    }

    fn toolbar(&self, cx: &Cx) -> Div {
        let name = self
            .repo
            .dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let mut bar = band(53.)
            .gap(px(3.))
            .child(click(cx, "menu", "☰", |s, _, _| {
                let hidden = s.layout.get("hidden") == Some("1");
                s.layout
                    .set("hidden", if hidden { "0" } else { "1" }.into());
            }))
            .child(
                click(
                    cx,
                    "open",
                    row()
                        .child(img(APP_ICON.clone()).size(px(28.)).flex_none())
                        .child(
                            col()
                                .max_w(px(150.))
                                .child(bold().truncate().child(name))
                                .child(small().truncate().child(if self.repo.branch.is_empty() {
                                    "フォルダーを開く".into()
                                } else {
                                    self.repo.branch.clone()
                                })),
                        )
                        .child(icon(1)),
                    |s, _, cx| s.choose_folder(cx),
                )
                .h(px(42.)),
            );
        for (i, name) in [
            "フェッチ",
            "プル",
            "プッシュ",
            "ブランチ",
            "マージ",
            "退避…",
        ]
        .into_iter()
        .enumerate()
        {
            if i % 3 == 0 {
                bar = bar.child(div().mx(px(7.)).w(px(1.)).h(px(24.)).bg(rgb(RULE)))
            }
            bar = bar.child(
                click(
                    cx,
                    name,
                    row().gap(px(4.)).child(icon(i + 2)).child(name),
                    move |s, w, cx| match i {
                        0 => s.run(vec!["fetch".into(), "--all".into()], cx),
                        1 => s.pull_dialog(),
                        2 => s.preview_push(cx),
                        3 | 4 => {
                            s.field = cx.new(|cx| InputState::new(w, cx).placeholder("ブランチ名"));
                            s.ask(
                                name,
                                if i == 3 {
                                    &["switch", "-c"]
                                } else {
                                    &["merge", "--no-edit", "--"]
                                },
                                if i == 3 {
                                    "新しいブランチを作成して切り替えます。"
                                } else {
                                    "現在のブランチに取り込むブランチを指定します。"
                                },
                            )
                        }
                        _ => s.open_batch(w, cx),
                    },
                )
                .h(px(38.)),
            );
        }
        bar.child(div().flex_1())
            .child(self.history_navigation(cx))
            .child(click(cx, "reload", "更新", |s, _, cx| s.refresh(cx)))
    }
    fn commit_actions(&self, menu: bool, cx: &Cx) -> Div {
        let c = &self.repo.log[self.selected];
        let mut actions = if menu {
            col().gap_1()
        } else {
            row().flex_wrap().gap(px(4.))
        };
        let action = |cx: &Cx, label: &'static str, run: fn(&mut Weft, &mut Window, &mut Cx)| {
            let b = btn(cx, label, move |s, w, cx| {
                s.menu = None;
                run(s, w, cx)
            });
            if menu { b.w_full().border_0() } else { b }
        };
        if menu {
            actions = actions
                .child(action(cx, "コミット ID をコピー", |s, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        s.repo.log[s.selected].id.clone(),
                    ))
                }))
                .child(action(cx, "メッセージをコピー", |s, _, cx| {
                    let c = &s.repo.log[s.selected];
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        format!("{}\n\n{}", c.title, c.body).trim_end().to_owned(),
                    ))
                }))
                .child(div().h(px(1.)).bg(rgb(RULE)));
        }
        if c.id == self.repo.head && self.can_edit() {
            actions = actions.child(action(cx, "コミットを修正", |s, w, cx| {
                s.edit(true, w, cx)
            }));
            actions = actions.child(action(cx, "メッセージを編集", |s, w, cx| {
                s.edit(false, w, cx)
            }));
        } else if c.id != self.repo.head {
            actions = actions.child(action(cx, "チェックアウト", |s, _, _| {
                let id = s.repo.log[s.selected].id.clone();
                s.ask(
                    "チェックアウト",
                    &["switch", "--detach", &id],
                    "ブランチから離れてこのコミットを開きます。",
                )
            }));
            if c.parents.len() < 2 {
                actions = actions.child(action(cx, "チェリーピック", |s, _, _| {
                    let c = &s.repo.log[s.selected];
                    s.ask(
                        "チェリーピック",
                        &["cherry-pick", &c.id.clone()],
                        &c.title.clone(),
                    )
                }))
            }
        }
        if c.parents.len() < 2 {
            actions = actions.child(action(cx, "リバート", |s, _, _| {
                let c = &s.repo.log[s.selected];
                s.ask(
                    "リバート",
                    &["revert", "--no-edit", &c.id.clone()],
                    &c.title.clone(),
                )
            }))
        }
        if self.can_reset() {
            if c.id != self.repo.head {
                actions = actions.child(action(
                    cx,
                    if menu {
                        "このコミットまでリセット…"
                    } else {
                        "リセット…"
                    },
                    |s, _, cx| s.plan_reset(false, cx),
                ));
                if menu {
                    actions = actions.child(action(
                        cx,
                        "現在のブランチをここにリベース…",
                        |s, _, cx| s.plan_rebase(s.repo.log[s.selected].id.clone(), cx),
                    ));
                }
            } else if !c.parents.is_empty() {
                actions = actions.child(action(
                    cx,
                    "直前のコミットを取り消す…",
                    |s, _, cx| s.plan_reset(true, cx),
                ));
            }
        }
        if menu {
            actions = actions
                .child(div().h(px(1.)).bg(rgb(RULE)))
                .child(action(
                    cx,
                    "このコミットからブランチを作成…",
                    |s, w, cx| s.name_ref(false, w, cx),
                ))
                .child(action(cx, "タグを作成…", |s, w, cx| {
                    s.name_ref(true, w, cx)
                }));
        }
        actions
    }
    fn name_ref(&mut self, tag: bool, w: &mut Window, cx: &mut Cx) {
        let c = &self.repo.log[self.selected];
        let title = if tag {
            "タグを作成"
        } else {
            "ブランチを作成"
        };
        self.field = cx.new(|cx| {
            InputState::new(w, cx).placeholder(if tag { "タグ名" } else { "ブランチ名" })
        });
        self.ask(
            title,
            &[if tag { "tag" } else { "branch" }, &c.id.clone()],
            &format!("{}  {}", &c.id[..7], c.title),
        );
    }
    fn history_menu(&self, point: Point<Pixels>, w: &Window, cx: &Cx) -> Div {
        let size = w.viewport_size();
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.menu = None;
                    cx.notify()
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, _, cx| {
                    s.menu = None;
                    cx.notify()
                }),
            )
            .child(
                col()
                    .absolute()
                    .left(point.x.min(size.width - px(270.)))
                    .top(point.y.min(size.height - px(382.)))
                    .w(px(264.))
                    .rounded_lg()
                    .bg(white())
                    .shadow_lg()
                    .border_1()
                    .border_color(rgb(RULE))
                    .p_1()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.commit_actions(true, cx)),
            )
    }
    fn details(&mut self, cx: &mut Cx) -> Div {
        let Some(c) = self.repo.log.get(self.selected) else {
            return col();
        };
        let mut meta = col()
            .gap(px(8.))
            .p(px(15.))
            .text_size(px(12.))
            .child(bold().text_size(px(16.)).child(c.title.clone()))
            .when(!c.body.is_empty(), |e| e.child(div().child(c.body.clone())));
        let key = |label: &'static str| {
            div()
                .w(px(58.))
                .flex_none()
                .text_color(rgb(MUT))
                .child(label)
        };
        let hash = c.id.clone();
        meta = meta
            .child(
                row()
                    .child(key("作成者"))
                    .child(avatar(&c.author))
                    .child(c.author.clone())
                    .child(grow().text_color(rgb(MUT)).child(c.email.clone())),
            )
            .child(row().child(key("日時")).child(c.date.clone()))
            .child(
                row()
                    .child(key("コミット"))
                    .child(mono().child(c.id[..16].to_string()))
                    .child(
                        btn(cx, "コピー", move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(hash.clone()))
                        })
                        .h(px(22.)),
                    ),
            );
        let mut parents = row().child(key("親"));
        for p in &c.parents {
            let id = p.clone();
            parents = parents.child(
                btn(cx, p[..7].to_owned(), move |s, _, cx| {
                    s.locate_commit(&id, &id, cx)
                })
                .text_color(rgb(BLUE))
                .h(px(22.)),
            );
        }
        if let Some(r) = self
            .rows
            .iter()
            .filter(|r| !r.pending)
            .nth(self.selected)
            .filter(|r| r.labels.len() > 1)
        {
            meta = meta.child(
                row().flex_wrap().children(
                    r.labels
                        .iter()
                        .map(|t| badge(t.clone(), r.lane.color, false)),
                ),
            );
        }
        let actions = self.commit_actions(false, cx);
        col()
            .flex_1()
            .bg(rgb(BG))
            .border_l_1()
            .border_color(rgb(RULE))
            .child(
                div()
                    .id("meta")
                    .h(px(self.layout.size("meta_height", 225.).clamp(80., 420.)))
                    .max_h(relative(0.45))
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(RULE))
                    .overflow_y_scrollbar()
                    .child(meta.child(parents).child(actions)),
            )
            .child(self.divider(
                "meta_height",
                self.layout.size("meta_height", 225.).clamp(80., 420.),
                true,
                false,
                cx,
            ))
            .child(self.files(cx, None))
            .child(self.diff(cx))
    }
    pub(crate) fn diff(&mut self, cx: &mut Cx) -> Div {
        if self.changes && self.files.get(self.file).is_some_and(|f| f.kind == 'U') {
            self.conflict_view(cx)
        } else {
            self.ordinary_diff(cx)
        }
    }
    fn modal(&self, d: &Dialog, cx: &Cx) -> Div {
        let info = d.args.is_empty();
        let input = matches!(
            d.title.as_str(),
            "ブランチ" | "マージ" | "ブランチを作成" | "タグを作成"
        );
        row()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x14171c55))
            .justify_center()
            .child(
                col()
                    .w(px(460.))
                    .p_5()
                    .gap_4()
                    .rounded_lg()
                    .shadow_lg()
                    .bg(white())
                    .child(bold().text_size(px(16.)).child(d.title.clone()))
                    .child(
                        div()
                            .id("summary")
                            .max_h(px(260.))
                            .overflow_y_scrollbar()
                            .child(d.note.clone()),
                    )
                    .when(d.title == "プル", |e| {
                        e.child(
                            row().children(
                                ["早送りのみ", "マージ", "リベース"]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(i, label)| {
                                        toggle(cx, label, self.pull_mode == i, move |s, _, _| {
                                            s.pull_mode = i;
                                            s.update_pull()
                                        })
                                    }),
                            ),
                        )
                        .child(toggle(
                            cx,
                            "作業中の変更を一時退避",
                            self.autostash,
                            |s, _, _| {
                                s.autostash = !s.autostash;
                                s.update_pull()
                            },
                        ))
                    })
                    .when(input, |e| e.child(Input::new(&self.field)))
                    .when(!input && !info, |e| {
                        e.child(mono().truncate().child(format!("git {}", d.args.join(" "))))
                    })
                    .child(
                        row()
                            .justify_end()
                            .child(btn(
                                cx,
                                if info { "閉じる" } else { "キャンセル" },
                                |s, _, _| s.dialog = None,
                            ))
                            .when(!info, |e| {
                                e.child(primary(btn(cx, "実行", move |s, _, cx| {
                                    let mut d = s.dialog.take().unwrap();
                                    if input {
                                        let value = s.field.read(cx).value();
                                        let v = value.trim();
                                        if v.is_empty() || v.starts_with('-') {
                                            s.status = "名前を確認してください".into();
                                            return;
                                        }
                                        if matches!(
                                            d.title.as_str(),
                                            "ブランチを作成" | "タグを作成"
                                        ) {
                                            d.args.insert(1, v.into())
                                        } else {
                                            d.args.push(v.into())
                                        }
                                    }
                                    s.execute(d.args, false, d.push_url, cx)
                                })))
                            }),
                    ),
            )
    }
}
impl Render for Weft {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        self.work.reset_inputs(w, cx);
        if self.reset_message {
            self.message = cx.new(|cx| {
                TextareaState::new(w, cx)
                    .rows(5)
                    .placeholder("件名\n\n本文（任意）")
            });
            self.reset_message = false
        }
        if let Some(text) = self.pending_message.take() {
            self.message.update(cx, |v, cx| v.set_value(text, w, cx));
        }
        let width = f32::from(w.viewport_size().width);
        let nav_default = (width * 0.161).clamp(170., 232.);
        let key = if self.changes {
            "nav_changes"
        } else {
            "nav_history"
        };
        let hidden = self.layout.get("hidden") == Some("1") || self.viewer.maximized;
        let nav = if hidden {
            0.
        } else {
            self.layout
                .size(key, nav_default)
                .clamp(155., (width - 735.).max(155.))
                + 5.
        };
        let right = self
            .layout
            .size("details", width * 0.35)
            .clamp(330., (width - nav - 360.).max(330.));
        let mut body = row()
            .items_stretch()
            .gap_0()
            .flex_1()
            .min_h_0()
            .overflow_hidden();
        if !hidden {
            body = body.child(self.sidebar(cx, nav - 5.)).child(self.divider(
                key,
                nav - 5.,
                false,
                false,
                cx,
            ));
        }
        if self.viewer.maximized {
            body = body.child(self.diff(cx));
        } else if self.changes {
            body = body.child(self.changes_view(cx, width - nav))
        } else {
            if self.repo.log.is_empty() {
                let message = if self.busy {
                    "履歴を読み込み中…"
                } else if self.repo.branch.is_empty() {
                    "左上のリポジトリ名から Git フォルダーを選択してください。"
                } else {
                    "表示できるコミットがありません。"
                };
                body = body.child(
                    col()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(bold().text_size(px(16.)).child(message))
                        .child(self.history_search(cx))
                        .when(!self.repo.branch.is_empty() && !self.busy, |e| {
                            e.child(btn(cx, "ローカルの変更を開く", |s, _, cx| {
                                s.changes = true;
                                s.detail(cx)
                            }))
                            .child(btn(
                                cx,
                                "すべてのブランチを表示",
                                |s, _, cx| {
                                    s.opt.filter.clear();
                                    s.opt.local = false;
                                    s.refresh(cx)
                                },
                            ))
                        }),
                );
            } else {
                body = body.child(self.history(cx, width - nav - right - 5.));
            }
            if !self.repo.log.is_empty() {
                body = body
                    .child(self.divider("details", right, false, true, cx))
                    .child(col().w(px(right)).flex_none().child(self.details(cx)))
            }
        }
        col()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|s, e, _, cx| s.layout.resize(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.layout.finish()),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.layout.finish()),
            )
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                let k = &e.keystroke;
                if k.key == "escape"
                    && (s.menu.take().is_some()
                        || s.preview.take().is_some()
                        || s.rebase_form.take().is_some()
                        || s.batch.take().is_some()
                        || s.overlay.take().is_some()
                        || s.dialog.take().is_some()
                        || s.conflict_key(e, w, cx)
                        || s.close_diff_overlay())
                {
                    s.focus.focus(w, cx);
                } else if s.batch.is_some() {
                    return;
                } else if s.has_overlay() {
                    cx.stop_propagation();
                    return;
                } else if s.busy || s.dialog.is_some() {
                    return;
                } else if k.modifiers.control
                    && k.key == "enter"
                    && s.changes
                    && s.message.read(cx).focus_handle(cx).is_focused(w)
                {
                    s.commit(cx);
                } else if k.key == "f"
                    && k.modifiers.control
                    && s.files.get(s.file).is_some_and(|f| f.kind != 'U')
                {
                    s.open_diff_search(w, cx);
                } else if k.key == "f7" && !s.files.is_empty() {
                    s.move_hunk(!k.modifiers.shift, cx);
                } else if k.key == "f5" {
                    s.refresh(cx);
                } else if !s.changes_key(e, w, cx) {
                    return;
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .font_family("Yu Gothic UI")
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(rgb(0x1d2129))
            .bg(white())
            .child(self.toolbar(cx))
            .when(self.viewer.maximized && self.files.is_empty(), |e| {
                e.child(btn(cx, "最大化を終了", |s, _, _| {
                    s.viewer.maximized = false
                }))
            })
            .when(self.error, |e| {
                e.child(
                    row()
                        .px(px(14.))
                        .py(px(6.))
                        .bg(rgb(0xffeded))
                        .text_color(rgb(0x931d22))
                        .child(
                            div()
                                .id("error")
                                .flex_1()
                                .max_h(px(82.))
                                .overflow_y_scrollbar()
                                .child(self.status.clone()),
                        )
                        .child(btn(cx, "詳細", |s, _, _| {
                            s.ask("エラーの詳細", &[], &s.status.clone())
                        }))
                        .child(btn(cx, "閉じる", |s, _, _| {
                            s.error = false;
                            s.status.clear()
                        })),
                )
            })
            .child(body)
            .child(
                row()
                    .flex_none()
                    .h(px(25.))
                    .px(px(12.))
                    .bg(rgb(BG))
                    .border_t_1()
                    .border_color(rgb(RULE))
                    .text_size(px(11.))
                    .child(icon(5))
                    .child(self.repo.branch.clone())
                    .child(self.repo.tracking.clone())
                    .child(self.reset_notice(cx))
                    .child(
                        grow()
                            .text_right()
                            .text_color(rgb(MUT))
                            .child(self.status.clone()),
                    ),
            )
            .when_some(self.menu, |e, point| {
                e.child(self.history_menu(point, w, cx))
            })
            .when_some(self.overlay.as_ref(), |e, o| {
                e.child(self.reset_view(o, cx))
            })
            .when_some(self.rebase_form.as_ref(), |e, f| {
                e.child(self.rebase_view(f, cx))
            })
            .when_some(self.batch.as_ref(), |e, p| e.child(self.batch_view(p, cx)))
            .when_some(self.preview.as_ref(), |e, p| e.child(p.view(cx)))
            .when_some(self.dialog.as_ref(), |e, d| e.child(self.modal(d, cx)))
    }
}
