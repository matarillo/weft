use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Layout {
    data: BTreeMap<String, String>,
    path: Option<PathBuf>,
    pub drag: Option<Drag>,
}
pub(crate) struct Drag {
    key: &'static str,
    start: Point<Pixels>,
    size: f32,
    vertical: bool,
    reverse: bool,
}
impl Layout {
    pub fn load() -> Self {
        #[cfg(feature = "preview")]
        if std::env::var_os("WEFT_PREVIEW_PNG").is_some() {
            return Self::default();
        }
        let path = std::env::var_os("LOCALAPPDATA")
            .map(|p| PathBuf::from(p).join("Weft-GPUI/layout.json"));
        Self::read(path)
    }
    fn read(path: Option<PathBuf>) -> Self {
        let data = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            data,
            path,
            drag: None,
        }
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.data.get(key).map(String::as_str)
    }
    pub fn size(&self, key: &str, default: f32) -> f32 {
        self.get(key)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.)
            .unwrap_or(default)
    }
    pub fn set(&mut self, key: &str, value: String) {
        self.data.insert(key.into(), value);
        self.save();
    }
    fn save(&self) {
        if let Some(p) = &self.path
            && let Some(parent) = p.parent()
            && std::fs::create_dir_all(parent).is_ok()
            && let Ok(bytes) = serde_json::to_vec_pretty(&self.data)
        {
            let temp = p.with_extension(format!("{}.tmp", std::process::id()));
            if std::fs::write(&temp, bytes).is_ok() {
                let _ = std::fs::rename(temp, p);
            }
        }
    }
    pub fn finish(&mut self) {
        if self.drag.take().is_some() {
            self.save();
        }
    }
    pub fn resize(&mut self, event: &MouseMoveEvent, cx: &mut Cx) {
        let Some(d) = &self.drag else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            self.finish();
            return;
        }
        let delta = if d.vertical {
            event.position.y - d.start.y
        } else {
            event.position.x - d.start.x
        };
        let next = d.size + f32::from(delta) * if d.reverse { -1. } else { 1. };
        self.data
            .insert(d.key.into(), next.clamp(36., 1200.).to_string());
        cx.notify()
    }
}

pub(crate) struct Anchor {
    source: (PathBuf, String, String, bool),
    index: usize,
    line: (usize, usize),
    top: usize,
}
impl Weft {
    pub(crate) fn divider(
        &self,
        key: &'static str,
        size: f32,
        vertical: bool,
        reverse: bool,
        cx: &Cx,
    ) -> Stateful<Div> {
        div()
            .id(key)
            .flex_none()
            .bg(rgb(ui::RULE))
            .when(vertical, |e| {
                e.h(px(5.)).w_full().cursor(CursorStyle::ResizeUpDown)
            })
            .when(!vertical, |e| {
                e.w(px(5.)).h_full().cursor(CursorStyle::ResizeLeftRight)
            })
            .hover(|e| e.bg(rgb(0x90b5ed)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if e.click_count >= 2 {
                        s.layout.drag = None;
                        s.layout.data.remove(key);
                        s.layout.save();
                    } else {
                        s.layout.drag = Some(Drag {
                            key,
                            start: e.position,
                            size,
                            vertical,
                            reverse,
                        });
                    }
                    cx.notify()
                }),
            )
    }
    pub fn remember_position(&mut self) {
        let Some(source) = self.loaded_file.take() else {
            return;
        };
        let top = self.viewer.top(&self.diff_scroll);
        let line = self
            .lines
            .get(top)
            .map(|l| (l.old, l.new))
            .unwrap_or_default();
        self.anchor = Some(Anchor {
            source,
            index: self.file,
            line,
            top,
        });
    }
    fn relevant_anchor(&self) -> Option<&Anchor> {
        let id = if self.changes {
            ""
        } else {
            self.repo.log.get(self.selected)?.id.as_str()
        };
        self.anchor
            .as_ref()
            .filter(|a| a.source.0 == self.repo.dir && a.source.1 == id)
    }
    pub fn restored_file(&self) -> usize {
        if let Some(a) = self.relevant_anchor() {
            self.files
                .iter()
                .position(|f| f.path == a.source.2 && f.staged == a.source.3)
                .or_else(|| self.files.iter().position(|f| f.path == a.source.2))
                .unwrap_or_else(|| a.index.min(self.files.len().saturating_sub(1)))
        } else {
            self.files.iter().position(|f| f.kind == 'U').unwrap_or(0)
        }
    }
    pub fn restore_position(&self) {
        if let Some(a) = self.relevant_anchor()
            && self
                .files
                .get(self.file)
                .is_some_and(|f| f.path == a.source.2)
            && !self.lines.is_empty()
        {
            let top = nearest(&self.lines, a.line, a.top);
            self.viewer
                .scroll_to(&self.diff_scroll, top, ScrollStrategy::Top);
        }
    }
}
fn nearest(lines: &[diff::Line], (old, new): (usize, usize), top: usize) -> usize {
    if (old, new) == (0, 0) {
        return top.min(lines.len().saturating_sub(1));
    }
    lines
        .iter()
        .enumerate()
        .min_by_key(|(i, l)| {
            let dist = if new > 0 && l.new > 0 {
                new.abs_diff(l.new)
            } else if old > 0 && l.old > 0 {
                old.abs_diff(l.old)
            } else {
                usize::MAX
            };
            (dist, i.abs_diff(top))
        })
        .map_or(0, |(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persists_unicode_and_recovers_invalid_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.json");
        let mut layout = Layout::read(Some(path.clone()));
        layout.set("sidebar", "242".into());
        layout.set("お気に入り", "a\nb".into());
        let loaded = Layout::read(Some(path.clone()));
        assert_eq!(loaded.get("お気に入り"), Some("a\nb"));
        assert_eq!(loaded.size("sidebar", 200.), 242.);
        std::fs::write(&path, b"broken").unwrap();
        assert_eq!(Layout::read(Some(path)).size("sidebar", 200.), 200.);
    }
    #[test]
    fn restores_line_after_hunk_disappears() {
        let lines = diff::parse("@@ -30,2 +30,2 @@\n-a\n+b\n c\n", false);
        assert_eq!(nearest(&lines, (0, 30), 400), 2);
        assert_eq!(nearest(&lines, (0, 32), 400), 3);
    }
}
