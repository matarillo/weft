use super::*;
use crate::partial::Snapshot;
use crate::ui::{MUT, RULE, band, btn, click, col, mono, row, toggle};
use gpui_component::{
    input::Input,
    scroll::{Scrollbar, ScrollbarAxis},
};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Preview {
    Selection,
    Stage,
    Discard,
}

pub(crate) struct Viewer {
    pub(crate) maximized: bool,
    pub(crate) partial: git::Result<Snapshot>,
    search: Entity<InputState>,
    searching: bool,
    current: Option<usize>,
    zoom: f32,
    wrap: bool,
    wrapped_scroll: ListState,
    selected: BTreeSet<usize>,
    preview: Preview,
    pending: Option<bool>,
}

impl Viewer {
    pub(crate) fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("差分内を検索"));
        cx.subscribe(&search, |s, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { shift, .. } = event {
                s.move_match(!shift, cx);
            } else {
                s.viewer.current = None;
            }
            cx.notify();
        })
        .detach();
        Self {
            maximized: false,
            partial: Err("差分を読み込み中…".into()),
            search,
            searching: false,
            current: None,
            zoom: 12.,
            wrap: false,
            wrapped_scroll: ListState::new(0, ListAlignment::Top, px(500.)),
            selected: BTreeSet::new(),
            preview: Preview::Selection,
            pending: None,
        }
    }

    pub(crate) fn begin_file(&mut self) {
        self.partial = Err("差分を読み込み中…".into());
        self.wrapped_scroll.reset(0);
        self.pending = None;
        self.current = None;
        self.selected.clear();
        self.preview = Preview::Selection;
    }

    pub(crate) fn after_load(
        &mut self,
        lines: &[diff::Line],
        scroll: &UniformListScrollHandle,
    ) -> bool {
        self.wrapped_scroll.reset(lines.len());
        if let Some(forward) = self.pending.take() {
            let next = if forward {
                lines.iter().position(is_hunk)
            } else {
                lines.iter().rposition(is_hunk)
            };
            if let Some(next) = next {
                self.current = Some(next);
                self.scroll_to(scroll, next, ScrollStrategy::Top);
                return true;
            }
        }
        false
    }
    pub(crate) fn top(&self, scroll: &UniformListScrollHandle) -> usize {
        if self.wrap {
            self.wrapped_scroll.logical_scroll_top().item_ix
        } else {
            let scroll = scroll.0.borrow();
            scroll.last_item_size.map_or(0, |size| {
                (-f32::from(scroll.base_handle.offset().y) / f32::from(size.item.height).max(1.))
                    as usize
            })
        }
    }

    pub(crate) fn scroll_to(
        &self,
        scroll: &UniformListScrollHandle,
        index: usize,
        strategy: ScrollStrategy,
    ) {
        if self.wrap {
            self.wrapped_scroll.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
        } else {
            scroll.scroll_to_item_strict(index, strategy);
        }
    }

    fn reset_wrap_sizes(&self, count: usize) {
        let top = self.wrapped_scroll.logical_scroll_top();
        self.wrapped_scroll.reset(count);
        self.wrapped_scroll.scroll_to(top);
    }
}

fn is_hunk(line: &diff::Line) -> bool {
    line.text.starts_with("@@ ")
}

fn matches(line: &diff::Line, query: &str) -> bool {
    !query.is_empty()
        && (line.text.to_lowercase().contains(query)
            || line
                .right
                .as_ref()
                .is_some_and(|part| part.to_lowercase().contains(query)))
}

fn changed_ids(line: &diff::Line) -> impl Iterator<Item = usize> {
    [
        line.text.starts_with(['+', '-']).then_some(line.id),
        line.right_id,
    ]
    .into_iter()
    .flatten()
}

impl Weft {
    pub(crate) fn close_diff_overlay(&mut self) -> bool {
        if self.viewer.searching {
            self.viewer.searching = false;
        } else if self.viewer.preview != Preview::Selection {
            self.viewer.preview = Preview::Selection;
        } else if self.viewer.maximized {
            self.viewer.maximized = false;
        } else {
            return false;
        }
        true
    }

    pub(crate) fn open_diff_search(&mut self, w: &mut Window, cx: &mut Cx) {
        self.viewer.searching = true;
        self.viewer
            .search
            .update(cx, |input, cx| input.focus(w, cx));
        cx.notify();
    }

    fn move_match(&mut self, forward: bool, cx: &Cx) {
        let query = self.viewer.search.read(cx).value().to_lowercase();
        let found: Vec<_> = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| matches(line, &query).then_some(i))
            .collect();
        let current = self.viewer.current;
        let target = if forward {
            found
                .iter()
                .copied()
                .find(|i| current.is_none_or(|at| *i > at))
                .or(found.first().copied())
        } else {
            found
                .iter()
                .rev()
                .copied()
                .find(|i| current.is_none_or(|at| *i < at))
                .or(found.last().copied())
        };
        if let Some(i) = target {
            self.viewer.current = Some(i);
            self.viewer
                .scroll_to(&self.diff_scroll, i, ScrollStrategy::Center);
        }
    }

    pub(crate) fn move_hunk(&mut self, forward: bool, cx: &mut Cx) {
        let current = self.viewer.current;
        let top = self.viewer.top(&self.diff_scroll);
        let target = if forward {
            self.lines
                .iter()
                .enumerate()
                .find(|(i, l)| is_hunk(l) && current.map_or(*i >= top, |at| *i > at))
        } else {
            self.lines
                .iter()
                .enumerate()
                .rev()
                .find(|(i, l)| is_hunk(l) && *i < current.unwrap_or(top))
        };
        if let Some((i, _)) = target {
            self.viewer.current = Some(i);
            self.viewer
                .scroll_to(&self.diff_scroll, i, ScrollStrategy::Top);
            return;
        }
        let mut indices = if self.changes {
            self.visible_indices(cx)
        } else {
            (0..self.files.len()).collect()
        };
        if !forward {
            indices.reverse();
        }
        let start = indices
            .iter()
            .position(|&index| index == self.file)
            .map_or(0, |i| i + 1);
        if let Some(next) = indices
            .into_iter()
            .skip(start)
            .find(|&index| self.files[index].kind != 'U')
        {
            self.show_file(next, cx);
            self.viewer.pending = Some(forward);
        }
    }

    fn zoom_diff(&mut self, delta: f32) {
        let top = self.viewer.top(&self.diff_scroll);
        self.viewer.zoom = (self.viewer.zoom + delta).clamp(9., 22.);
        if self.viewer.wrap {
            self.viewer.reset_wrap_sizes(self.lines.len());
        }
        self.viewer
            .scroll_to(&self.diff_scroll, top, ScrollStrategy::Top);
    }

    fn toggle_hunk(&mut self, hunk: usize) {
        let ids: Vec<_> = self
            .lines
            .iter()
            .filter(|line| line.hunk == hunk)
            .flat_map(changed_ids)
            .collect();
        let unselect = ids.iter().all(|id| self.viewer.selected.contains(id));
        for id in ids {
            if unselect {
                self.viewer.selected.remove(&id);
            } else {
                self.viewer.selected.insert(id);
            }
        }
        self.viewer.preview = Preview::Selection;
    }

    fn apply_selection(&mut self, cx: &mut Cx) {
        let Ok(snapshot) = std::mem::replace(&mut self.viewer.partial, Err("適用中…".into()))
        else {
            return;
        };
        let selected = self.viewer.selected.clone();
        let discard = (self.viewer.preview == Preview::Discard).then(|| {
            (
                self.repo.branch.clone(),
                self.repo.head.clone(),
                self.repo.index.clone(),
            )
        });
        let dir = self.repo.dir.clone();
        self.busy = true;
        let task = cx.background_spawn(async move {
            let result = if let Some((branch, head, index)) = discard {
                crate::sync::verify(&dir, &branch, &head, &index)
                    .and_then(|_| snapshot.discard(&dir, &selected))
            } else {
                snapshot.apply(&dir, &selected)
            };
            (snapshot, result)
        });
        cx.spawn(async move |weak, cx| {
            let (snapshot, result) = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(()) => {
                        s.viewer.preview = Preview::Selection;
                        s.reload_after_edit(cx);
                    }
                    Err(error) => {
                        s.viewer.partial = Ok(snapshot);
                        s.error = true;
                        s.status = error;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn ordinary_diff(&self, cx: &mut Cx) -> Div {
        let mut pane = col().flex_1().bg(white());
        let Some(f) = self.files.get(self.file) else {
            return pane.p_4().text_color(rgb(MUT)).child("差分なし");
        };
        let query: Arc<str> = if self.viewer.searching {
            self.viewer.search.read(cx).value().to_lowercase().into()
        } else {
            "".into()
        };
        let permitted = self.changes && self.viewer.partial.is_ok();
        pane = pane.child(
            band(42.)
                .child(mono().truncate().flex_1().child(f.path.clone()))
                .child(btn(
                    cx,
                    if self.viewer.maximized {
                        "元に戻す"
                    } else {
                        "最大化"
                    },
                    |s, _, _| s.viewer.maximized = !s.viewer.maximized,
                ))
                .child(btn(cx, "検索", |s, w, cx| {
                    s.open_diff_search(w, cx);
                })),
        );
        pane = pane.child(
            row()
                .flex_wrap()
                .flex_none()
                .p(px(5.))
                .border_b_1()
                .border_color(rgb(RULE))
                .child(
                    btn(cx, "統合", |s, _, cx| {
                        s.split = false;
                        s.show_file(s.file, cx);
                    })
                    .when(!self.split, |e| e.bg(rgb(RULE))),
                )
                .child(
                    btn(cx, "分割（同期）", |s, _, cx| {
                        s.split = true;
                        s.show_file(s.file, cx);
                    })
                    .when(self.split, |e| e.bg(rgb(RULE))),
                )
                .child(btn(cx, "前の変更", |s, _, cx| s.move_hunk(false, cx)))
                .child(btn(cx, "次の変更", |s, _, cx| s.move_hunk(true, cx)))
                .child(btn(cx, "A−", |s, _, _| {
                    s.zoom_diff(-1.);
                }))
                .child(btn(cx, "A+", |s, _, _| {
                    s.zoom_diff(1.);
                }))
                .child(toggle(cx, "折り返し", self.viewer.wrap, |s, _, _| {
                    let top = s.viewer.top(&s.diff_scroll);
                    s.viewer.wrap = !s.viewer.wrap;
                    s.viewer.scroll_to(&s.diff_scroll, top, ScrollStrategy::Top);
                }))
                .child(toggle(cx, "空白を無視", self.ignore, |s, _, cx| {
                    s.ignore = !s.ignore;
                    s.show_file(s.file, cx);
                })),
        );
        if self.viewer.searching {
            pane = pane.child(
                band(40.)
                    .child(div().flex_1().child(Input::new(&self.viewer.search)))
                    .child(format!(
                        "{} 件",
                        self.lines
                            .iter()
                            .filter(|line| matches(line, &query))
                            .count()
                    ))
                    .child(btn(cx, "前の一致", |s, _, cx| s.move_match(false, cx)))
                    .child(btn(cx, "次の一致", |s, _, cx| s.move_match(true, cx))),
            );
        }
        if self.changes && self.viewer.preview == Preview::Selection {
            let mut actions = row()
                .flex_wrap()
                .flex_none()
                .p(px(5.))
                .border_b_1()
                .border_color(rgb(RULE))
                .child(btn(
                    cx,
                    if f.staged {
                        "ファイルをステージ解除"
                    } else {
                        "ファイルをステージ"
                    },
                    |s, _, cx| {
                        let f = s.files[s.file].clone();
                        if f.staged {
                            s.unstage(Some(f.path), cx);
                        } else {
                            s.run(vec!["add".into(), "-A".into(), "--".into(), f.path], cx);
                        }
                    },
                ));
            if let Err(reason) = &self.viewer.partial {
                actions = actions.child(div().text_color(rgb(MUT)).child(reason.clone()));
            } else if !self.viewer.selected.is_empty() {
                actions = actions.child(btn(
                    cx,
                    format!("選択した変更を確認（{} 行）", self.viewer.selected.len()),
                    |s, _, _| s.viewer.preview = Preview::Stage,
                ));
                if !f.staged && self.repo.op.is_empty() && !self.repo.head.is_empty() {
                    actions =
                        actions.child(btn(cx, "選択した変更を破棄…", |s, _, _| {
                            s.viewer.preview = Preview::Discard;
                        }));
                }
            }
            pane = pane.child(actions);
        }
        if self.viewer.preview != Preview::Selection
            && let Ok(snapshot) = &self.viewer.partial
        {
            let discard = self.viewer.preview == Preview::Discard;
            let preview = if discard {
                snapshot.discard_patch(&self.viewer.selected)
            } else {
                snapshot.patch(&self.viewer.selected)
            };
            return pane
                .child(
                    row()
                        .flex_wrap()
                        .flex_none()
                        .p(px(5.))
                        .child(if discard {
                            "作業ファイルに適用する差分（− 削除、＋ 復元）"
                        } else if f.staged {
                            "解除する差分"
                        } else {
                            "ステージする差分"
                        })
                        .child(btn(cx, "行選択に戻る", |s, _, _| {
                            s.viewer.preview = Preview::Selection
                        }))
                        .when(preview.is_ok(), |e| {
                            e.child(btn(
                                cx,
                                if discard {
                                    "選択した変更を破棄"
                                } else if f.staged {
                                    "選択した変更をステージ解除"
                                } else {
                                    "選択した変更をステージ"
                                },
                                |s, _, cx| s.apply_selection(cx),
                            ))
                        }),
                )
                .when(discard, |pane| pane.child(div().px_2().py_1().text_color(rgb(0xb13527)).child("ステージ内容と選択外の変更は残ります。破棄前の内容は復旧履歴に保存します。")))
                .child(
                    col()
                        .id("partial-preview")
                        .flex_1()
                        .overflow_scroll()
                        .child(
                            mono().child(
                                preview
                                    .map(|p| {
                                        if discard {
                                            return p.lines().skip(2).collect::<Vec<_>>().join("\n");
                                        }
                                        p.lines()
                                            .skip(2)
                                            .filter_map(|l| {
                                                if l.starts_with("@@ ") || l.starts_with('\\') {
                                                    Some(l)
                                                } else if l.starts_with('-') {
                                                    None
                                                } else {
                                                    l.get(1..)
                                                }
                                            })
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    })
                                    .unwrap_or_else(|e| e),
                            ),
                        ),
                );
        }
        let zoom = self.viewer.zoom;
        let wrap = self.viewer.wrap;
        let width = if wrap {
            0.
        } else {
            self.patch_width * zoom / 12.
        };
        let height = zoom + 8.;
        let markers = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                let color = if i == self.viewer.current.unwrap_or(usize::MAX) {
                    0x1760b8
                } else if matches(line, &query) {
                    0xe4a333
                } else if is_hunk(line) {
                    0x91accc
                } else {
                    return None;
                };
                Some(
                    div()
                        .id(("diff-position", i))
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(relative(i as f32 / self.lines.len() as f32))
                        .h(px(3.))
                        .bg(rgb(color))
                        .cursor_pointer()
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.viewer.current = Some(i);
                            s.viewer
                                .scroll_to(&s.diff_scroll, i, ScrollStrategy::Center);
                            cx.notify();
                        })),
                )
            })
            .collect::<Vec<_>>();
        let render_line = cx.processor(move |s, i: usize, _, cx| {
            let Some(line) = s.lines.get(i) else {
                return div();
            };
            if is_hunk(line) {
                return row()
                    .h(px(height))
                    .min_w(px(width))
                    .px(px(10.))
                    .bg(rgb(if s.viewer.current == Some(i) {
                        0xd7e7ff
                    } else {
                        0xeef4fe
                    }))
                    .text_color(rgb(0x1d5bc8))
                    .when(permitted, |e| {
                        let hunk = line.hunk;
                        let all_selected = s.lines[i + 1..]
                            .iter()
                            .take_while(|line| line.hunk == hunk)
                            .flat_map(changed_ids)
                            .all(|id| s.viewer.selected.contains(&id));
                        e.child(
                            click(
                                cx,
                                ("diff-hunk", hunk),
                                if all_selected {
                                    "ハンク選択を解除"
                                } else {
                                    "ハンクを選択"
                                },
                                move |s, _, _| s.toggle_hunk(hunk),
                            )
                            .text_size(px(11.))
                            .h(px(height - 2.)),
                        )
                    })
                    .child(mono().truncate().child(line.text.clone()));
            }
            let cell = |side: usize, a: usize, b: usize, t: &str, id: usize, cx: &mut Cx| {
                let (mut bg, fg) = match t.as_bytes().first() {
                    Some(b'+') => (0xddf4e2, 0x0f5323),
                    Some(b'-') => (0xfee5e4, 0x82071e),
                    _ => (0xffffff, 0x242930),
                };
                if !query.is_empty() && t.to_lowercase().contains(query.as_ref()) {
                    bg = if s.viewer.current == Some(i) {
                        0xffd16a
                    } else {
                        0xffebaf
                    };
                }
                let num = |n: usize| {
                    div()
                        .w(px(34.))
                        .flex_none()
                        .text_right()
                        .text_color(rgb(MUT))
                        .child(if n == 0 { String::new() } else { n.to_string() })
                };
                row()
                    .items_start()
                    .flex_1()
                    .min_w_0()
                    .bg(rgb(bg))
                    .text_color(rgb(fg))
                    .when(permitted, |e| {
                        let active = s.viewer.selected.contains(&id);
                        e.child(
                            div()
                                .id(("diff-line-check", i * 2 + side))
                                .w(px(20.))
                                .flex_none()
                                .text_center()
                                .when(t.starts_with(['+', '-']), |e| {
                                    e.cursor_pointer()
                                        .bg(rgb(if active { 0xbed9ff } else { bg }))
                                        .hover(|e| e.bg(rgb(0xcadbf1)))
                                        .child(if active { "☑" } else { "☐" })
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            if !s.busy {
                                                if !s.viewer.selected.remove(&id) {
                                                    s.viewer.selected.insert(id);
                                                }
                                                s.viewer.preview = Preview::Selection;
                                                cx.notify();
                                            }
                                        }))
                                }),
                        )
                    })
                    .child(num(a))
                    .when(!s.split, |r| r.child(num(b)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(!wrap, |e| e.whitespace_nowrap())
                            .child(t.replace('\t', "    ")),
                    )
            };
            row()
                .w_full()
                .min_w(px(width))
                .font_family("Consolas")
                .text_size(px(zoom))
                .line_height(px(zoom + 8.))
                .gap_0()
                .items_stretch()
                .min_h(px(height))
                .when(!wrap, |e| e.h(px(height)))
                .overflow_hidden()
                .child(cell(0, line.old, line.new, &line.text, line.id, cx))
                .when(s.split, |r| {
                    r.child(cell(
                        1,
                        line.new,
                        0,
                        line.right.as_deref().unwrap_or(""),
                        line.right_id.unwrap_or(line.id),
                        cx,
                    ))
                })
        });
        let content = if wrap {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    list(self.viewer.wrapped_scroll.clone(), move |i, w, cx| {
                        render_line(i, w, cx).into_any_element()
                    })
                    .flex_1(),
                )
                .child(Scrollbar::new(&self.viewer.wrapped_scroll).axis(ScrollbarAxis::Vertical))
        } else {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    uniform_list("patch", self.lines.len(), move |range, w, cx| {
                        range.map(|i| render_line(i, w, cx)).collect()
                    })
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .track_scroll(&self.diff_scroll)
                    .flex_1(),
                )
                .child(Scrollbar::new(&self.diff_scroll).axis(ScrollbarAxis::Both))
        };
        let entity = cx.entity().downgrade();
        let zoom_gesture = canvas(
            |_, _, _| {},
            move |bounds, (), w, _| {
                w.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    let delta = match event.delta {
                        ScrollDelta::Pixels(delta) => f32::from(delta.y),
                        ScrollDelta::Lines(delta) => delta.y,
                    };
                    if phase == DispatchPhase::Capture
                        && event.modifiers.control
                        && delta != 0.
                        && bounds.contains(&event.position)
                    {
                        cx.stop_propagation();
                        let _ = entity.update(cx, |s, cx| {
                            s.zoom_diff(delta.signum());
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0();
        pane.child(
            row()
                .flex_1()
                .min_h_0()
                .gap_0()
                .items_stretch()
                .relative()
                .child(content)
                .child(zoom_gesture)
                .child(
                    div()
                        .relative()
                        .w(px(10.))
                        .flex_none()
                        .bg(rgb(0xf2f5f9))
                        .children(markers),
                ),
        )
    }
}
