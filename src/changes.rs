use super::*;
use crate::ui::*;
use gpui_component::{
    input::{Input, Textarea},
    scroll::ScrollableElement,
};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
};

impl Weft {
    pub(crate) fn unstage(&mut self, path: Option<String>, cx: &mut Cx) {
        let Some(path) = path else { return };
        let mut args = if self.repo.head.is_empty() {
            vec!["rm", "--cached", "-r", "--"]
        } else {
            vec!["restore", "--staged", "--"]
        };
        args.push(&path);
        self.run(args.into_iter().map(String::from).collect(), cx)
    }
    pub(crate) fn changes_view(&mut self, cx: &mut Cx, width: f32) -> Div {
        let pane_width = self
            .layout
            .size("changes_width", width * 0.38)
            .clamp(280., (width - 300.).max(280.));
        let editor_height = self.layout.size("message_height", 124.).clamp(56., 200.);
        let mut side = col()
            .w(px(pane_width))
            .bg(rgb(BG))
            .border_r_1()
            .border_color(rgb(RULE))
            .child(
                band(48.)
                    .child(bold().text_size(px(15.)).child("ローカルの変更"))
                    .child(grow())
                    .child(btn(cx, "まとめて操作…", |s, w, cx| {
                        s.open_batch(w, cx)
                    })),
            )
            .child(
                band(38.)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.work.filter)),
                    )
                    .child(btn(
                        cx,
                        if self.work.tree {
                            "一覧"
                        } else {
                            "ツリー"
                        },
                        |s, _, _| s.work.tree = !s.work.tree,
                    )),
            );
        if self.repo.op == "rebase" {
            side = side.child(self.rebase_banner(cx));
        } else if !self.repo.op.is_empty() {
            let mut op = band(42.)
                .bg(rgb(0xfff2db))
                .child(format!("{} 中", self.repo.op))
                .child(btn(cx, "中止", |s, _, _| {
                    s.ask(
                        "中止",
                        &[&s.repo.op.clone(), "--abort"],
                        "進行中の操作と解決作業を取り消します。",
                    )
                }));
            if !self.files.iter().any(|f| f.kind == 'U') {
                op = op.child(btn(cx, "続行", |s, _, _| {
                    s.ask(
                        "続行",
                        &[&s.repo.op.clone(), "--continue"],
                        "ステージした内容で続行します。",
                    )
                }))
            }
            side = side.child(op)
        }
        let staged = self.files.iter().filter(|f| f.staged).count();
        side = side.child(
            col()
                .id("groups")
                .track_focus(&self.work.list_focus)
                .flex_1()
                .min_h_0()
                .when(self.work.preview, |e| e.child(self.staged_preview(cx)))
                .when(!self.work.preview, |e| {
                    e.child(self.files(cx, Some(false)))
                        .child(self.files(cx, Some(true)))
                }),
        );
        side = side.child(self.divider("message_height", editor_height, true, true, cx));
        let mut editor = col()
            .flex_none()
            .gap(px(9.))
            .p(px(14.))
            .border_t_1()
            .border_color(rgb(RULE))
            .child(self.commit_header(cx))
            .child(Textarea::new(&self.message).h(px(editor_height)));
        let submit = if let Some(mode) = &self.amend {
            if staged > 0 {
                editor = editor.child(
                    row()
                        .child(toggle(
                            cx,
                            "ステージ済みの変更を含める",
                            mode.include,
                            |s, _, _| {
                                if let Some(mode) = &mut s.amend {
                                    mode.include = !mode.include
                                }
                            },
                        ))
                        .child(small().child(format!("{staged} 件"))),
                );
            }
            editor = editor.child(btn(cx, "修正後のコミットを確認", |s, _, cx| {
                s.preview_amend(false, cx)
            }));
            if mode.include && staged > 0 {
                "直前のコミットを更新".into()
            } else {
                "メッセージを更新".into()
            }
        } else {
            editor = editor.child(btn(
                cx,
                format!("コミット予定 {staged} 件"),
                |s, _, _| s.work.preview = !s.work.preview,
            ));
            format!("コミット（{} ファイル）", staged)
        };
        editor = editor
            .child(toggle(
                cx,
                "Signed-off-by を追加",
                self.sign,
                |s, _, _| s.sign = !s.sign,
            ))
            .child(
                primary(btn(cx, submit, |s, _, cx| s.commit(cx)))
                    .justify_center()
                    .h(px(34.)),
            );
        row()
            .items_stretch()
            .gap_0()
            .flex_1()
            .min_w_0()
            .child(side.when(self.repo.op != "rebase", |e| e.child(editor)))
            .child(self.divider("changes_width", pane_width, false, false, cx))
            .child(self.diff(cx))
    }
}

type FileKey = (bool, String);

pub(crate) struct Changes {
    filter: Entity<InputState>,
    list_focus: FocusHandle,
    list_scroll: [ScrollHandle; 2],
    preview_scroll: ScrollHandle,
    scroll_file: Cell<Option<usize>>,
    tree: bool,
    reset_inputs_pending: bool,
    collapsed: HashSet<(PathBuf, bool, String)>,
    reviewed: HashMap<(PathBuf, FileKey), String>,
    review_revision: u64,
    pub(crate) preview: bool,
    pub(crate) conflict: Option<crate::conflict::ConflictView>,
    pub(crate) conflict_controls: crate::conflict::ConflictControls,
    pub(crate) pending_conflict: bool,
}

impl Changes {
    pub(crate) fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let filter = cx.new(|cx| InputState::new(w, cx).placeholder("パスで絞り込み"));
        cx.subscribe(&filter, |s, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. })
                && let Some(index) = s.visible_indices(cx).first().copied()
            {
                s.show_file(index, cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            filter,
            list_focus: cx.focus_handle(),
            list_scroll: std::array::from_fn(|_| ScrollHandle::new()),
            preview_scroll: ScrollHandle::new(),
            scroll_file: Cell::new(None),
            tree: true,
            reset_inputs_pending: false,
            collapsed: HashSet::new(),
            reviewed: HashMap::new(),
            review_revision: 0,
            preview: false,
            conflict: None,
            conflict_controls: crate::conflict::ConflictControls::new(w, cx),
            pending_conflict: false,
        }
    }
    pub(crate) fn reset(&mut self) {
        self.preview = false;
        self.tree = true;
        self.collapsed.clear();
        self.reviewed.clear();
        self.review_revision += 1;
        self.conflict = None;
        self.pending_conflict = false;
        self.scroll_file.set(None);
        self.list_scroll = std::array::from_fn(|_| ScrollHandle::new());
        self.preview_scroll = ScrollHandle::new();
        self.reset_inputs_pending = true;
    }

    pub(crate) fn after_commit(&mut self) {
        let reviewed = std::mem::take(&mut self.reviewed);
        self.reset();
        self.reviewed = reviewed;
    }

    pub(crate) fn reset_inputs(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.reset_inputs_pending {
            self.reset_inputs_pending = false;
            self.filter.update(cx, |s, cx| s.set_value("", w, cx));
            self.conflict_controls.reset(w, cx);
        }
    }
}

#[derive(Default)]
struct FileTree {
    folders: BTreeMap<String, Self>,
    files: Vec<usize>,
}

impl FileTree {
    fn add(&mut self, mut components: std::str::Split<'_, char>, index: usize) {
        if let Some(name) = components.next()
            && components.clone().next().is_some()
        {
            self.folders
                .entry(name.into())
                .or_default()
                .add(components, index);
        } else {
            self.files.push(index);
        }
    }

    fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.files.iter().copied().chain(
            self.folders
                .values()
                .flat_map(|folder| Box::new(folder.indices()) as Box<dyn Iterator<Item = usize>>),
        )
    }
}

fn fingerprint(dir: &std::path::Path, f: &File) -> git::Result<String> {
    if f.kind == 'U' {
        return Err("競合ファイルです".into());
    }
    let index = git(dir, &["ls-files", "--stage", "-z", "--", &f.path])?;
    let args = [
        "diff",
        "--raw",
        "--no-abbrev",
        "--no-ext-diff",
        "--",
        &f.path,
    ];
    let change = if f.staged {
        git(
            dir,
            &[
                "diff",
                "--cached",
                "--raw",
                "--no-abbrev",
                "--no-ext-diff",
                "--",
                &f.path,
            ],
        )?
    } else {
        git(dir, &args)?
    };
    let work = if f.staged || f.kind == 'D' {
        String::new()
    } else {
        git(dir, &["hash-object", "--no-filters", "--", &f.path])?
    };
    Ok(format!("{}\0{index}\0{change}\0{work}", f.kind))
}

impl Weft {
    pub(crate) fn review_files(&mut self, cx: &mut Cx) {
        self.work.review_revision += 1;
        let revision = self.work.review_revision;
        let dir = self.repo.dir.clone();
        let current: HashMap<_, _> = self
            .repo
            .files
            .iter()
            .map(|f| ((f.staged, f.path.clone()), f))
            .collect();
        self.work
            .reviewed
            .retain(|(root, key), _| root == &dir && current.contains_key(key));
        let checked: Vec<_> = self
            .work
            .reviewed
            .iter()
            .filter_map(|(key, mark)| {
                let file = current.get(&key.1)?;
                Some((key.clone(), (*file).clone(), mark.clone()))
            })
            .collect();
        if checked.is_empty() {
            return;
        }
        let job = cx.background_spawn(async move {
            checked
                .into_iter()
                .filter_map(|(key, file, old)| {
                    (fingerprint(&dir, &file).as_ref() != Ok(&old)).then_some((key, old))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |weak, cx| {
            let invalid = job.await;
            let _ = weak.update(cx, |s, cx| {
                if s.work.review_revision == revision {
                    for (key, old) in invalid {
                        if s.work.reviewed.get(&key) == Some(&old) {
                            s.work.reviewed.remove(&key);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_review(&mut self, i: usize, cx: &mut Cx) {
        let Some(f) = self.files.get(i).cloned().filter(|f| f.kind != 'U') else {
            return;
        };
        let dir = self.repo.dir.clone();
        let key = (dir.clone(), (f.staged, f.path.clone()));
        if self.work.reviewed.remove(&key).is_some() {
            return;
        }
        let epoch = self.epoch;
        let job = cx.background_spawn(async move { fingerprint(&dir, &f) });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |s, cx| {
                if s.epoch == epoch {
                    match result {
                        Ok(mark) => {
                            s.work.reviewed.insert(key, mark);
                        }
                        Err(e) => {
                            s.error = true;
                            s.status = e;
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn filter_path(&self, path: &str, cx: &Cx) -> bool {
        path.to_lowercase()
            .contains(&self.work.filter.read(cx).value().trim().to_lowercase())
    }

    pub(crate) fn changes_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        if !self.changes || self.dialog.is_some() || self.busy {
            return false;
        }
        let key = &event.keystroke;
        if self.conflict_key(event, w, cx) {
            return true;
        }
        if key.modifiers.control && key.key == "p" {
            self.work.filter.read(cx).focus_handle(cx).focus(w, cx);
            return true;
        }
        if key.key == "escape" && !self.work.filter.read(cx).value().is_empty() {
            self.work.filter.update(cx, |s, cx| s.set_value("", w, cx));
            return true;
        }
        if key.key == "escape" && self.work.preview {
            self.work.preview = false;
            return true;
        }
        if self.work.list_focus.is_focused(w) {
            let visible = self.visible_indices(cx);
            let pos = visible.iter().position(|&i| i == self.file);
            let next = match key.key.as_str() {
                "up" => pos
                    .and_then(|n| n.checked_sub(1))
                    .or_else(|| pos.is_none().then(|| visible.len().saturating_sub(1))),
                "down" => Some(pos.map_or(0, |n| n + 1)),
                "home" => Some(0),
                "end" => visible.len().checked_sub(1),
                "space" => {
                    self.toggle_review(self.file, cx);
                    return true;
                }
                _ => return false,
            };
            if let Some(i) = next.and_then(|n| visible.get(n)) {
                self.reveal_change_file(*i);
                self.show_file(*i, cx);
            }
            return true;
        }
        false
    }

    pub(crate) fn reveal_change_file(&self, i: usize) {
        if self.changes {
            self.work.scroll_file.set(Some(i));
        }
    }

    pub(crate) fn visible_indices(&self, cx: &Cx) -> Vec<usize> {
        if self.work.preview {
            return self
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.staged)
                .map(|(i, _)| i)
                .collect();
        }
        let mut result = Vec::new();
        for stage in [false, true] {
            let indices = self
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.staged == stage && self.filter_path(&f.path, cx));
            if self.work.tree {
                let mut tree = FileTree::default();
                for (i, f) in indices {
                    tree.add(f.path.split('/'), i);
                }
                self.collect_visible(&tree, "", stage, cx, &mut result);
            } else {
                result.extend(indices.map(|(i, _)| i));
            }
        }
        result
    }

    fn collect_visible(
        &self,
        tree: &FileTree,
        prefix: &str,
        stage: bool,
        cx: &Cx,
        result: &mut Vec<usize>,
    ) {
        for (name, subtree) in &tree.folders {
            let path = format!("{prefix}{name}/");
            if !self.folder_closed(stage, &path, cx) {
                self.collect_visible(subtree, &path, stage, cx, result);
            }
        }
        result.extend_from_slice(&tree.files);
    }

    fn folder_closed(&self, stage: bool, path: &str, cx: &Cx) -> bool {
        self.work.filter.read(cx).value().trim().is_empty()
            && self
                .work
                .collapsed
                .contains(&(self.repo.dir.clone(), stage, path.into()))
    }

    fn ask_files(&mut self, indices: &[usize], stage: bool, cx: &mut Cx) {
        let mut paths: Vec<_> = indices
            .iter()
            .filter_map(|i| self.files.get(*i))
            .filter(|f| f.kind != 'U' && f.staged == stage)
            .map(|f| f.path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        if paths.is_empty() {
            return;
        }
        let title = if stage {
            "ステージを取り消す"
        } else {
            "ステージする"
        };
        let mut args = if !stage {
            vec!["add", "-A", "--"]
        } else if self.repo.head.is_empty() {
            vec!["rm", "--cached", "-r", "--"]
        } else {
            vec!["restore", "--staged", "--"]
        };
        args.extend(paths.iter().map(String::as_str));
        self.ask(
            title,
            &args,
            &format!("{} ファイル\n\n{}", paths.len(), paths.join("\n")),
        );
        cx.notify();
    }

    fn file_row(&self, i: usize, label: &str, depth: usize, work: bool, cx: &Cx) -> Div {
        let f = &self.files[i];
        let (bg, fg) = match f.kind {
            'A' | '?' => (0xdcf5e6, 0x17784a),
            'D' | 'U' => (0xffdddd, 0xc4281c),
            _ => (0xfdf1d6, 0x7a4f00),
        };
        let reviewed = self
            .work
            .reviewed
            .contains_key(&(self.repo.dir.clone(), (f.staged, f.path.clone())));
        let select = click(
            cx,
            ("file", i),
            row()
                .w_full()
                .child(
                    row()
                        .size(px(16.))
                        .flex_none()
                        .justify_center()
                        .rounded(px(3.))
                        .bg(rgb(bg))
                        .text_color(rgb(fg))
                        .text_size(px(10.))
                        .child(f.kind.to_string()),
                )
                .child(grow().child(label.to_owned()))
                .child(small().child(f.stats.clone())),
            move |s, w, cx| {
                if work || s.changes {
                    s.work.list_focus.focus(w, cx);
                }
                s.show_file(i, cx);
            },
        )
        .flex_1()
        .min_w_0()
        .rounded_none()
        .text_size(px(12.));
        row()
            .pl(px((depth * 12) as f32))
            .when(i == self.file, |e| e.bg(rgb(SEL)))
            .child(select)
            .when(work && f.kind != 'U', |e| {
                e.child(
                    click(
                        cx,
                        ("file-review", i),
                        if reviewed {
                            "確認済み"
                        } else {
                            "確認する"
                        },
                        move |s, _, cx| s.toggle_review(i, cx),
                    )
                    .text_size(px(10.)),
                )
                .child(click(cx, ("file-actions", i), "…", move |s, w, cx| {
                    s.open_paths(&[i], w, cx)
                }))
            })
    }

    fn render_tree(
        &self,
        tree: &FileTree,
        prefix: &str,
        depth: usize,
        stage: bool,
        cx: &Cx,
        rows: &mut Vec<(Option<usize>, AnyElement)>,
    ) {
        for (name, subtree) in &tree.folders {
            let path = format!("{prefix}{name}/");
            let key = (self.repo.dir.clone(), stage, path.clone());
            let closed = self.folder_closed(stage, &path, cx);
            let indices: Vec<_> = subtree
                .indices()
                .filter(|i| self.files[*i].kind != 'U')
                .collect();
            rows.push((
                None,
                row()
                    .id(SharedString::from(path.clone()))
                    .pl(px((depth * 12) as f32))
                    .child(
                        click(
                            cx,
                            "folder",
                            grow().child(format!("{} {name}", if closed { "▸" } else { "▾" })),
                            move |s, _, cx| {
                                if s.work.filter.read(cx).value().trim().is_empty()
                                    && !s.work.collapsed.remove(&key)
                                {
                                    s.work.collapsed.insert(key.clone());
                                }
                            },
                        )
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.)),
                    )
                    .when(!indices.is_empty(), |e| {
                        let targets = indices.clone();
                        e.child(click(cx, "folder-actions", "…", move |s, w, cx| {
                            s.open_paths(&targets, w, cx)
                        }))
                        .child(btn(
                            cx,
                            if stage {
                                format!("解除 {}", indices.len())
                            } else {
                                format!("ステージ {}", indices.len())
                            },
                            move |s, _, cx| s.ask_files(&indices, stage, cx),
                        ))
                    })
                    .into_any_element(),
            ));
            if !closed {
                self.render_tree(subtree, &path, depth + 1, stage, cx, rows);
            }
        }
        for i in &tree.files {
            rows.push((
                Some(*i),
                self.file_row(
                    *i,
                    self.files[*i].path.rsplit('/').next().unwrap_or(""),
                    depth,
                    true,
                    cx,
                )
                .into_any_element(),
            ));
        }
    }

    pub(crate) fn files(&self, cx: &Cx, stage: Option<bool>) -> Div {
        let files: Vec<_> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| stage.is_none_or(|v| v == f.staged))
            .collect();
        let shown: Vec<_> = files
            .iter()
            .copied()
            .filter(|(_, f)| stage.is_none() || self.filter_path(&f.path, cx))
            .collect();
        let title = match stage {
            Some(false) => "未ステージ",
            Some(true) => "ステージ済み",
            None => "変更ファイル",
        };
        let indices: Vec<_> = shown
            .iter()
            .filter(|(_, f)| f.kind != 'U')
            .map(|(i, _)| *i)
            .collect();
        let header = row()
            .px(px(12.))
            .h(px(37.))
            .child(bold().text_size(px(12.)).child(format!(
                "{title}  {} / {}",
                shown.len(),
                files.len()
            )))
            .child(div().flex_1())
            .when_some(stage.filter(|_| !indices.is_empty()), |e, stage| {
                let targets = indices.clone();
                e.child(click(
                    cx,
                    ("group-actions", stage as usize),
                    "…",
                    move |s, w, cx| s.open_paths(&targets, w, cx),
                ))
                .child(btn(
                    cx,
                    if stage {
                        "表示中を解除"
                    } else {
                        "表示中をステージ"
                    },
                    move |s, _, cx| s.ask_files(&indices, stage, cx),
                ))
            });
        let mut entries = Vec::new();
        if let Some(stage) = stage.filter(|_| self.work.tree) {
            let mut tree = FileTree::default();
            for (i, f) in shown {
                tree.add(f.path.split('/'), i);
            }
            self.render_tree(&tree, "", 0, stage, cx, &mut entries);
        } else {
            entries.extend(shown.into_iter().map(|(i, f)| {
                (
                    Some(i),
                    self.file_row(i, &f.path, 0, stage.is_some(), cx)
                        .into_any_element(),
                )
            }));
        }
        let requested = self.work.scroll_file.get();
        let target = requested.and_then(|i| entries.iter().position(|(id, _)| *id == Some(i)));
        let list_content = col()
            .id(("files-scroll", stage.map_or(2, usize::from)))
            .flex_1()
            .children(entries.into_iter().map(|(_, row)| row));
        let section = col().child(header.flex_none());
        let section = if let Some(stage) = stage {
            let scroll = &self.work.list_scroll[usize::from(stage)];
            if let Some(i) = target {
                scroll.scroll_to_item(i);
                self.work.scroll_file.set(None);
            }
            section.flex_1().child(
                list_content
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .vertical_scrollbar(scroll),
            )
        } else {
            section.child(list_content.max_h(px(140.)).overflow_y_scrollbar())
        };
        section.pb(px(6.)).border_b_1().border_color(rgb(RULE))
    }

    fn staged_preview(&self, cx: &Cx) -> Div {
        let staged: Vec<_> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.staged)
            .collect();
        let scroll = &self.work.preview_scroll;
        if let Some(target) = self.work.scroll_file.get()
            && let Some(i) = staged.iter().position(|(i, _)| *i == target)
        {
            scroll.scroll_to_item(i);
            self.work.scroll_file.set(None);
        }
        let hidden = staged
            .iter()
            .filter(|(_, f)| !self.filter_path(&f.path, cx))
            .count();
        col()
            .flex_1()
            .child(band(36.).child(bold().child(format!(
                "ステージ済み {} 件 · 絞り込み外 {hidden} 件",
                staged.len()
            ))))
            .child(
                col()
                    .flex_1()
                    .children(
                        staged
                            .into_iter()
                            .map(|(i, f)| self.file_row(i, &f.path, 0, false, cx)),
                    )
                    .id("staged-preview-scroll")
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .vertical_scrollbar(scroll),
            )
    }
}

pub(crate) fn validate_file_batch(dir: &std::path::Path, args: &[&str]) -> git::Result<()> {
    let (staged, paths) = match args {
        ["add", "-A", "--", paths @ ..] => (false, paths),
        ["restore", "--staged", "--", paths @ ..] | ["rm", "--cached", "-r", "--", paths @ ..] => {
            (true, paths)
        }
        _ => return Ok(()),
    };
    if paths.is_empty() {
        return Err("ステージ操作の対象がありません。".into());
    }
    let mut status_args = vec![
        "status",
        "--porcelain=v1",
        "-z",
        "--no-renames",
        "-uall",
        "--",
    ];
    status_args.extend_from_slice(paths);
    let status = git(dir, &status_args)?;
    let mut available = HashSet::new();
    for entry in status.split_terminator('\0') {
        let Some((xy, path)) = entry.split_at_checked(3) else {
            continue;
        };
        if xy.contains('U') || matches!(xy, "AA " | "DD ") {
            continue;
        }
        if xy.as_bytes()[usize::from(!staged)] != b' ' && (!staged || xy != "?? ") {
            available.insert(path);
        }
    }
    for path in paths {
        if !available.contains(path)
            || (!staged
                && std::fs::symlink_metadata(dir.join(path))
                    .is_ok_and(|metadata| metadata.is_dir()))
        {
            return Err(format!(
                "対象が変更されました。変更一覧を更新して、対象を再確認してください。\n{path}"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{fingerprint, validate_file_batch};
    use crate::File;
    use crate::git::git;
    use std::fs;

    #[test]
    fn review_fingerprint_tracks_only_the_selected_version() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        git(dir, &["init", "-q"]).unwrap();
        fs::write(dir.join("selected"), "staged\n").unwrap();
        fs::write(dir.join("outside"), "other\n").unwrap();
        git(dir, &["add", "--", "selected"]).unwrap();
        let staged = File {
            path: "selected".into(),
            kind: 'A',
            staged: true,
            ..File::default()
        };
        let before = fingerprint(dir, &staged).unwrap();
        fs::write(dir.join("selected"), "unstaged\n").unwrap();
        let unstaged = File {
            kind: 'M',
            staged: false,
            ..staged.clone()
        };
        let work_before = fingerprint(dir, &unstaged).unwrap();
        assert_eq!(fingerprint(dir, &staged).unwrap(), before);
        fs::write(dir.join("outside"), "changed elsewhere\n").unwrap();
        assert_eq!(fingerprint(dir, &unstaged).unwrap(), work_before);
        fs::write(dir.join("selected"), "edited again\n").unwrap();
        assert_ne!(fingerprint(dir, &unstaged).unwrap(), work_before);
    }

    #[test]
    fn batch_stages_only_the_confirmed_literal_paths() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        git(dir, &["init", "-q"]).unwrap();
        fs::create_dir(dir.join("folder")).unwrap();
        fs::write(dir.join("folder/[confirmed].txt"), "yes\n").unwrap();
        fs::write(dir.join("folder/hidden.txt"), "no\n").unwrap();
        let args = ["add", "-A", "--", "folder/[confirmed].txt"];
        validate_file_batch(dir, &args).unwrap();
        git(dir, &args).unwrap();
        let staged = git(dir, &["ls-files", "-z"]).unwrap();
        assert_eq!(staged, "folder/[confirmed].txt\0");
        assert!(validate_file_batch(dir, &args).is_err());
    }

    #[test]
    fn batch_rejects_a_path_replaced_with_a_directory() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        git(dir, &["init", "-q"]).unwrap();
        fs::write(dir.join("file"), "tracked").unwrap();
        git(dir, &["add", "--", "file"]).unwrap();
        git(
            dir,
            &[
                "-c",
                "user.name=Weft",
                "-c",
                "user.email=weft@example.test",
                "commit",
                "-qm",
                "base",
            ],
        )
        .unwrap();
        fs::remove_file(dir.join("file")).unwrap();
        fs::create_dir(dir.join("file")).unwrap();
        fs::write(dir.join("file/unconfirmed"), "new").unwrap();
        assert!(validate_file_batch(dir, &["add", "-A", "--", "file"]).is_err());
    }
}
