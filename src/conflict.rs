use super::*;
use crate::ui::*;
use gpui_component::{input::Input, scroll::ScrollableElement};
use std::{fs, io::Write, path::Path, process::Command};

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Ours,
    Theirs,
    Both,
}

enum Segment {
    Context(String),
    Choice {
        ours: String,
        theirs: String,
        side: Option<Side>,
    },
}

impl Segment {
    fn text(&self) -> Option<String> {
        match self {
            Self::Context(text) => Some(text.clone()),
            Self::Choice { ours, theirs, side } => Some(match (*side)? {
                Side::Ours => ours.clone(),
                Side::Theirs => theirs.clone(),
                Side::Both => format!("{ours}{theirs}"),
            }),
        }
    }
}

#[derive(Clone, PartialEq)]
struct Snapshot {
    index: String,
    work: Vec<u8>,
}

pub(crate) struct ConflictView {
    dir: PathBuf,
    path: String,
    snapshot: Snapshot,
    segments: Vec<Segment>,
    diff: String,
    sync: bool,
    show_work: bool,
    saved: bool,
    crlf: bool,
}

fn snapshot(dir: &Path, path: &str) -> git::Result<Snapshot> {
    let index = git(dir, &["ls-files", "-u", "-z", "--", path])?;
    if index.is_empty() {
        return Err("競合情報が変更されました。更新してください。".into());
    }
    let path = dir.join(path);
    let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !metadata.is_file()
        || path
            .canonicalize()
            .ok()
            .zip(dir.canonicalize().ok())
            .is_none_or(|(file, dir)| !file.starts_with(dir))
        || metadata.len() > 512_000
    {
        return Err("通常のテキストファイルを 512 KB まで表示できます。".into());
    }
    let work = fs::read(path).map_err(|e| e.to_string())?;
    Ok(Snapshot { index, work })
}

fn parse_merge(data: &str, marker_size: usize) -> git::Result<Vec<Segment>> {
    let start = format!("{} WEFT_OURS", "<".repeat(marker_size));
    let base = format!("{} WEFT_BASE", "|".repeat(marker_size));
    let divider = "=".repeat(marker_size);
    let end = format!("{} WEFT_THEIRS", ">".repeat(marker_size));
    let mut lines = data.split_inclusive('\n');
    let mut segments = Vec::new();
    let mut context = String::new();
    while let Some(line) = lines.next() {
        if line.trim_end_matches(['\r', '\n']) != start {
            context.push_str(line);
            continue;
        }
        if !context.is_empty() {
            segments.push(Segment::Context(std::mem::take(&mut context)));
        }
        let mut collect = |marker: &str| -> git::Result<String> {
            let mut text = String::new();
            for line in lines.by_ref() {
                if line.trim_end_matches(['\r', '\n']) == marker {
                    return Ok(text);
                }
                text.push_str(line);
            }
            Err("競合区間を読み取れませんでした。".into())
        };
        let ours = collect(&base)?;
        collect(&divider)?;
        let theirs = collect(&end)?;
        segments.push(Segment::Choice {
            ours,
            theirs,
            side: None,
        });
    }
    if !context.is_empty() {
        segments.push(Segment::Context(context));
    }
    Ok(segments)
}

impl ConflictView {
    fn load(dir: PathBuf, path: String) -> git::Result<Self> {
        let snapshot = snapshot(&dir, &path)?;
        let mut stages = [""; 3];
        for entry in snapshot.index.split_terminator('\0') {
            let Some((meta, _)) = entry.split_once('\t') else {
                continue;
            };
            let fields: Vec<_> = meta.split_whitespace().collect();
            if let [mode, id, stage] = fields.as_slice()
                && matches!(*mode, "100644" | "100755")
                && let Some(i) = stage.parse::<usize>().ok().and_then(|s| s.checked_sub(1))
                && let Some(slot) = stages.get_mut(i)
            {
                *slot = id;
            }
        }
        if stages.contains(&"") {
            return Err("追加・削除またはファイル種類の競合です。作業ファイルを編集してから登録してください。".into());
        }
        let mut blobs = Vec::new();
        for id in stages {
            let data = git(&dir, &["cat-file", "-s", id])?;
            if data
                .trim()
                .parse::<usize>()
                .map_or(true, |size| size > 512_000)
            {
                return Err("競合の各バージョンを 512 KB まで表示できます。".into());
            }
            blobs.push(text(&command(&dir, &["cat-file", "blob", id])?.stdout)?);
        }
        let marker_size = 32;
        for blob in &blobs {
            if blob.lines().any(|line| {
                line.starts_with(&"<".repeat(marker_size))
                    || line.starts_with(&"|".repeat(marker_size))
                    || line.starts_with(&">".repeat(marker_size))
                    || line.starts_with(&"=".repeat(marker_size))
            }) || (!blob.is_empty() && !blob.ends_with('\n'))
            {
                return Err(
                    "競合マーカーに似た行、または末尾改行のないファイルを手動で解決してください。"
                        .into(),
                );
            }
        }
        let work = text(&snapshot.work)?;
        let crlf = work.contains("\r\n")
            && work
                .match_indices('\n')
                .all(|(i, _)| i > 0 && work.as_bytes()[i - 1] == b'\r')
            && blobs.iter().all(|s| !s.contains("\r\n"));
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        for (name, blob) in ["base", "ours", "theirs"].into_iter().zip(blobs) {
            fs::write(tmp.path().join(name), blob).map_err(|e| e.to_string())?;
        }
        let merged = command(
            tmp.path(),
            &[
                "merge-file",
                "-p",
                "--diff3",
                "--marker-size",
                "32",
                "-L",
                "WEFT_OURS",
                "-L",
                "WEFT_BASE",
                "-L",
                "WEFT_THEIRS",
                "ours",
                "base",
                "theirs",
            ],
        )?;
        if !matches!(merged.status.code(), Some(0..=127))
            || merged.stdout.is_empty() && !merged.status.success()
        {
            return Err(String::from_utf8_lossy(&merged.stderr).into_owned());
        }
        let segments = parse_merge(&text(&merged.stdout)?, marker_size)?;
        let diff = git(
            &dir,
            &[
                "diff",
                "--cc",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                &path,
            ],
        )?;
        Ok(Self {
            dir,
            path,
            snapshot,
            segments,
            diff,
            sync: true,
            show_work: false,
            saved: false,
            crlf,
        })
    }

    fn preview(&self) -> Option<String> {
        let preview: String = self
            .segments
            .iter()
            .map(Segment::text)
            .collect::<Option<_>>()?;
        Some(if self.crlf {
            preview.replace('\n', "\r\n")
        } else {
            preview
        })
    }

    fn save(&mut self) -> git::Result<()> {
        let result = self
            .preview()
            .ok_or("すべての競合区間で採用する側を選んでください。")?;
        if snapshot(&self.dir, &self.path)? != self.snapshot {
            return Err(
                "作業ファイルまたはインデックスが変更されました。更新して再確認してください。"
                    .into(),
            );
        }
        let target = self.dir.join(&self.path);
        let parent = target.parent().ok_or("保存先が見つかりません。")?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        tmp.as_file()
            .set_permissions(
                fs::metadata(&target)
                    .map_err(|e| e.to_string())?
                    .permissions(),
            )
            .map_err(|e| e.to_string())?;
        tmp.write_all(result.as_bytes())
            .map_err(|e| e.to_string())?;
        if snapshot(&self.dir, &self.path)? != self.snapshot {
            return Err("作業ファイルまたはインデックスが変更されました。".into());
        }
        tmp.persist(&target).map_err(|e| e.error.to_string())?;
        self.snapshot.work = result.into_bytes();
        self.diff = git(
            &self.dir,
            &[
                "diff",
                "--cc",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                &self.path,
            ],
        )?;
        self.saved = true;
        Ok(())
    }

    fn resolve(&self) -> git::Result<()> {
        if (!self.saved && has_markers(&self.snapshot.work))
            || snapshot(&self.dir, &self.path)? != self.snapshot
        {
            return Err("作業ファイルが変更されました。内容を再確認して保存してください。".into());
        }
        git(&self.dir, &["add", "--", &self.path])?;
        Ok(())
    }
}

fn command(dir: &Path, args: &[&str]) -> git::Result<std::process::Output> {
    let mut cmd = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.current_dir(dir)
        .args(args)
        .output()
        .map_err(|e| e.to_string())
}

fn text(data: &[u8]) -> git::Result<String> {
    if data.contains(&0) {
        return Err("バイナリファイルを手動で解決してください。".into());
    }
    String::from_utf8(data.to_vec())
        .map_err(|_| "UTF-8 以外のファイルを手動で解決してください。".into())
}

pub(crate) struct ConflictControls {
    input: Entity<InputState>,
    searching: bool,
    wrap: bool,
    zoom: f32,
    active: Option<usize>,
    scroll: ScrollHandle,
}

impl ConflictControls {
    pub(crate) fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("競合の内容を検索"));
        cx.subscribe(&input, |s, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { shift, .. } = event {
                s.move_conflict(!shift, true, cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            input,
            searching: false,
            wrap: true,
            zoom: 12.,
            active: None,
            scroll: ScrollHandle::new(),
        }
    }
    pub(crate) fn reset(&mut self, w: &mut Window, cx: &mut Cx) {
        self.input.update(cx, |s, cx| s.set_value("", w, cx));
        self.searching = false;
        self.active = None;
        self.scroll = ScrollHandle::new();
    }
}

fn whole_file_args(theirs: bool, path: &str) -> [&str; 4] {
    [
        "checkout",
        if theirs { "--theirs" } else { "--ours" },
        "--",
        path,
    ]
}

fn whole_file_choices(path: &str, cx: &Cx) -> Div {
    let mut choices = row()
        .flex_none()
        .flex_wrap()
        .p(px(5.))
        .border_b_1()
        .border_color(rgb(RULE));
    for (theirs, label) in [
        (false, "現在側のファイル全体を採用"),
        (true, "相手側のファイル全体を採用"),
    ] {
        let path = path.to_owned();
        choices = choices.child(btn(cx, label, move |s, _, _| {
            s.ask(
                label,
                &whole_file_args(theirs, &path),
                &format!("作業ファイルを選んだ側の内容で置き換えます。\n{path}"),
            );
        }));
    }
    choices
}

fn has_markers(work: &[u8]) -> bool {
    String::from_utf8_lossy(work).lines().any(|line| {
        ['<', '>'].iter().any(|marker| {
            let n = line.bytes().take_while(|c| *c == *marker as u8).count();
            n >= 3 && line.as_bytes().get(n) == Some(&b' ')
        })
    })
}

fn pane(label: &str, content: String, view: &ConflictControls) -> Div {
    let text = mono()
        .text_size(px(view.zoom))
        .line_height(px(view.zoom * 1.5))
        .when(view.wrap, |e| e.whitespace_normal())
        .when(!view.wrap, |e| e.whitespace_nowrap())
        .child(content);
    let container = col()
        .flex_1()
        .child(bold().text_size(px(12.)).child(label.to_owned()));
    if view.wrap {
        container.child(text)
    } else {
        container.child(div().min_w_0().child(text).overflow_x_scrollbar())
    }
}

impl Weft {
    pub(crate) fn conflict_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        let controls = &mut self.work.conflict_controls;
        if self.work.conflict.is_none() {
            return false;
        }
        if event.keystroke.key == "escape" && controls.searching {
            controls.searching = false;
            self.focus.focus(w, cx);
            return true;
        }
        if event.keystroke.key == "f" && event.keystroke.modifiers.control {
            self.open_conflict_search(w, cx);
            return true;
        }
        false
    }

    fn open_conflict_search(&mut self, w: &mut Window, cx: &mut Cx) {
        let controls = &mut self.work.conflict_controls;
        controls.searching = true;
        if let Some(view) = &mut self.work.conflict {
            view.show_work = false;
        }
        controls.input.read(cx).focus_handle(cx).focus(w, cx);
    }

    fn move_conflict(&mut self, forward: bool, search: bool, cx: &mut Cx) {
        let Some(view) = &self.work.conflict else {
            return;
        };
        let controls = &mut self.work.conflict_controls;
        let pattern = controls.input.read(cx).value().trim().to_lowercase();
        let items: Vec<_> = view
            .segments
            .iter()
            .enumerate()
            .filter_map(|(i, segment)| {
                let matches = match segment {
                    Segment::Choice { ours, theirs, .. } => {
                        !search
                            || ours.to_lowercase().contains(&pattern)
                            || theirs.to_lowercase().contains(&pattern)
                    }
                    Segment::Context(text) => search && text.to_lowercase().contains(&pattern),
                };
                (matches && (!search || !pattern.is_empty())).then_some(i)
            })
            .collect();
        let next = if forward {
            items
                .iter()
                .copied()
                .find(|i| controls.active.is_none_or(|j| *i > j))
                .or_else(|| items.first().copied())
        } else {
            items
                .iter()
                .rev()
                .copied()
                .find(|i| controls.active.is_none_or(|j| *i < j))
                .or_else(|| items.last().copied())
        };
        if let Some(i) = next {
            controls.active = Some(i);
            controls.scroll.scroll_to_item(i);
        } else {
            self.status = "一致する区間がありません。".into();
        }
    }

    pub(crate) fn load_conflict(&mut self, cx: &mut Cx) -> bool {
        self.work.pending_conflict = false;
        let Some(f) = self
            .files
            .get(self.file)
            .filter(|f| self.changes && f.kind == 'U')
        else {
            self.work.conflict = None;
            return false;
        };
        let dir = self.repo.dir.clone();
        let path = f.path.clone();
        let old = self.work.conflict.take();
        let epoch = self.epoch;
        self.work.pending_conflict = true;
        let job = cx.background_spawn(async move { ConflictView::load(dir, path) });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |s, cx| {
                if s.epoch != epoch {
                    return;
                }
                s.work.pending_conflict = false;
                match result {
                    Ok(new) => {
                        s.work.conflict = Some(
                            old.filter(|old| {
                                old.dir == new.dir
                                    && old.path == new.path
                                    && old.snapshot == new.snapshot
                            })
                            .unwrap_or(new),
                        );
                    }
                    Err(e) => {
                        s.status = e;
                        s.error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    fn conflict_write(&mut self, resolve: bool, cx: &mut Cx) {
        let Some(mut view) = self.work.conflict.take() else {
            return;
        };
        self.busy = true;
        let epoch = self.epoch;
        let job = cx.background_spawn(async move {
            let result = if resolve { view.resolve() } else { view.save() };
            (result, view)
        });
        cx.spawn(async move |weak, cx| {
            let (result, view) = job.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                if s.epoch == epoch {
                    s.work.conflict = Some(view);
                }
                s.error = result.is_err();
                match result {
                    Ok(()) if resolve => s.reload_after_edit(cx),
                    Ok(()) => s.status = "作業ファイルを保存しました。".into(),
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn conflict_view(&self, cx: &Cx) -> Div {
        let mut panel = col().flex_1();
        let Some(f) = self.files.get(self.file) else {
            return panel;
        };
        let path = f.path.clone();
        panel = panel.child(band(40.).child(grow().child(path.clone())).child(btn(
            cx,
            if self.viewer.maximized {
                "元のサイズ"
            } else {
                "最大化"
            },
            |s, _, _| s.viewer.maximized = !s.viewer.maximized,
        )));
        if self.work.pending_conflict || self.busy && self.work.conflict.is_none() {
            return panel.child(band(36.).child("読み込み中…"));
        }
        panel = panel.child(whole_file_choices(&path, cx));
        let Some(view) = &self.work.conflict else {
            return panel.child(
                col()
                    .p(px(12.))
                    .gap(px(8.))
                    .child(self.status.clone())
                    .child(btn(
                        cx,
                        "手動で解決した内容を登録",
                        move |s, _, _| {
                            s.ask(
                                "解決済みとして登録",
                                &["add", "--", &path],
                                "作業ファイルの編集結果を確認してから登録してください。",
                            );
                        },
                    )),
            );
        };
        let controls = &self.work.conflict_controls;
        if self.repo.op == "rebase" {
            panel = panel.child(
                small()
                    .px(px(10.))
                    .child("リベース中は「現在側」が取り込み先と適用済みの変更、「相手側」が今適用しているコミットです。"),
            );
        }
        panel = panel
            .child(
                band(38.)
                    .child(toggle(cx, "左右を同期", view.sync, |s, _, _| {
                        if let Some(view) = &mut s.work.conflict {
                            view.sync = !view.sync
                        }
                    }))
                    .child(toggle(
                        cx,
                        "作業中の差分",
                        view.show_work,
                        |s, _, _| {
                            if let Some(view) = &mut s.work.conflict {
                                view.show_work = !view.show_work
                            }
                        },
                    )),
            )
            .child(
                row()
                    .flex_wrap()
                    .px(px(12.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(rgb(RULE))
                    .child(btn(cx, "前の競合", |s, _, cx| {
                        s.move_conflict(false, false, cx)
                    }))
                    .child(btn(cx, "次の競合", |s, _, cx| {
                        s.move_conflict(true, false, cx)
                    }))
                    .child(toggle(cx, "折り返し", controls.wrap, |s, _, _| {
                        s.work.conflict_controls.wrap = !s.work.conflict_controls.wrap
                    }))
                    .child(btn(cx, "A−", |s, _, _| {
                        s.work.conflict_controls.zoom = (s.work.conflict_controls.zoom - 1.).max(9.)
                    }))
                    .child(btn(cx, "A+", |s, _, _| {
                        s.work.conflict_controls.zoom =
                            (s.work.conflict_controls.zoom + 1.).min(22.)
                    }))
                    .child(btn(cx, "検索", |s, w, cx| s.open_conflict_search(w, cx))),
            )
            .when(controls.searching && !view.show_work, |e| {
                e.child(
                    band(38.)
                        .child(div().flex_1().min_w_0().child(Input::new(&controls.input)))
                        .child(btn(cx, "前", |s, _, cx| s.move_conflict(false, true, cx)))
                        .child(btn(cx, "次", |s, _, cx| s.move_conflict(true, true, cx))),
                )
            });
        let actions = row()
            .flex_wrap()
            .flex_none()
            .p(px(6.))
            .bg(rgb(BG))
            .when(view.preview().is_none() && !view.show_work, |e| {
                e.child(small().child("各区間を選ぶと、ファイル全体を確認して保存できます。"))
            })
            .when(view.preview().is_some(), |e| {
                e.child(btn(cx, "プレビューを保存", |s, _, cx| {
                    s.conflict_write(false, cx)
                }))
            })
            .when(
                view.saved || (view.show_work && !has_markers(&view.snapshot.work)),
                |e| {
                    e.child(btn(cx, "解決済みとして登録", |s, _, cx| {
                        s.conflict_write(true, cx)
                    }))
                },
            );
        if view.show_work {
            return panel
                .child(
                    col()
                        .id("conflict-work")
                        .flex_1()
                        .p(px(12.))
                        .child(pane("差分", view.diff.clone(), controls))
                        .child(pane(
                            "作業ファイル",
                            String::from_utf8_lossy(&view.snapshot.work).into_owned(),
                            controls,
                        ))
                        .overflow_y_scrollbar(),
                )
                .child(actions);
        }
        let mut content = col()
            .id("conflicts")
            .overflow_y_scroll()
            .track_scroll(&controls.scroll)
            .vertical_scrollbar(&controls.scroll)
            .flex_1()
            .p(px(12.))
            .gap(px(10.));
        let mut rail = div().relative().w(px(12.)).flex_none().h_full().bg(rgb(BG));
        let mut number = 0;
        for (i, segment) in view.segments.iter().enumerate() {
            if let Segment::Choice { ours, theirs, side } = segment {
                number += 1;
                let color = if controls.active == Some(i) {
                    BLUE
                } else if side.is_some() {
                    0x16805a
                } else {
                    0xd9771a
                };
                rail = rail.child(
                    div()
                        .id(("conflict-marker", i))
                        .absolute()
                        .left_0()
                        .right_0()
                        .h(px(7.))
                        .top(relative(i as f32 / view.segments.len() as f32))
                        .bg(rgb(color))
                        .cursor_pointer()
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let controls = &mut s.work.conflict_controls;
                            controls.active = Some(i);
                            controls.scroll.scroll_to_item(i);
                            cx.notify();
                        })),
                );
                let mut choices = row()
                    .flex_wrap()
                    .child(bold().child(format!("競合 {number}")));
                for (label, choice) in [
                    ("現在側", Side::Ours),
                    ("相手側", Side::Theirs),
                    ("両方", Side::Both),
                ] {
                    let chosen = side.is_some_and(|s| s == choice);
                    choices = choices.child(toggle(cx, label, chosen, move |s, _, _| {
                        if let Some(view) = &mut s.work.conflict
                            && let Some(Segment::Choice { side, .. }) = view.segments.get_mut(i)
                        {
                            *side = Some(choice);
                            view.saved = false;
                        }
                    }));
                }
                let sides = row().items_start().gap(px(10.));
                let sides = if view.sync {
                    sides
                        .child(pane("現在側", ours.clone(), controls))
                        .child(pane("相手側", theirs.clone(), controls))
                } else {
                    sides
                        .child(
                            col()
                                .id("ours")
                                .flex_1()
                                .max_h(px(180.))
                                .child(pane("現在側", ours.clone(), controls))
                                .overflow_y_scrollbar(),
                        )
                        .child(
                            col()
                                .id("theirs")
                                .flex_1()
                                .max_h(px(180.))
                                .child(pane("相手側", theirs.clone(), controls))
                                .overflow_y_scrollbar(),
                        )
                };
                content = content.child(
                    col()
                        .id(("conflict-section", i))
                        .border_l_2()
                        .border_color(rgb(color))
                        .pl(px(8.))
                        .py(px(5.))
                        .bg(rgb(if side.is_some() { 0xf0faf5 } else { 0xfff8ed }))
                        .gap(px(6.))
                        .when(controls.active == Some(i), |e| e.bg(rgb(SEL)))
                        .child(choices)
                        .child(sides)
                        .when_some(segment.text(), |e, text| {
                            e.child(pane("採用結果", text, controls))
                        }),
                );
            } else if let Segment::Context(text) = segment {
                content = content.child(
                    col()
                        .when(controls.active == Some(i), |e| e.bg(rgb(SEL)))
                        .child(pane("共通・自動マージ", text.clone(), controls)),
                );
            }
        }
        panel
            .child(
                row()
                    .items_stretch()
                    .gap_0()
                    .flex_1()
                    .min_h_0()
                    .child(content.when_some(view.preview(), |e, preview| {
                        e.child(pane("ファイル全体のプレビュー", preview, controls))
                    }))
                    .child(rail),
            )
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::{ConflictView, Segment, Side, fs, git, whole_file_args};

    #[test]
    fn saves_mixed_choices_and_stages_only_after_resolve() {
        mixed_conflict(false);
    }

    #[test]
    fn keeps_worktree_crlf_when_conflict_blobs_are_lf() {
        mixed_conflict(true);
    }

    fn mixed_conflict(crlf: bool) {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for args in [
            &["init", "-qb", "main"][..],
            &["config", "user.name", "Weft"],
            &["config", "user.email", "weft@example.test"],
            &[
                "config",
                "core.autocrlf",
                if crlf { "true" } else { "false" },
            ],
        ] {
            git(dir, args).unwrap();
        }
        let middle = (0..15)
            .map(|i| format!("context {i}\n"))
            .collect::<String>();
        let path = "競合.txt";
        let target = dir.join(path);
        let create = |left: &str, right: &str| format!("{left}\n{middle}{right}\n");
        let commit = |label: &str| {
            git(dir, &["add", "--", path]).unwrap();
            git(dir, &["commit", "-qm", label]).unwrap();
        };
        fs::write(&target, create("base left", "base right")).unwrap();
        commit("base");
        git(dir, &["switch", "-c", "other"]).unwrap();
        fs::write(&target, create("other left", "other right")).unwrap();
        commit("other");
        git(dir, &["switch", "main"]).unwrap();
        fs::write(&target, create("main left", "main right")).unwrap();
        commit("main");
        assert!(git(dir, &["merge", "other"]).is_err());

        if crlf {
            let marked = fs::read_to_string(&target).unwrap().replace("\r\n", "\n");
            fs::write(&target, marked.replace('\n', "\r\n")).unwrap();
        }
        let main_work = if crlf {
            create("main left", "main right").replace('\n', "\r\n")
        } else {
            create("main left", "main right")
        };
        let original = fs::read(&target).unwrap();
        git(dir, &whole_file_args(false, path)).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), main_work);
        assert!(!git(dir, &["ls-files", "-u"]).unwrap().is_empty());
        fs::write(&target, original).unwrap();
        let mut view = ConflictView::load(dir.to_owned(), path.into()).unwrap();
        assert!(view.save().is_err());
        let mut choices = [Side::Ours, Side::Theirs].into_iter();
        let mut count = 0;
        for segment in &mut view.segments {
            if let Segment::Choice { side, .. } = segment {
                *side = choices.next();
                count += 1;
            }
        }
        assert_eq!(count, 2);
        let initial = fs::read(&target).unwrap();
        fs::write(&target, "external edit\n").unwrap();
        assert!(view.save().is_err());
        fs::write(&target, initial).unwrap();

        view.save().unwrap();
        let expected = create("main left", "other right");
        let work = if crlf {
            expected.replace('\n', "\r\n")
        } else {
            expected.clone()
        };
        assert_eq!(fs::read_to_string(&target).unwrap(), work);
        assert!(!git(dir, &["ls-files", "-u"]).unwrap().is_empty());
        fs::write(&target, "different edit\n").unwrap();
        assert!(view.resolve().is_err());
        fs::write(&target, &work).unwrap();
        view.resolve().unwrap();
        assert!(git(dir, &["ls-files", "-u"]).unwrap().is_empty());
        assert_eq!(git(dir, &["show", &format!(":{path}")]).unwrap(), expected);
    }
}
