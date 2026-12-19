use super::ui::*;
use super::*;
use gpui_component::{input::Input, scroll::Scrollbar};
use graph::COLORS;
impl Weft {
    pub(crate) fn sidebar(&self, cx: &Cx, width: f32) -> Div {
        col()
            .relative()
            .w(px(width))
            .flex_none()
            .child(self.sidebar_list(cx))
            .child(Scrollbar::vertical(&self.nav.tree_scroll).viewport_from_layout())
    }

    fn sidebar_list(&self, cx: &Cx) -> Stateful<Div> {
        let mut nav = col()
            .id("side")
            .overflow_y_scroll()
            .track_scroll(&self.nav.tree_scroll)
            .flex_1()
            .px(px(8.))
            .bg(rgb(BG))
            .border_r_1()
            .border_color(rgb(RULE))
            .child(section("ワークスペース"));
        for (i, label) in ["ローカルの変更", "履歴"].into_iter().enumerate() {
            nav = nav.child(
                click(
                    cx,
                    label,
                    row()
                        .w_full()
                        .child(icon(10 + i))
                        .child(grow().child(label))
                        .when(i == 0, |r| {
                            r.child(
                                small()
                                    .rounded_full()
                                    .px(px(6.))
                                    .bg(rgb(0xe6e9ef))
                                    .child(self.repo.files.len().to_string()),
                            )
                        }),
                    move |s, _, cx| {
                        if s.changes != (i == 0) {
                            s.save_visit();
                            s.changes = i == 0;
                            s.detail(cx);
                        }
                    },
                )
                .when(self.changes == (i == 0), |b| b.bg(rgb(SEL))),
            );
        }
        nav = nav.child(click(cx, "recovery", "復旧履歴", |s, _, cx| {
            s.recovery_history(cx)
        }));
        let query = self.nav.tree.read(cx).value().trim().to_lowercase();
        let mut favorites = RefTree::default();
        nav = nav
            .child(Input::new(&self.nav.tree).cleanable(true))
            .child(btn(cx, "HEAD に移動", |s, _, cx| {
                let head = s.repo.head.clone();
                s.locate_commit(&head, "HEAD", cx);
            }));
        let mut groups = Vec::new();
        let mut found = false;
        for (prefix, label) in [
            ("refs/heads/", "ローカルブランチ"),
            ("refs/remotes/", "リモート"),
            ("refs/tags/", "タグ"),
        ] {
            let mut tree = RefTree::default();
            for (name, hash) in &self.repo.refs {
                if let Some(short) = name.strip_prefix(prefix)
                    && short.to_lowercase().contains(&query)
                {
                    found = true;
                    insert_ref(&mut tree, short, name, hash);
                    if self.is_favorite(name) {
                        insert_ref(&mut favorites, short, name, hash);
                    }
                }
            }
            groups.push((prefix, label, tree));
        }
        if !favorites.is_empty() {
            nav = nav.child(self.ref_group(
                "favorites",
                "お気に入り",
                &favorites,
                !query.is_empty(),
                cx,
            ));
        }
        for (key, label, tree) in groups {
            if query.is_empty() || !tree.is_empty() {
                nav = nav.child(self.ref_group(key, label, &tree, !query.is_empty(), cx));
            }
        }
        if !query.is_empty() {
            return nav.when(!found, |e| {
                e.child(section("一致するブランチ・タグがありません"))
            });
        }
        let stashes_closed = self.tree_closed("stashes");
        nav = nav.child(self.tree_heading("stashes".into(), "退避した変更", stashes_closed, 0, cx));
        if stashes_closed {
            return nav;
        }
        for (i, t) in self.repo.stashes.iter().enumerate() {
            let (name, context) = t.summary();
            nav = nav.child(
                click(
                    cx,
                    ("stash", i),
                    col()
                        .w_full()
                        .child(div().truncate().child(name.to_string()))
                        .child(small().truncate().child(context.to_string())),
                    move |s, _, cx| s.inspect_stash(i, cx),
                )
                .h(px(44.)),
            );
        }
        nav
    }
    pub(crate) fn history(&self, cx: &mut Cx, width: f32) -> Stateful<Div> {
        let graph_width = self
            .layout
            .size("history-graph", 82.)
            .clamp(36., (width * 0.60).max(36.));
        let graph_cell = graph_width + 5.;
        let show_metadata = width >= 320.;
        let author = self.layout.size("history-author", 120.);
        let date = self.layout.size("history-date", 78.);
        let hash = self.layout.size("history-hash", 74.);
        let metadata = if show_metadata {
            author + date + hash + 15.
        } else {
            0.
        };
        let description = self.layout.size(
            "history-description",
            (width - graph_cell - metadata - 5.).max(95.),
        );
        let table_width = (graph_cell + description + 5. + metadata).max(width);
        let max_offset = (table_width - width).max(0.);
        let offset = history_offset(&self.history_scroll, max_offset);
        let scroll = self.history_scroll.0.borrow();
        let mut current_offset = scroll.base_handle.offset();
        if current_offset.x != offset {
            current_offset.x = offset;
            scroll.base_handle.set_offset(current_offset);
        }
        drop(scroll);
        let filter = if self.opt.filter.is_empty() {
            "すべてのブランチ".to_string()
        } else {
            self.opt
                .filter
                .splitn(3, '/')
                .nth(2)
                .unwrap_or_else(|| self.opt.filter.get(..7).unwrap_or(&self.opt.filter))
                .to_owned()
        };
        let tools = row()
            .flex_wrap()
            .flex_none()
            .min_h(px(39.))
            .p(px(5.))
            .border_b_1()
            .border_color(rgb(RULE))
            .when(width > 660., |r| {
                r.child(bold().text_size(px(14.)).child("コミット履歴"))
            })
            .child(
                btn(cx, filter, |s, _, cx| {
                    s.save_visit();
                    s.opt.filter = if s.opt.filter.is_empty() {
                        "HEAD".into()
                    } else {
                        String::new()
                    };
                    s.refresh(cx)
                })
                .max_w(px(145.))
                .truncate(),
            )
            .child(toggle(cx, "リモート", !self.opt.local, |s, _, cx| {
                s.save_visit();
                s.opt.local = !s.opt.local;
                s.refresh(cx)
            }))
            .child(toggle(cx, "第一親のみ", self.opt.first, |s, _, cx| {
                s.save_visit();
                s.opt.first = !s.opt.first;
                s.refresh(cx)
            }))
            .child(toggle(
                cx,
                if width > 620. {
                    "マージを淡色表示"
                } else {
                    "淡色"
                },
                self.fade,
                |s, _, _| s.fade = !s.fade,
            ))
            .child(div().flex_1())
            .when(width > 680., |r| {
                r.child(small().child(format!("{} コミット", self.repo.log.len())))
            });
        let header = band(31.)
            .relative()
            .overflow_hidden()
            .px_0()
            .gap_0()
            .bg(rgb(BG))
            .text_size(px(11.))
            .text_color(rgb(MUT))
            .child(
                row()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(graph_cell) + offset)
                    .gap_0()
                    .child(
                        div()
                            .w(px(description))
                            .flex_none()
                            .pl(px(5.))
                            .truncate()
                            .child("説明"),
                    )
                    .child(self.divider("history-description", description, false, false, cx))
                    .when(show_metadata, |e| {
                        e.child(div().w(px(author)).flex_none().truncate().child("作成者"))
                            .child(self.divider("history-author", author, false, false, cx))
                            .child(div().w(px(date)).flex_none().truncate().child("日時"))
                            .child(self.divider("history-date", date, false, false, cx))
                            .child(div().w(px(hash)).flex_none().truncate().child("コミット"))
                            .child(self.divider("history-hash", hash, false, false, cx))
                    }),
            )
            .child(
                row()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .gap_0()
                    .bg(rgb(BG))
                    .occlude()
                    .child(
                        div()
                            .pl(px(8.))
                            .w(px(graph_width))
                            .flex_none()
                            .truncate()
                            .child("グラフ"),
                    )
                    .child(self.divider("history-graph", graph_width, false, false, cx)),
            );
        let pending = self.rows.iter().position(|r| r.pending);
        let list = uniform_list(
            "log",
            self.rows.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, w, cx| {
                if page_near_end(range.end, s.rows.len(), s.repo.log.len(), s.opt.limit)
                    && !s.busy
                    && !s.error
                {
                    let limit = s.opt.limit;
                    cx.defer_in(w, move |s, _, cx| {
                        if s.opt.limit == limit && !s.changes && !s.error && !s.busy {
                            s.load_more(cx);
                        }
                    });
                }
                let offset = history_offset(&s.history_scroll, max_offset);
                range
                    .map(|j| {
                        let r = &s.rows[j];
                        let i = j - usize::from(pending.is_some_and(|p| p < j));
                        let selected = i == s.selected && !r.pending;
                        let pinned = div()
                            .absolute()
                            .left(-offset)
                            .top_0()
                            .w(px(graph_cell))
                            .h_full()
                            .overflow_hidden()
                            .bg(rgb(if selected { SEL } else { 0xffffff }))
                            .child(r.draw(graph_width));
                        let line = row()
                            .relative()
                            .w(px(table_width))
                            .min_w(px(table_width))
                            .id(("commit", j))
                            .h(px(30.))
                            .gap_0()
                            .cursor_pointer()
                            .when(i != s.selected || r.pending, |line| {
                                line.hover(|e| e.bg(rgb(0xf3f5f8)))
                            })
                            .child(div().w(px(graph_cell)).flex_none());
                        if r.pending {
                            let count = s.repo.files.iter().filter(|f| f.staged).count();
                            return line
                                .child(grow().text_color(rgb(0x3a404c)).italic().child(format!(
                                    "未コミットの変更（ステージ済み {} · 未ステージ {}）",
                                    count,
                                    s.repo.files.len() - count
                                )))
                                .child(pinned)
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.save_visit();
                                    s.changes = true;
                                    s.detail(cx)
                                }));
                        }
                        let c = &s.repo.log[i];
                        let mut msg = row()
                            .w(px(description + 5.))
                            .flex_none()
                            .min_w_0()
                            .overflow_hidden()
                            .pr(px(9.))
                            .gap(px(5.));
                        if r.head && width >= 235. {
                            msg = msg.child(badge("HEAD".into(), r.lane.color, true))
                        }
                        for label in r.labels.iter().take(usize::from(width >= 320.)) {
                            msg = msg.child(badge(label.clone(), r.lane.color, false))
                        }
                        if r.labels.len() > 1 && width >= 320. {
                            msg = msg.child(small().child(format!("+{}", r.labels.len() - 1)))
                        }
                        line.when(i == s.selected, |e| e.bg(rgb(SEL)))
                            .child(
                                msg.child(
                                    grow()
                                        .when(s.fade && r.merge, |e| e.text_color(rgb(0x6e7683)))
                                        .child(c.title.clone()),
                                ),
                            )
                            .when(show_metadata, |e| {
                                e.child(
                                    row()
                                        .w(px(author + 5.))
                                        .flex_none()
                                        .pr(px(5.))
                                        .child(avatar(&c.author))
                                        .child(grow().child(c.author.clone())),
                                )
                                .child(
                                    div()
                                        .w(px(date + 5.))
                                        .flex_none()
                                        .truncate()
                                        .text_color(rgb(MUT))
                                        .child(c.short_date.clone()),
                                )
                                .child(
                                    mono()
                                        .w(px(hash + 5.))
                                        .flex_none()
                                        .truncate()
                                        .text_color(rgb(MUT))
                                        .child(c.id[..7].to_string()),
                                )
                            })
                            .child(pinned)
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                                    if s.busy || s.has_overlay() || s.repo.log.get(i).is_none() {
                                        return;
                                    }
                                    s.nav.focus.focus(w, cx);
                                    s.jump(i, cx);
                                    s.menu = Some(e.position);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.nav.focus.focus(w, cx);
                                if let Some(commit) = s.repo.log.get(i) {
                                    let id = commit.id.clone();
                                    s.locate_commit(&id, &id, cx);
                                }
                            }))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.history_scroll)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .min_w_0()
        .flex_1();
        col()
            .id("history-pane")
            .track_focus(&self.nav.focus)
            .on_key_down(cx.listener(|s, event: &KeyDownEvent, w, cx| {
                if !s.nav.focus.is_focused(w) || s.busy || (s.dialog.is_some() || s.has_overlay()) {
                    return;
                }
                let len = s.repo.log.len();
                if len == 0 {
                    return;
                }
                let i = match event.keystroke.key.as_str() {
                    "up" => s.selected.saturating_sub(1),
                    "down" => (s.selected + 1).min(len - 1),
                    "pageup" => s.selected.saturating_sub(15),
                    "pagedown" => (s.selected + 15).min(len - 1),
                    "home" => 0,
                    "end" => len - 1,
                    _ => return,
                };
                let id = s.repo.log[i].id.clone();
                s.locate_commit(&id, &id, cx);
                cx.stop_propagation();
            }))
            .flex_1()
            .overflow_hidden()
            .child(tools)
            .child(self.history_search(cx))
            .child(header)
            .child(
                col()
                    .relative()
                    .flex_1()
                    .child(list)
                    .child(Scrollbar::vertical(&self.history_scroll).viewport_from_layout())
                    .child(Scrollbar::horizontal(&self.history_scroll).viewport_from_layout()),
            )
            .when(self.repo.log.len() >= self.opt.limit, |e| {
                e.child(btn(cx, "さらに読み込む", |s, _, cx| s.load_more(cx)))
            })
    }
}
use std::{
    collections::BTreeMap,
    io::Read,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone)]
struct Visit {
    id: String,
    options: Options,
    changes: bool,
    scroll: bool,
}

pub(crate) struct Navigation {
    tree: Entity<InputState>,
    tree_scroll: ScrollHandle,
    path: Entity<InputState>,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    pending: Option<Visit>,
    whole: bool,
    matches: Option<Vec<String>>,
    search_job: Option<Arc<AtomicBool>>,
    focus: FocusHandle,
}

impl Navigation {
    pub(crate) fn new(w: &mut Window, cx: &mut Cx) -> Self {
        Self {
            tree_scroll: ScrollHandle::new(),
            tree: cx.new(|cx| InputState::new(w, cx).placeholder("ブランチ・タグを検索")),
            path: cx.new(|cx| InputState::new(w, cx).placeholder("パス（任意）")),
            back: Vec::new(),
            forward: Vec::new(),
            pending: None,
            whole: false,
            matches: None,
            search_job: None,
            focus: cx.focus_handle(),
        }
    }
}

impl Weft {
    pub(crate) fn init_navigation(&mut self, cx: &mut Cx) {
        cx.subscribe(&self.search, |s, _, e: &InputEvent, cx| match e {
            InputEvent::PressEnter { shift, .. } => s.match_step(*shift, cx),
            InputEvent::Change => {
                s.cancel_search();
                cx.notify();
            }
            _ => {}
        })
        .detach();
        cx.subscribe(&self.nav.path, |s, _, e: &InputEvent, cx| match e {
            InputEvent::PressEnter { shift, .. } => s.match_step(*shift, cx),
            InputEvent::Change => {
                s.cancel_search();
                cx.notify();
            }
            _ => {}
        })
        .detach();
        cx.subscribe(&self.nav.tree, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
    }

    pub(crate) fn reset_navigation(&mut self) {
        self.cancel_search();
        self.nav.whole = false;
        self.history_scroll = UniformListScrollHandle::new();
        self.nav.tree_scroll = ScrollHandle::new();
        self.nav.back.clear();
        self.nav.forward.clear();
        self.nav.pending = None;
    }

    fn visit(&self) -> Visit {
        Visit {
            id: self
                .repo
                .log
                .get(self.selected)
                .map_or(String::new(), |c| c.id.clone()),
            options: self.opt.clone(),
            changes: self.changes,
            scroll: true,
        }
    }

    fn save_visit(&mut self) {
        let visit = self.visit();
        self.nav.back.push(visit);
        self.nav.forward.clear();
    }

    pub(crate) fn locate_commit(&mut self, id: &str, filter: &str, cx: &mut Cx) {
        if self.busy {
            return;
        }
        if let Some((index, row)) = commit_position(&self.repo, &self.rows, id) {
            if self.changes || index != self.selected {
                self.save_visit();
                self.jump(index, cx);
            } else {
                self.history_scroll
                    .scroll_to_item(row, ScrollStrategy::Center);
                cx.notify();
            }
        } else if !id.is_empty() {
            self.save_visit();
            let mut target = self.visit();
            target.options.filter = filter.to_string();
            target.options.limit = 1000;
            target.id = id.to_owned();
            target.changes = false;
            self.open_visit(target, cx);
        }
    }

    fn open_visit(&mut self, target: Visit, cx: &mut Cx) {
        let same_range = target.options.filter == self.opt.filter
            && target.options.first == self.opt.first
            && target.options.local == self.opt.local;
        if same_range && let Some(index) = self.repo.log.iter().position(|c| c.id == target.id) {
            if target.changes {
                self.selected = index;
                self.changes = true;
                self.detail(cx);
            } else {
                self.jump(index, cx);
            }
        } else {
            self.opt = target.options.clone();
            self.changes = target.changes;
            self.nav.pending = Some(target);
            self.refresh(cx);
        }
    }

    pub(crate) fn restore_navigation(&mut self, cx: &mut Cx) {
        if !self.nav.whole {
            self.nav.matches = None;
        }
        if let Some(target) = self.nav.pending.take() {
            if target.scroll {
                self.changes = target.changes;
            }
            if let Some((index, row)) = commit_position(&self.repo, &self.rows, &target.id) {
                self.selected = index;
                if target.scroll {
                    self.history_scroll
                        .scroll_to_item(row, ScrollStrategy::Center);
                }
            }
            cx.notify();
        }
    }

    pub(crate) fn navigation_failed(&mut self) {
        if let Some(target) = self.nav.pending.take()
            && !target.scroll
        {
            self.opt.limit = self.opt.limit.saturating_sub(1000).max(1000);
        }
    }

    pub(crate) fn history_navigation(&self, cx: &Cx) -> Div {
        row()
            .gap_0()
            .child(
                btn(cx, "← 戻る", |s, _, cx| {
                    if let Some(target) = s.nav.back.pop() {
                        s.nav.forward.push(s.visit());
                        s.open_visit(target, cx);
                    }
                })
                .when(self.nav.back.is_empty(), |e| e.opacity(0.45)),
            )
            .child(
                btn(cx, "進む →", |s, _, cx| {
                    if let Some(target) = s.nav.forward.pop() {
                        s.nav.back.push(s.visit());
                        s.open_visit(target, cx);
                    }
                })
                .when(self.nav.forward.is_empty(), |e| e.opacity(0.45)),
            )
    }

    pub(crate) fn history_search(&self, cx: &Cx) -> Div {
        row()
            .w_full()
            .flex_wrap()
            .flex_none()
            .min_w_0()
            .p(px(5.))
            .border_b_1()
            .border_color(rgb(RULE))
            .child(
                div()
                    .flex_1()
                    .min_w(px(55.))
                    .child(Input::new(&self.search).cleanable(true)),
            )
            .child(btn(
                cx,
                if self.nav.whole {
                    "全履歴"
                } else {
                    "読込済み"
                },
                |s, _, _| {
                    s.nav.whole = !s.nav.whole;
                    s.cancel_search();
                },
            ))
            .child(btn(cx, "↑", |s, _, cx| s.match_step(true, cx)))
            .child(btn(cx, "↓", |s, _, cx| s.match_step(false, cx)))
            .when(self.nav.whole, |e| {
                e.child(
                    div()
                        .min_w(px(75.))
                        .flex_1()
                        .child(Input::new(&self.nav.path).cleanable(true)),
                )
            })
            .when_some(self.match_count(), |e, label| e.child(small().child(label)))
            .when(self.nav.search_job.is_some(), |e| {
                e.child(btn(cx, "検索を中断", |s, _, _| {
                    s.cancel_search();
                    s.status = "検索を中断しました".into();
                }))
            })
    }

    fn match_count(&self) -> Option<String> {
        let matches = self.nav.matches.as_ref()?;
        let ordinal = self
            .repo
            .log
            .get(self.selected)
            .and_then(|current| matches.iter().position(|id| *id == current.id))
            .map_or(0, |index| index + 1);
        Some(format!("{ordinal} / {} 件", matches.len()))
    }

    fn cancel_search(&mut self) {
        if let Some(job) = self.nav.search_job.take() {
            job.store(true, Ordering::Relaxed);
            if self.status == "全履歴を検索中…" {
                self.status.clear();
            }
        }
        self.nav.matches = None;
    }

    fn match_step(&mut self, reverse: bool, cx: &mut Cx) {
        if self.busy {
            return;
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        let path = self.nav.path.read(cx).value().to_string();
        if query.is_empty() && (!self.nav.whole || path.is_empty()) {
            return;
        }
        if !self.nav.whole {
            let matches: Vec<_> = self
                .repo
                .log
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    text_matches(
                        [&c.id, &c.author, &c.email, &c.title, &c.body].map(String::as_str),
                        &query,
                    )
                })
                .collect();
            let target = if reverse {
                matches
                    .iter()
                    .rfind(|(i, _)| *i < self.selected)
                    .or_else(|| matches.last())
            } else {
                matches
                    .iter()
                    .find(|(i, _)| *i > self.selected)
                    .or_else(|| matches.first())
            }
            .map(|(_, c)| c.id.clone());
            self.nav.matches = Some(matches.into_iter().map(|(_, c)| c.id.clone()).collect());
            if let Some(id) = target {
                self.locate_commit(&id, &id, cx);
            } else {
                self.status = "読込済みの履歴に一致がありません".into();
            }
        } else if let Some(matches) = &self.nav.matches {
            let current = self.repo.log.get(self.selected);
            let pos = matches
                .iter()
                .position(|id| current.is_some_and(|c| c.id == *id));
            if let Some(id) = next_match(matches, pos, reverse).cloned() {
                self.locate_commit(&id, &id, cx);
            } else {
                self.status = "全履歴に一致がありません".into();
            }
        } else if self.nav.search_job.is_none() {
            let token = Arc::new(AtomicBool::new(false));
            self.nav.search_job = Some(token.clone());
            self.status = "全履歴を検索中…".into();
            let dir = self.repo.dir.clone();
            let worker_token = token.clone();
            let job = cx
                .background_spawn(async move { whole_history(&dir, &query, &path, &worker_token) });
            cx.spawn(async move |weak, cx| {
                let result = job.await;
                let _ = weak.update(cx, |s, cx| {
                    if !s
                        .nav
                        .search_job
                        .as_ref()
                        .is_some_and(|job| Arc::ptr_eq(job, &token))
                    {
                        return;
                    }
                    s.nav.search_job = None;
                    if s.status == "全履歴を検索中…" {
                        s.status.clear();
                    }
                    match result {
                        Ok(matches) => {
                            s.nav.matches = Some(matches);
                            s.match_step(reverse, cx);
                        }
                        Err(error) => s.status = error,
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }
}

fn page_near_end(end: usize, rows: usize, commits: usize, limit: usize) -> bool {
    end.saturating_add(12) >= rows && commits >= limit
}

fn history_offset(handle: &UniformListScrollHandle, max_offset: f32) -> Pixels {
    handle
        .0
        .borrow()
        .base_handle
        .offset()
        .x
        .clamp(px(-max_offset), px(0.))
}

fn commit_position(repo: &Repo, rows: &[graph::Row], id: &str) -> Option<(usize, usize)> {
    let index = repo.log.iter().position(|c| c.id == id)?;
    let row = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| !row.pending)
        .nth(index)
        .map_or(index, |(index, _)| index);
    Some((index, row))
}

fn next_match<T>(matches: &[T], current: Option<usize>, reverse: bool) -> Option<&T> {
    let count = matches.len();
    if count == 0 {
        return None;
    }
    let i = match (current, reverse) {
        (Some(i), true) => (i + count - 1) % count,
        (Some(i), false) => (i + 1) % count,
        (None, true) => count - 1,
        (None, false) => 0,
    };
    matches.get(i)
}

fn text_matches<const N: usize>(fields: [&str; N], query: &str) -> bool {
    fields
        .iter()
        .any(|field| field.to_lowercase().contains(query))
}

fn whole_history(
    dir: &std::path::Path,
    query: &str,
    path: &str,
    cancel: &AtomicBool,
) -> git::Result<Vec<String>> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.current_dir(dir)
        .args([
            "--literal-pathspecs",
            "log",
            "--all",
            "--date-order",
            "--full-history",
            "--no-show-signature",
            "-z",
            "--format=%H%x00%an%x00%ae%x00%s%x00%b",
            "--",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if !path.is_empty() {
        cmd.arg(path);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    std::thread::scope(|scope| {
        let output = scope.spawn(move || {
            let mut data = Vec::new();
            stdout.read_to_end(&mut data).map(|_| data)
        });
        let errors = scope.spawn(move || {
            let mut data = String::new();
            let _ = stderr.read_to_string(&mut data);
            data
        });
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Ok(Vec::new());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error.to_string());
                }
            }
        };
        if !status.success() {
            return Err(errors.join().unwrap().trim().to_string());
        }
        let data = output.join().unwrap().map_err(|e| e.to_string())?;
        let data = String::from_utf8_lossy(&data);
        let fields: Vec<_> = data.split_terminator('\0').collect();
        Ok(fields
            .as_chunks::<5>()
            .0
            .iter()
            .take_while(|_| !cancel.load(Ordering::Relaxed))
            .filter(|fields| text_matches(**fields, query))
            .map(|fields| fields[0].to_string())
            .collect())
    })
}
type RefTree<'a> = BTreeMap<&'a str, RefNode<'a>>;

#[derive(Default)]
struct RefNode<'a> {
    refs: Vec<(&'a str, &'a str)>,
    children: RefTree<'a>,
}

fn insert_ref<'a>(tree: &mut RefTree<'a>, short: &'a str, name: &'a str, hash: &'a str) {
    let mut children = tree;
    let mut parts = short.split('/').peekable();
    while let Some(part) = parts.next() {
        let node = children.entry(part).or_default();
        if parts.peek().is_none() {
            node.refs.push((name, hash));
            return;
        }
        children = &mut node.children;
    }
}

impl Weft {
    fn load_more(&mut self, cx: &mut Cx) {
        if !self.busy && self.repo.log.len() >= self.opt.limit {
            let mut visit = self.visit();
            self.opt.limit += 1000;
            visit.options.limit = self.opt.limit;
            visit.scroll = false;
            self.nav.pending = Some(visit);
            self.refresh(cx);
        }
    }

    fn favorites_key(&self) -> String {
        format!("ref-favorites:{}", self.repo.dir.to_string_lossy())
    }

    fn is_favorite(&self, name: &str) -> bool {
        self.layout
            .get(&self.favorites_key())
            .is_some_and(|list| list.split('\n').any(|item| item == name))
    }

    fn toggle_favorite(&mut self, name: &str) {
        let key = self.favorites_key();
        let mut list: Vec<_> = self.layout.get(&key).unwrap_or_default().lines().collect();
        if list.contains(&name) {
            list.retain(|item| *item != name);
        } else {
            list.push(name);
        }
        self.layout.set(&key, list.join("\n"));
    }

    fn tree_key(&self, key: &str) -> String {
        format!("ref-tree:{}:{key}", self.repo.dir.to_string_lossy())
    }

    fn tree_closed(&self, key: &str) -> bool {
        self.layout.get(&self.tree_key(key)) == Some("closed")
    }

    fn tree_heading(
        &self,
        key: String,
        label: &str,
        closed: bool,
        depth: usize,
        cx: &Cx,
    ) -> Stateful<Div> {
        click(
            cx,
            SharedString::from(key.clone()),
            grow().child(format!("{}  {label}", if closed { "▸" } else { "▾" })),
            move |s, _, _| {
                let key = s.tree_key(&key);
                let value = if s.layout.get(&key) == Some("closed") {
                    "open"
                } else {
                    "closed"
                };
                s.layout.set(&key, value.into());
            },
        )
        .pl(px(8. + 10. * depth as f32))
        .text_size(px(12.))
    }

    fn ref_group(&self, key: &str, label: &str, tree: &RefTree, searching: bool, cx: &Cx) -> Div {
        let closed = !searching && self.tree_closed(key);
        col()
            .flex_none()
            .child(self.tree_heading(key.to_owned(), label, closed, 0, cx))
            .when(!closed, |e| {
                e.child(self.ref_tree(key, tree, searching, 1, cx))
            })
    }

    fn ref_tree(
        &self,
        parent: &str,
        tree: &RefTree,
        searching: bool,
        depth: usize,
        cx: &Cx,
    ) -> Div {
        let mut group = col().flex_none();
        for (label, node) in tree {
            let key = format!("{parent}/{label}");
            if !node.children.is_empty() {
                let closed = !searching && self.tree_closed(&key);
                group = group
                    .child(self.tree_heading(key.clone(), label, closed, depth, cx))
                    .when(!closed, |e| {
                        e.child(self.ref_tree(&key, &node.children, searching, depth + 1, cx))
                    });
            }
            for &(name, hash) in &node.refs {
                group = group.child(self.ref_leaf(parent, label, name, hash, depth, cx));
            }
        }
        group
    }

    fn ref_leaf(
        &self,
        parent: &str,
        leaf: &str,
        name: &str,
        hash: &str,
        depth: usize,
        cx: &Cx,
    ) -> Div {
        let local = name.strip_prefix("refs/heads/").map(str::to_owned);
        let target = name.to_owned();
        let active = local.as_deref() == Some(self.repo.branch.as_str());
        let color = self
            .rows
            .iter()
            .find(|r| {
                r.labels
                    .iter()
                    .any(|label| name.splitn(3, '/').nth(2) == Some(label))
            })
            .map_or(0, |r| r.lane.color);
        let favorite = self.is_favorite(name);
        let filter = name.to_owned();
        let hash = hash.to_owned();
        let id = format!("{parent}:{name}");
        let name = name.to_owned();
        row()
            .gap_0()
            .min_w_0()
            .child(
                click(
                    cx,
                    SharedString::from(id.clone()),
                    row()
                        .min_w_0()
                        .w_full()
                        .child(
                            div()
                                .size(px(8.))
                                .flex_none()
                                .rounded_full()
                                .bg(rgb(COLORS[color])),
                        )
                        .child(
                            grow()
                                .when(active, |r| r.font_weight(FontWeight::BOLD))
                                .child(leaf.to_owned()),
                        ),
                    move |s, _, cx| s.locate_commit(&hash, &filter, cx),
                )
                .flex_1()
                .min_w_0()
                .pl(px(8. + 10. * depth as f32))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, _, _, cx| {
                        if !active
                            && !s.busy
                            && !s.has_overlay()
                            && (local.is_some() || target.starts_with("refs/remotes/"))
                        {
                            if local.is_some() {
                                s.rebase_form = Some(rebase_ui::Form::Branch(target.clone()));
                            } else {
                                s.plan_rebase(target.clone(), cx);
                            }
                            cx.notify();
                        }
                    }),
                ),
            )
            .child(
                click(
                    cx,
                    SharedString::from(format!("favorite:{id}")),
                    if favorite { "★" } else { "☆" },
                    move |s, _, _| s.toggle_favorite(&name),
                )
                .px(px(4.)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_cycles_in_both_directions() {
        let entries = ["first", "middle", "last"];
        assert_eq!(next_match(&entries, Some(2), false), Some(&"first"));
        assert_eq!(next_match(&entries, Some(0), true), Some(&"last"));
        assert_eq!(next_match(&entries, None, false), Some(&"first"));
        assert_eq!(next_match(&entries, None, true), Some(&"last"));
        assert_eq!(next_match::<&str>(&[], None, false), None);
    }

    #[test]
    fn tree_can_contain_favorite_names_shared_by_branch_and_tag() {
        let mut tree = RefTree::new();
        insert_ref(&mut tree, "team/task", "refs/heads/team/task", "branch");
        insert_ref(&mut tree, "team/task", "refs/tags/team/task", "tag");
        assert_eq!(tree["team"].children["task"].refs.len(), 2);
    }

    #[test]
    fn exact_last_page_causes_only_one_probe() {
        assert!(page_near_end(10_001, 10_001, 10_000, 10_000));
        assert!(!page_near_end(10_001, 10_001, 10_000, 11_000));
        assert!(!page_near_end(9000, 10_001, 10_000, 10_000));
    }

    #[test]
    fn additional_pages_preserve_selected_identity_and_pending_row() {
        let mut repo = Repo {
            head: "10000".into(),
            files: vec![File {
                path: "work".into(),
                kind: 'M',
                ..Default::default()
            }],
            ..Default::default()
        };
        for page in 0..10 {
            repo.log.extend((0..1000).map(|offset| {
                let i = 10_000 - page * 1000 - offset;
                git::Commit {
                    id: i.to_string(),
                    parents: if i > 1 {
                        vec![(i - 1).to_string()]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                }
            }));
            let rows = graph::layout(&repo, false, false);
            assert_eq!(rows.len(), repo.log.len() + 1);
            assert!(rows[0].pending);
            let mut unique = std::collections::HashSet::new();
            assert!(repo.log.iter().all(|commit| unique.insert(&commit.id)));
            assert_eq!(commit_position(&repo, &rows, "9001"), Some((999, 1000)));
        }
    }

    #[test]
    fn whole_history_matches_metadata_and_literal_paths() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        git(path, &["init", "-q"]).unwrap();
        let file = "資料[1].txt";
        let commit = |message: &str| {
            git(
                path,
                &[
                    "-c",
                    "user.name=Weft Tester",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "-qm",
                    message,
                ],
            )
            .unwrap();
            git(path, &["rev-parse", "HEAD"]).unwrap().trim().to_owned()
        };
        std::fs::write(path.join(file), "expected").unwrap();
        git(path, &["add", "--", file]).unwrap();
        let first = commit("First");
        std::fs::write(path.join("資料1.txt"), "other").unwrap();
        git(path, &["add", "--", "資料1.txt"]).unwrap();
        let second = commit("Second");
        let cancel = AtomicBool::new(false);
        assert_eq!(
            whole_history(path, "weft tester", file, &cancel).unwrap(),
            [first]
        );
        assert_eq!(
            whole_history(path, "second", "", &cancel).unwrap(),
            [second]
        );
        assert!(
            whole_history(path, "", "", &AtomicBool::new(true))
                .unwrap()
                .is_empty()
        );
    }
}
