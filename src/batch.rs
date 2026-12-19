use super::*;
use crate::ui::*;
use discard::fingerprint;
use gpui_component::{input::Input, scroll::ScrollableElement};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
struct Snapshot {
    stamp: String,
    index: String,
    branch: String,
    head: String,
    contents: Vec<(String, Option<u64>)>,
}
impl Snapshot {
    fn check(&self, dir: &Path) -> git::Result<()> {
        sync::verify(dir, &self.branch, &self.head, &self.index)?;
        if !git::operation(dir)?.is_empty() || sync::stamp(dir)? != self.stamp {
            return Err(
                "作業状態が変わったか、別の操作が進行中です。更新して再確認してください。".into(),
            );
        }
        Ok(())
    }
    fn capture(&mut self, dir: &Path, files: &[File]) -> git::Result<()> {
        self.check(dir)?;
        for f in files.iter().filter(|f| !f.staged && f.kind != 'D') {
            self.contents
                .push((f.path.clone(), fingerprint(dir, &f.path)?));
        }
        Ok(())
    }
    fn verify(&self, dir: &Path) -> git::Result<()> {
        self.check(dir)?;
        for (p, hash) in &self.contents {
            if fingerprint(dir, p)? != *hash {
                return Err(format!("{p} が変わりました。再確認してください。"));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Action {
    Save,
    Work,
    Clean,
    Head,
}
struct Form {
    action: Action,
    include: bool,
    selected: Option<BTreeSet<String>>,
}
struct Targets {
    tracked: Vec<String>,
    untracked: Vec<String>,
    remaining: usize,
}
impl Form {
    fn new(action: Action, selected: Option<BTreeSet<String>>) -> Self {
        Self {
            action,
            include: matches!(action, Action::Save | Action::Head | Action::Clean),
            selected,
        }
    }
    fn contains(&self, path: &str) -> bool {
        self.selected.as_ref().is_none_or(|s| s.contains(path))
    }
    fn targets(&self, files: &[File]) -> Targets {
        let mut t = Targets {
            tracked: vec![],
            untracked: vec![],
            remaining: 0,
        };
        for (path, fs) in grouped(files) {
            let mut tracked = false;
            let mut remaining = false;
            for f in fs {
                if !self.contains(path) {
                    remaining = true;
                } else if f.kind == '?' {
                    if self.include {
                        t.untracked.push(path.to_owned())
                    } else {
                        remaining = true;
                    }
                } else if self.action == Action::Clean || (self.action == Action::Work && f.staged)
                {
                    remaining = true;
                } else {
                    tracked = true;
                }
            }
            if tracked {
                t.tracked.push(path.to_owned());
            }
            t.remaining += usize::from(remaining);
        }
        t
    }
}
pub struct Panel {
    snapshot: Snapshot,
    kind: Kind,
}
enum Kind {
    Edit(Form),
    Inspect {
        number: usize,
        entry: stash::Entry,
        preview: stash::Preview,
        index: bool,
        delete: bool,
    },
}
fn grouped(files: &[File]) -> BTreeMap<&str, Vec<&File>> {
    let mut map = BTreeMap::new();
    for f in files {
        map.entry(f.path.as_str()).or_insert_with(Vec::new).push(f);
    }
    map
}
fn description(files: &[&File]) -> String {
    files
        .iter()
        .map(|f| match (f.staged, f.kind) {
            (_, '?') => "未追跡",
            (true, 'A') => "ステージ済み（新規）",
            (true, 'D') => "ステージ済み（削除）",
            (true, _) => "ステージ済み",
            (_, 'D') => "未ステージ（削除）",
            _ => "未ステージ",
        })
        .collect::<Vec<_>>()
        .join("・")
}
impl Weft {
    pub fn open_batch(&mut self, w: &mut Window, cx: &mut Cx) {
        self.field = cx.new(|cx| InputState::new(w, cx).placeholder("退避名（任意）"));
        self.load_batch(None, Form::new(Action::Save, None), cx)
    }
    pub fn open_paths(&mut self, indices: &[usize], w: &mut Window, cx: &mut Cx) {
        self.field = cx.new(|cx| InputState::new(w, cx).placeholder("退避名（任意）"));
        let selected = indices
            .iter()
            .map(|i| self.files[*i].path.clone())
            .collect();
        let action = if indices.iter().all(|i| self.files[*i].kind == '?') {
            Action::Clean
        } else if indices.iter().any(|i| self.files[*i].staged) {
            Action::Save
        } else {
            Action::Work
        };
        self.load_batch(None, Form::new(action, Some(selected)), cx)
    }
    fn batch_form(&mut self) -> &mut Form {
        let Kind::Edit(form) = self.batch_kind() else {
            unreachable!()
        };
        form
    }
    pub fn inspect_stash(&mut self, number: usize, cx: &mut Cx) {
        self.load_batch(
            Some((number, self.repo.stashes[number].clone())),
            Form::new(Action::Save, None),
            cx,
        )
    }
    fn load_batch(&mut self, entry: Option<(usize, stash::Entry)>, form: Form, cx: &mut Cx) {
        let dir = self.repo.dir.clone();
        let mut snapshot = Snapshot {
            stamp: self.repo.stamp.clone(),
            index: self.repo.index.clone(),
            head: self.repo.head.clone(),
            branch: self.repo.branch.clone(),
            contents: vec![],
        };
        let files = self.repo.files.clone();
        self.busy = true;
        self.status = "対象を確認中…".into();
        let job = cx.background_spawn(async move {
            snapshot.capture(&dir, &files)?;
            let kind = if let Some((number, entry)) = entry {
                let preview = stash::inspect(&dir, &entry.id)?;
                Kind::Inspect {
                    number,
                    entry,
                    preview,
                    index: false,
                    delete: false,
                }
            } else {
                Kind::Edit(form)
            };
            Ok::<_, String>(Panel { snapshot, kind })
        });
        cx.spawn(async move |weak, cx| {
            let res = job.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                s.error = res.is_err();
                match res {
                    Ok(panel) => {
                        s.batch = Some(panel);
                        s.status.clear()
                    }
                    Err(e) => s.status = e,
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn batch_kind(&mut self) -> &mut Kind {
        &mut self.batch.as_mut().unwrap().kind
    }
    fn run_batch(&mut self, cx: &mut Cx) {
        let Some(Panel { snapshot, kind }) = self.batch.take() else {
            return;
        };
        let files = self.repo.files.clone();
        let name = self.field.read(cx).value().trim().to_owned();
        self.execute_task(
            vec![],
            false,
            None,
            Some(Box::new(move |dir| {
                snapshot.verify(dir)?;
                match kind {
                    Kind::Edit(form) => {
                        let t = form.targets(&files);
                        if form.action != Action::Save {
                            return discard::run(
                                dir,
                                &t.tracked,
                                &t.untracked,
                                form.action == Action::Head,
                            );
                        }
                        let id = if form.selected.is_some() {
                            let mut paths = t.tracked;
                            paths.extend(t.untracked);
                            stash::push_selected(dir, &name, &paths)?
                        } else {
                            stash::push(dir, &name, form.include)?
                        };
                        Ok(format!(
                            "退避しました（{}）。サイドバーの「退避した変更」で確認できます。",
                            &id[..7]
                        ))
                    }
                    Kind::Inspect {
                        number,
                        entry,
                        index,
                        delete,
                        ..
                    } => {
                        if delete {
                            stash::drop_entry(dir, number, &entry.id)?;
                            Ok("退避を削除しました。".into())
                        } else {
                            stash::apply(dir, &entry.id, index)?;
                            Ok("作業に適用しました。退避は残っています。".into())
                        }
                    }
                }
            })),
            cx,
        )
    }
    fn batch_diff(&mut self, path: String, cx: &mut Cx) {
        let dir = self.repo.dir.clone();
        let files = self
            .repo
            .files
            .iter()
            .filter(|f| f.path == path)
            .cloned()
            .collect::<Vec<_>>();
        self.busy = true;
        let job = cx.background_spawn(async move {
            let mut text = format!("{path}\n");
            for f in files {
                text.push_str(&format!("\n【{}】\n", description(&[&f])));
                text.push_str(&git::patch(&dir, "", &f, false)?);
            }
            Ok::<_, String>(text)
        });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                if s.batch.is_some() {
                    s.preview = Some(amend::Preview::reset(
                        "現在の変更",
                        result.unwrap_or_else(|e| e),
                    ));
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub fn batch_view(&self, p: &Panel, cx: &Cx) -> Div {
        let mut body = col().gap_2();
        let mut footer = row()
            .child(btn(cx, "キャンセル", |s, _, _| s.batch = None))
            .child(grow());
        let title = match &p.kind {
            Kind::Edit(form) => {
                let all = grouped(&self.repo.files);
                let shown = all
                    .keys()
                    .filter(|p| self.filter_path(p, cx))
                    .map(|p| p.to_string())
                    .collect::<BTreeSet<_>>();
                let t = form.targets(&self.repo.files);
                let tracked = t.tracked.len();
                let deleted = t.untracked.len();
                let collision = all.iter().any(|(p, fs)| {
                    form.contains(p)
                        && fs.iter().any(|f| f.staged)
                        && fs.iter().any(|f| f.kind == '?')
                });
                let count = tracked + deleted;
                let action = form.action;
                let selected_additions = all
                    .iter()
                    .filter(|(path, fs)| {
                        form.contains(path)
                            && action == Action::Head
                            && fs.iter().any(|f| f.staged && f.kind == 'A')
                    })
                    .count();
                let subset = form.selected.is_some();
                let outside = self
                    .repo
                    .files
                    .iter()
                    .filter(|f| f.staged && !form.contains(&f.path))
                    .map(|f| f.path.clone())
                    .collect::<Vec<_>>();
                let hidden = all
                    .keys()
                    .filter(|p| form.contains(p) && !shown.contains(**p))
                    .count();
                body = body
                    .child(
                        row()
                            .child(bold().child("範囲"))
                            .child(
                                btn(cx, format!("全体 {}", all.len()), |s, _, _| {
                                    s.batch_form().selected = None
                                })
                                .when(!subset, primary),
                            )
                            .child(btn(
                                cx,
                                format!("表示中 {}", shown.len()),
                                move |s, _, _| s.batch_form().selected = Some(shown.clone()),
                            ))
                            .child(btn(cx, "選択を解除", |s, _, _| {
                                s.batch_form().selected = Some(BTreeSet::new())
                            }))
                            .when_some(form.selected.as_ref(), |e, sel| {
                                e.child(format!("選択 {} 件", sel.len()))
                            })
                            .when(hidden > 0, |e| {
                                e.child(small().child(format!("検索外 {hidden} 件を含む")))
                            }),
                    )
                    .child(
                        row().children(
                            [
                                (Action::Save, "退避する"),
                                (Action::Work, "未ステージを破棄"),
                                (Action::Clean, "未追跡を削除"),
                                (Action::Head, "全変更を破棄"),
                            ]
                            .into_iter()
                            .map(|(a, label)| {
                                btn(cx, label, move |s, _, _| {
                                    let form = s.batch_form();
                                    *form = Form::new(a, form.selected.take());
                                })
                                .when(a == action, primary)
                            }),
                        ),
                    );
                if matches!(action, Action::Save | Action::Work) {
                    body = body.child(toggle(
                        cx,
                        if action == Action::Save {
                            "未追跡も退避"
                        } else {
                            "未追跡も完全に削除"
                        },
                        form.include,
                        |s, _, _| {
                            let f = s.batch_form();
                            f.include = !f.include;
                        },
                    ));
                }
                if action == Action::Save {
                    body = body.child(Input::new(&self.field));
                }
                let note = match action {
                    Action::Save => "対象のステージ済みと未ステージを一緒に退避します。",
                    Action::Work => {
                        "作業ファイルをステージの内容に戻します。ステージ済みの修正は残ります。"
                    }
                    Action::Clean => "未追跡ファイルだけを削除します。追跡ファイルは変更しません。",
                    Action::Head => {
                        "対象のステージと作業ファイルを HEAD に戻し、新規追加・未追跡ファイルを削除します。"
                    }
                };
                body = body.child(div().child(note)).child(small().child(format!(
                    "操作後も変更が残るファイル {} 件　無視対象は操作しません。",
                    t.remaining
                )));
                if selected_additions > 0 {
                    body = body.child(bold().text_color(rgb(0xba2626)).child(format!(
                        "ステージ済みの新規追加 {selected_additions} 件もディスクから削除します。"
                    )));
                }
                if action != Action::Save && deleted > 0 {
                    body = body.child(bold().text_color(rgb(0xba2626)).child(format!(
                        "未追跡 {deleted} 件はごみ箱にも復旧履歴にも残りません。"
                    )));
                }
                if action != Action::Save && tracked > 0 {
                    body = body
                        .child(small().child("追跡ファイルは変更前の内容を復旧履歴に保存します。"));
                }
                let targets = t
                    .tracked
                    .iter()
                    .chain(&t.untracked)
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>();
                for (i, (path, files)) in all.into_iter().enumerate() {
                    let on = form.contains(path);
                    let key = path.to_string();
                    let preview = key.clone();
                    let effect = if !targets.contains(path) {
                        "対象外"
                    } else if action == Action::Save {
                        "退避"
                    } else if files.iter().any(|f| {
                        f.kind == '?' || (action == Action::Head && f.staged && f.kind == 'A')
                    }) {
                        "削除"
                    } else {
                        "復元"
                    };
                    body = body.child(
                        row()
                            .child(
                                click(
                                    cx,
                                    ("batch-item", i),
                                    row()
                                        .w_full()
                                        .child(if on { "☑" } else { "☐" })
                                        .child(grow().child(path.to_owned()))
                                        .child(small().child(description(&files)))
                                        .child(
                                            small()
                                                .text_color(rgb(if effect == "削除" {
                                                    0xba2626
                                                } else {
                                                    MUT
                                                }))
                                                .child(effect),
                                        ),
                                    move |s, _, _| {
                                        if s.batch_form().selected.is_none() {
                                            let all = s
                                                .repo
                                                .files
                                                .iter()
                                                .map(|f| f.path.clone())
                                                .collect();
                                            s.batch_form().selected = Some(all);
                                        }
                                        let selected = s.batch_form().selected.as_mut().unwrap();
                                        if !selected.remove(&key) {
                                            selected.insert(key.clone());
                                        }
                                    },
                                )
                                .flex_1()
                                .min_w_0(),
                            )
                            .child(
                                click(cx, ("batch-diff", i), "差分", move |s, _, cx| {
                                    s.batch_diff(preview.clone(), cx)
                                })
                                .text_color(rgb(BLUE)),
                            ),
                    );
                }
                footer = if collision {
                    footer.child("同名の削除と未追跡があります。先にステージを解除してください。")
                } else if count == 0 {
                    footer.child("対象がありません。")
                } else if self.repo.head.is_empty() && (action == Action::Save || tracked > 0) {
                    footer.child("初回コミット後に利用できます。")
                } else if action == Action::Save && !outside.is_empty() {
                    footer
                        .child("選択外のステージ済み変更も退避に含まれます。")
                        .child(btn(
                            cx,
                            format!("{} 件を選択に追加", outside.len()),
                            move |s, _, _| {
                                if let Some(sel) = &mut s.batch_form().selected {
                                    sel.extend(outside.iter().cloned());
                                }
                            },
                        ))
                } else if action == Action::Save {
                    footer.child(primary(btn(
                        cx,
                        format!("{count} ファイルを退避"),
                        |s, _, cx| s.run_batch(cx),
                    )))
                } else {
                    let label = match (tracked, deleted) {
                        (n, 0) if selected_additions == n => format!("新規追加 {n} 件を削除"),
                        (n, m) if selected_additions > 0 => format!(
                            "{} 件を戻し {} 件を削除",
                            n - selected_additions,
                            m + selected_additions
                        ),
                        (0, n) => format!("{n} 件を完全に削除"),
                        (n, 0) => format!("{n} 件の変更を戻す"),
                        (n, m) => format!("{n} 件を戻し {m} 件を完全に削除"),
                    };
                    footer
                        .child(btn(cx, "代わりに退避…", |s, _, _| {
                            let form = s.batch_form();
                            *form = Form::new(Action::Save, form.selected.take());
                        }))
                        .child(btn(cx, label, |s, _, cx| s.run_batch(cx)).text_color(rgb(0xba2626)))
                };
                "変更をまとめて操作"
            }
            Kind::Inspect {
                entry,
                preview,
                index,
                delete,
                ..
            } => {
                let current = grouped(&self.repo.files);
                body = body.child(bold().child(entry.label.clone())).child(format!(
                    "適用先　{}　　現在の変更 {} ファイル",
                    self.repo.branch,
                    current.len()
                ));
                for (path, files) in grouped(&preview.files) {
                    body = body.child(
                        row()
                            .child(grow().child(path.to_owned()))
                            .child(small().child(description(&files)))
                            .when(current.contains_key(path), |e| {
                                e.child(bold().text_color(rgb(0xa64812)).child("作業と重複"))
                            }),
                    );
                }
                body = body.child(mono().child(preview.diff.clone()));
                footer = if *delete {
                    footer
                        .child("この退避を削除します。取り消せません。")
                        .child(btn(cx, "戻る", |s, _, _| {
                            if let Kind::Inspect { delete, .. } = s.batch_kind() {
                                *delete = false
                            }
                        }))
                        .child(
                            btn(cx, "退避を削除", |s, _, cx| s.run_batch(cx))
                                .text_color(rgb(0xba2626)),
                        )
                } else {
                    footer
                        .child(btn(cx, "退避を削除…", |s, _, _| {
                            if let Kind::Inspect { delete, .. } = s.batch_kind() {
                                *delete = true
                            }
                        }))
                        .child(toggle(
                            cx,
                            "ステージ状態も復元",
                            *index,
                            |s, _, _| {
                                if let Kind::Inspect { index, .. } = s.batch_kind() {
                                    *index = !*index
                                }
                            },
                        ))
                        .child(primary(btn(
                            cx,
                            "適用して退避を残す",
                            |s, _, cx| s.run_batch(cx),
                        )))
                };
                "退避した変更"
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
                    .w(px(710.))
                    .max_w(relative(0.94))
                    .max_h(relative(0.9))
                    .rounded_lg()
                    .shadow_lg()
                    .bg(white())
                    .gap_3()
                    .p_4()
                    .child(
                        row()
                            .child(bold().text_size(px(16.)).child(title))
                            .child(grow())
                            .child(small().child(self.repo.branch.clone())),
                    )
                    .child(
                        div()
                            .min_h_0()
                            .id("batch-body")
                            .overflow_y_scrollbar()
                            .child(body.flex_none().pr_3()),
                    )
                    .child(footer.flex_none()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Vec<File> {
        [
            ("a", true, 'M'),
            ("a", false, 'M'),
            ("b", true, 'A'),
            ("c", false, '?'),
            ("d", false, 'D'),
        ]
        .into_iter()
        .map(|(p, staged, kind)| File {
            path: p.into(),
            staged,
            kind,
            ..Default::default()
        })
        .collect()
    }
    #[test]
    fn snapshot_rejects_same_length_content_and_new_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        git(dir, &["init", "-b", "main"]).unwrap();
        let p = dir.join("a");
        std::fs::write(&p, "abc").unwrap();
        let repo = Repo::load(dir, &Options::default()).unwrap();
        let mut snapshot = Snapshot {
            branch: repo.branch,
            head: repo.head,
            index: repo.index,
            stamp: repo.stamp,
            contents: vec![],
        };
        snapshot.capture(dir, &repo.files).unwrap();
        snapshot.verify(dir).unwrap();
        let time = p.metadata().unwrap().modified().unwrap();
        std::fs::write(&p, "xyz").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(time)
            .unwrap();
        assert!(snapshot.verify(dir).is_err());
        std::fs::write(dir.join("new"), "extra").unwrap();
        assert!(snapshot.check(dir).is_err());
    }

    #[test]
    fn save_takes_both_versions_of_a_path() {
        let files = sample();
        let mut form = Form::new(Action::Save, Some(BTreeSet::from(["a".into(), "c".into()])));
        let t = form.targets(&files);
        assert_eq!(t.tracked, ["a"]);
        assert_eq!(t.untracked, ["c"]);
        assert_eq!(t.remaining, 2);
        form.include = false;
        assert_eq!(form.targets(&files).remaining, 3);
    }

    #[test]
    fn scopes_count_paths_and_keep_stage() {
        let files = sample();
        let work = Form::new(Action::Work, None).targets(&files);
        assert_eq!(work.tracked, ["a", "d"]);
        assert_eq!(work.remaining, 3);
        assert!(work.untracked.is_empty());
        let clean = Form::new(Action::Clean, None).targets(&files);
        assert_eq!(clean.untracked, ["c"]);
        assert!(clean.tracked.is_empty());
        let all = Form::new(Action::Head, None).targets(&files);
        assert_eq!(all.tracked, ["a", "b", "d"]);
        assert_eq!(all.remaining, 0);
        let selected =
            Form::new(Action::Head, Some(BTreeSet::from(["a".into(), "c".into()]))).targets(&files);
        assert_eq!(selected.tracked, ["a"]);
        assert_eq!(selected.untracked, ["c"]);
        assert_eq!(selected.remaining, 2);
    }
}
