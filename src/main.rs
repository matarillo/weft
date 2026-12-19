#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(test)]
use core::prelude::v1::test;
mod amend;
mod batch;
mod changes;
mod conflict;
mod diff;
mod diff_ui;
mod discard;
mod layout;
mod navigation;
mod partial;
mod rebase;
mod rebase_ui;
mod reset;
mod reset_ui;
mod stash;
mod sync;
use changes::Changes;
use diff_ui::Viewer;
use layout::Layout;
use navigation::Navigation;
mod git;
mod graph;
mod icons;
mod ui;
use git::{File, Options, Repo, git};
use gpui::{prelude::*, *};
use gpui_component::{
    Root, Theme, ThemeMode,
    input::{InputEvent, InputState, TextareaState},
};
use std::path::PathBuf;

type Cx<'a> = Context<'a, Weft>;
#[derive(Clone)]
struct Dialog {
    title: String,
    args: Vec<String>,
    note: String,
    push_url: Option<String>,
}
type LocalTask = Box<dyn FnOnce(&std::path::Path) -> git::Result<String> + Send>;
struct Weft {
    layout: Layout,
    nav: Navigation,
    viewer: Viewer,
    work: Changes,
    pull_mode: usize,
    autostash: bool,
    focus: FocusHandle,
    anchor: Option<layout::Anchor>,
    loaded_file: Option<(PathBuf, String, String, bool)>,
    external_change: bool,
    repo: Repo,
    opt: Options,
    rows: Vec<graph::Row>,
    selected: usize,
    changes: bool,
    files: Vec<File>,
    file: usize,
    lines: Vec<diff::Line>,
    patch_width: f32,
    draft: String,
    ignore: bool,
    split: bool,
    fade: bool,
    history_scroll: UniformListScrollHandle,
    diff_scroll: UniformListScrollHandle,
    search: Entity<InputState>,
    message: Entity<TextareaState>,
    field: Entity<InputState>,
    dialog: Option<Dialog>,
    busy: bool,
    status: String,
    epoch: u64,
    error: bool,
    reset_message: bool,
    amend: Option<amend::Mode>,
    pending_message: Option<String>,
    preview: Option<amend::Preview>,
    menu: Option<Point<Pixels>>,
    rebase_form: Option<rebase_ui::Form>,
    batch: Option<batch::Panel>,
    overlay: Option<reset_ui::Overlay>,
    backup: Option<reset::Backup>,
    sign: bool,
}
impl Weft {
    fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let search =
            cx.new(|cx| InputState::new(w, cx).placeholder("メッセージ・作成者・ハッシュで検索"));
        let dir = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let mut this = Self {
            layout: Layout::load(),
            nav: Navigation::new(w, cx),
            viewer: Viewer::new(w, cx),
            work: Changes::new(w, cx),
            pull_mode: 0,
            autostash: false,
            focus: cx.focus_handle(),
            anchor: None,
            loaded_file: None,
            external_change: false,
            repo: Repo {
                dir,
                ..Default::default()
            },
            opt: Options {
                limit: 1000,
                ..Default::default()
            },
            rows: vec![],
            selected: 0,
            changes: false,
            files: vec![],
            file: 0,
            lines: vec![],
            patch_width: 0.,
            draft: String::new(),
            ignore: false,
            split: false,
            fade: true,
            history_scroll: UniformListScrollHandle::new(),
            diff_scroll: UniformListScrollHandle::new(),
            search,
            message: cx.new(|cx| {
                TextareaState::new(w, cx)
                    .rows(5)
                    .placeholder("件名\n\n本文（任意）")
            }),
            field: cx.new(|cx| InputState::new(w, cx).placeholder("ブランチ名")),
            busy: false,
            status: String::new(),
            dialog: None,
            epoch: 0,
            error: false,
            reset_message: false,
            amend: None,
            pending_message: None,
            preview: None,
            menu: None,
            rebase_form: None,
            batch: None,
            overlay: None,
            backup: None,
            sign: false,
        };
        this.init_navigation(cx);
        this.focus.focus(w, cx);
        this.start_watch(cx);
        #[cfg(feature = "preview")]
        if std::env::var_os("WEFT_PREVIEW_CHANGES").is_some() {
            this.changes = true;
        }
        this.refresh(cx);
        this
    }
    fn commit(&mut self, cx: &mut Cx) {
        if self.repo.op == "rebase" {
            self.status = "解決済みの変更は「続行」で確定してください。".into();
            return;
        }
        let msg = self.message.read(cx).value();
        if msg.trim().is_empty() {
            self.error = true;
            self.status = "コミットメッセージを入力してください".into();
            return;
        }
        if self.amend.is_none() && !self.files.iter().any(|f| f.staged) && self.repo.op.is_empty() {
            self.error = true;
            self.status = "コミットするファイルをステージしてください。".into();
            return;
        }
        if self.repo.files.iter().any(|file| file.kind == 'U') {
            self.error = true;
            self.status = "すべての競合を解決してからコミットしてください。".into();
            return;
        }
        let mut args = vec!["commit"];
        if self.sign {
            args.push("--signoff")
        }
        if let Some(mode) = &self.amend {
            if !self.can_edit() || mode.target != self.repo.head {
                self.error = true;
                self.status = "修正対象が変わりました。HEAD を確認してください。".into();
                return;
            }
            args.push("--amend");
            if !mode.include || !self.repo.files.iter().any(|f| f.staged) {
                args.push("--only");
            }
        }
        args.extend(["-m", msg.trim()]);
        if let Some(mode) = &self.amend {
            if self.external_change || !self.repo.publication.is_empty() {
                self.ask(
                    "直前のコミットを更新",
                    &args,
                    &format!(
                        "{} の ID が変わります。{}\n{}{}",
                        &mode.target[..7],
                        if mode.include && self.repo.files.iter().any(|f| f.staged) {
                            "ステージ済みの変更を含めます。"
                        } else {
                            "メッセージのみ更新します。"
                        },
                        self.repo.publication,
                        if self.external_change {
                            "\n外部で変更がありました。対象を再確認してください。"
                        } else {
                            ""
                        }
                    ),
                );
            } else {
                self.run(args.into_iter().map(String::from).collect(), cx)
            }
        } else if self.external_change {
            self.ask("外部変更を確認",&args,"外部でブランチ、HEAD またはステージ内容が変わりました。現在のコミット予定を確認しましたか？");
        } else {
            self.run(args.into_iter().map(String::from).collect(), cx)
        }
    }
    fn refresh(&mut self, cx: &mut Cx) {
        self.run(vec![], cx)
    }
    fn run(&mut self, args: Vec<String>, cx: &mut Cx) {
        let detect_external = args.is_empty();
        self.execute(args, detect_external, None, cx);
    }
    fn reload_after_edit(&mut self, cx: &mut Cx) {
        self.execute(Vec::new(), false, None, cx);
    }
    fn execute(
        &mut self,
        args: Vec<String>,
        refresh_only: bool,
        push_url: Option<String>,
        cx: &mut Cx,
    ) {
        self.execute_task(args, refresh_only, push_url, None, cx);
    }
    fn execute_task(
        &mut self,
        args: Vec<String>,
        refresh_only: bool,
        push_url: Option<String>,
        task: Option<LocalTask>,
        cx: &mut Cx,
    ) {
        if self.busy {
            return;
        }
        let dir = self.repo.dir.clone();
        let opt = self.opt.clone();
        let head = self.repo.head.clone();
        let branch = self.repo.branch.clone();
        let index = self.repo.index.clone();
        let publication = self.repo.publication.clone();
        let commit = args.first().is_some_and(|s| s == "commit");
        self.busy = true;
        self.error = false;
        self.epoch += 1;
        self.status = "読み込み中…".into();
        cx.notify();
        let job = cx.background_spawn(async move {
            let cmd: Vec<_> = args.iter().map(String::as_str).collect();
            let result = if let Some(run) = task {
                run(&dir)
            } else if cmd.is_empty() {
                Ok(String::new())
            } else if matches!(cmd[0], "commit" | "push" | "pull") {
                sync::verify(&dir, &branch, &head, &index).and_then(|_| {
                    if cmd[0] == "commit" && cmd.contains(&"--amend") {
                        amend::verify(&dir, &head, &publication)?;
                    }
                    if cmd[0] == "push" {
                        sync::verify_push_target(&dir, &cmd, push_url.as_deref())?;
                    }
                    git(&dir, &cmd)
                })
            } else {
                changes::validate_file_batch(&dir, &cmd).and_then(|_| git(&dir, &cmd))
            };
            let repo = Repo::load(&dir, &opt).map(|repo| {
                let rows = graph::layout(&repo, opt.first, opt.local);
                (repo, rows)
            });
            (result, repo)
        });
        cx.spawn(async move |weak, cx| {
            let (result, repo) = job.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                if commit && result.is_ok() {
                    s.work.after_commit();
                    s.external_change = false;
                    if s.amend.take().is_some() {
                        s.pending_message = Some(std::mem::take(&mut s.draft));
                    }
                    s.changes = repo.as_ref().is_ok_and(|(repo, _)| !repo.files.is_empty());
                    s.draft.clear();
                    s.reset_message = true;
                }
                s.error = result.is_err();
                s.status = match result {
                    Ok(t) => t.trim().to_string(),
                    Err(e) => e,
                };
                match repo {
                    Err(e) => {
                        s.status = e;
                        s.error = true;
                        s.navigation_failed();
                        s.opt.filter.clear();
                    }
                    Ok((repo, rows)) => {
                        let old = s
                            .repo
                            .log
                            .get(s.selected)
                            .filter(|_| s.repo.head == repo.head)
                            .map(|c| c.id.clone());
                        if s.backup
                            .as_ref()
                            .is_some_and(|b| b.after != repo.head || b.branch != repo.branch)
                        {
                            s.backup = None
                        }
                        if (s.repo.branch != repo.branch
                            || s.repo.head != repo.head
                            || repo.files.iter().any(|f| f.kind == 'U')
                            || !repo.op.is_empty()
                            || !repo.log.iter().any(|c| c.id == repo.head))
                            && s.amend.take().is_some()
                        {
                            s.pending_message = Some(std::mem::take(&mut s.draft));
                        }
                        if (commit && s.error)
                            || (refresh_only
                                && !s.repo.branch.is_empty()
                                && (s.repo.head != repo.head
                                    || s.repo.branch != repo.branch
                                    || s.repo.index != repo.index))
                        {
                            s.external_change = true;
                        }
                        s.repo = repo;
                        s.rows = rows;
                        if s.repo.op == "rebase" || s.repo.files.iter().any(|f| f.kind == 'U') {
                            s.changes = true
                        }
                        s.selected = s
                            .repo
                            .log
                            .iter()
                            .position(|c| !commit && Some(&c.id) == old.as_ref())
                            .or_else(|| s.repo.log.iter().position(|c| c.id == s.repo.head))
                            .unwrap_or(0);
                        if commit || old.is_none() {
                            let row = s
                                .rows
                                .iter()
                                .enumerate()
                                .filter(|(_, row)| !row.pending)
                                .nth(s.selected)
                                .map_or(0, |(i, _)| i);
                            s.history_scroll.scroll_to_item(row, ScrollStrategy::Center)
                        }
                        s.restore_navigation(cx);
                        s.review_files(cx);
                        s.detail(cx);
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn jump(&mut self, i: usize, cx: &mut Cx) {
        self.selected = i;
        self.changes = false;
        let pos = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.pending)
            .nth(i)
            .map_or(0, |(p, _)| p);
        self.history_scroll
            .scroll_to_item(pos, ScrollStrategy::Center);
        self.detail(cx)
    }
    fn detail(&mut self, cx: &mut Cx) {
        self.epoch += 1;
        self.remember_position();
        self.files.clear();
        self.file = 0;
        self.lines.clear();
        self.viewer.begin_file();
        cx.notify();
        if self.changes {
            self.files = self.repo.files.clone();
            self.show_file(self.restored_file(), cx);
        } else if let Some(c) = self.repo.log.get(self.selected) {
            let id = c.id.clone();
            let dir = self.repo.dir.clone();
            let epoch = self.epoch;
            let task = cx.background_spawn(async move { git::changed(&dir, &id) });
            cx.spawn(async move |weak, cx| {
                let result = task.await;
                let _ = weak.update(cx, |s, cx| {
                    if s.epoch != epoch {
                        return;
                    }
                    match result {
                        Ok(files) => {
                            s.files = files;
                            s.show_file(s.restored_file(), cx)
                        }
                        Err(e) => {
                            s.status = e;
                            s.error = true
                        }
                    }
                    cx.notify()
                });
            })
            .detach();
        }
    }
    fn show_file(&mut self, i: usize, cx: &mut Cx) {
        self.epoch += 1;
        self.remember_position();
        self.viewer.begin_file();
        self.lines.clear();
        self.file = i;
        if self.changes {
            self.reveal_change_file(i);
        }
        if self.load_conflict(cx) {
            self.loaded_file = self
                .files
                .get(i)
                .map(|f| (self.repo.dir.clone(), String::new(), f.path.clone(), false));
            cx.notify();
            return;
        }
        cx.notify();
        let Some(f) = self.files.get(i).cloned() else {
            self.viewer.maximized = false;
            return;
        };
        let id = if self.changes {
            String::new()
        } else {
            self.repo.log[self.selected].id.clone()
        };
        let dir = self.repo.dir.clone();
        let epoch = self.epoch;
        self.loaded_file = Some((dir.clone(), id.clone(), f.path.clone(), f.staged));
        let ignore = self.ignore;
        let split = self.split;
        let task = cx.background_spawn(async move {
            let partial = if id.is_empty() && !ignore {
                partial::Snapshot::load(&dir, &f)
            } else {
                Err("履歴・空白無視では部分操作を利用できません".into())
            };
            let result = match &partial {
                Ok(snapshot) => Ok(diff::parse(snapshot.display(), split)),
                Err(_) => git::patch(&dir, &id, &f, ignore).map(|data| diff::parse(&data, split)),
            };
            (result, partial)
        });
        cx.spawn(async move |weak, cx| {
            let (result, partial) = task.await;
            let _ = weak.update(cx, |s, cx| {
                if s.epoch != epoch {
                    return;
                }
                match result {
                    Ok(lines) => {
                        let width = lines
                            .iter()
                            .map(|l| l.text.len().max(l.right.as_ref().map_or(0, String::len)))
                            .max()
                            .unwrap_or(0);
                        s.patch_width = (width as f32 * 7. + 92.) * if split { 2. } else { 1. };
                        s.lines = lines
                    }
                    Err(e) => {
                        s.status = e;
                        s.error = true
                    }
                }
                s.diff_scroll = UniformListScrollHandle::new();
                s.viewer.partial = partial;
                if !s.viewer.after_load(&s.lines, &s.diff_scroll) {
                    s.restore_position();
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn ask(&mut self, title: &str, args: &[&str], note: &str) {
        self.dialog = Some(Dialog {
            title: title.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            note: note.into(),
            push_url: None,
        });
    }
}
fn main() {
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(|cx| {
            gpui_component::init(cx);
            Theme::change(ThemeMode::Light, None, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(1040.), px(620.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Weft".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |w, cx| {
                    let view = cx.new(|cx| Weft::new(w, cx));
                    #[cfg(feature = "preview")]
                    if let Some(path) = std::env::var_os("WEFT_PREVIEW_PNG") {
                        let state = view.clone();
                        w.spawn(cx, async move |cx| {
                            let mut screen = std::env::var("WEFT_PREVIEW_SCREEN").ok();
                            for attempt in 0..80 {
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(100))
                                    .await;
                                if cx
                                    .update(|w, cx| {
                                        let s = state.read(cx);
                                        if attempt < 79
                                            && (s.busy
                                                || (s.lines.is_empty()
                                                    && s.work.conflict.is_none()))
                                        {
                                            return false;
                                        }
                                        if let Some(kind) = screen.take() {
                                            state.update(cx, |s, cx| match kind.as_str() {
                                                "rebase" => {
                                                    s.plan_rebase("refs/heads/main".into(), cx)
                                                }
                                                "batch" => s.open_batch(w, cx),
                                                "stash" if !s.repo.stashes.is_empty() => {
                                                    s.inspect_stash(0, cx)
                                                }
                                                "amend" => s.edit(true, w, cx),
                                                "reset" if s.repo.log.len() > 1 => {
                                                    s.jump(1, cx);
                                                    s.plan_reset(false, cx)
                                                }
                                                _ => (),
                                            });
                                            return false;
                                        }
                                        w.draw(cx).clear(cx);
                                        w.draw(cx).clear(cx);
                                        w.render_to_image().unwrap().save(&path).unwrap();
                                        cx.quit();
                                        true
                                    })
                                    .unwrap_or(true)
                                {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    cx.new(|cx| Root::new(view, w, cx))
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        })
}
#[cfg(test)]
mod tests;
