use crate::git::Repo;
use gpui::{prelude::*, *};
use std::collections::HashMap;

pub const COLORS: [u32; 6] = [0x2f6fe0, 0xd9771a, 0x1f9d5c, 0xd2457f, 0x7b5ce6, 0x1a9aa3];
#[derive(Clone, Copy, Default, Debug)]
pub struct Lane {
    pub x: usize,
    pub color: usize,
}
#[derive(Clone, Copy)]
struct Edge {
    a: usize,
    b: usize,
    color: usize,
    dashed: bool,
}
#[derive(Clone, Default)]
pub struct Row {
    pub lane: Lane,
    max_lane: usize,
    above: Vec<Edge>,
    below: Vec<Edge>,
    pub labels: Vec<String>,
    pub merge: bool,
    pub head: bool,
    pub pending: bool,
}
pub fn layout(repo: &Repo, first: bool, local: bool) -> Vec<Row> {
    let index: HashMap<_, _> = repo
        .log
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), i))
        .collect();
    let mut rows = vec![Row::default(); repo.log.len()];
    let mut tips = vec![];
    let mut main = None;
    for (name, id) in &repo.refs {
        if local && name.starts_with("refs/remotes/") {
            continue;
        }
        let Some(&i) = index.get(id.as_str()) else {
            continue;
        };
        let label = name.splitn(3, '/').nth(2).unwrap_or(name);
        rows[i].labels.push(label.into());
        if matches!(label, "main" | "master" | "origin/main" | "origin/master") {
            main = Some(main.map_or(i, |a: usize| a.min(i)));
        }
        if !name.starts_with("refs/tags/") {
            tips.push(i)
        }
    }
    tips.sort_unstable();
    let head = index.get(repo.head.as_str()).copied();
    let work_head = head.filter(|_| !repo.files.is_empty());
    let mut assigned = vec![false; rows.len()];
    let mut occupied: Vec<Vec<(usize, usize)>> = vec![];
    let mut begin: Vec<_> = (0..rows.len()).collect();
    if let Some(i) = work_head {
        // Reserve the entire path from the worktree at the top to HEAD.
        begin[i] = 0;
    }
    if !first {
        for (i, c) in repo.log.iter().enumerate() {
            for p in c.parents.iter().skip(1) {
                if let Some(&j) = index.get(p.as_str()) {
                    begin[j] = begin[j].min(i)
                }
            }
        }
    }
    // Trace first-parent chains, reserving the trunk before allocating side branches.
    let mut serial = 0;
    for start in main
        .into_iter()
        .chain(head)
        .chain(tips)
        .chain(0..rows.len())
    {
        if assigned[start] {
            continue;
        }
        let mut i = start;
        let mut chain = vec![];
        let end = loop {
            // A newer main branch may descend from HEAD. End its lane here
            // so that its commits cannot sit on the dashed worktree path.
            if assigned[i] || (Some(i) == work_head && i != start) {
                break i;
            }
            assigned[i] = true;
            chain.push(i);
            let Some(p) = repo.log[i].parents.first() else {
                break i + 1;
            };
            let Some(&j) = index.get(p.as_str()) else {
                break rows.len();
            };
            i = j;
        };
        let start = begin[start];
        let x = occupied
            .iter()
            .position(|v| v.iter().all(|&(a, b)| end < a || start >= b))
            .unwrap_or(occupied.len());
        if x == occupied.len() {
            occupied.push(vec![])
        }
        occupied[x].push((start, end));
        for i in chain {
            rows[i].lane = Lane {
                x,
                color: serial % 6,
            }
        }
        serial += 1;
    }
    for (i, c) in repo.log.iter().enumerate() {
        rows[i].merge = c.parents.len() > 1;
        rows[i].head = Some(i) == head;
        let lane = rows[i].lane;
        for (k, p) in c.parents.iter().enumerate() {
            if first && k > 0 {
                break;
            }
            let target = index.get(p.as_str()).copied().unwrap_or(rows.len());
            let dest = rows.get(target).map_or(lane, |r| r.lane);
            // A secondary parent can be part of a chain already passing a newer
            // commit. Route around that commit instead of drawing through it.
            let mut track = if k == 0 { lane.x } else { dest.x };
            if k > 0 && target > i + 1 && rows[i + 1..target].iter().any(|r| r.lane.x == track) {
                track = occupied
                    .iter()
                    .position(|v| v.iter().all(|&(a, b)| target <= a || i >= b))
                    .unwrap_or(occupied.len());
                if track == occupied.len() {
                    occupied.push(vec![])
                }
                occupied[track].push((i, target));
            }
            for y in i..target {
                let e = Edge {
                    a: if y == i { lane.x } else { track },
                    b: if y + 1 == target { dest.x } else { track },
                    color: if k == 0 { lane.color } else { dest.color },
                    dashed: false,
                };
                rows[y].below.push(e);
                if y + 1 < rows.len() {
                    rows[y + 1].above.push(e)
                }
            }
        }
    }
    if let Some(i) = work_head {
        let lane = rows[i].lane;
        let e = Edge {
            a: lane.x,
            b: lane.x,
            color: lane.color,
            dashed: true,
        };
        let work = Row {
            lane,
            pending: true,
            below: vec![e],
            ..Default::default()
        };
        for row in &mut rows[..i] {
            row.above.push(e);
            row.below.push(e);
        }
        rows[i].above.push(e);
        rows.insert(0, work);
    }
    for r in &mut rows {
        r.max_lane = occupied.len().saturating_sub(1)
    }
    rows
}
impl Row {
    pub fn draw(&self, width: f32) -> impl IntoElement + use<> {
        let r = self.clone();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let gap = 16f32.min((width - 26.) / r.max_lane.max(1) as f32);
                let pt = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
                let x = |n: usize| 14. + gap * n as f32;
                w.with_content_mask(Some(ContentMask { bounds }), |w| {
                    for (edges, y) in [(&r.above, -15.), (&r.below, 15.)] {
                        for e in edges {
                            let (a, b) = (x(e.a), x(e.b));
                            let mut path = PathBuilder::stroke(px(2.));
                            if e.dashed {
                                for j in 0..5 {
                                    let t = y + j as f32 * 6.;
                                    path.move_to(pt(a, t));
                                    path.line_to(pt(a, t + 3.));
                                }
                            } else {
                                path.move_to(pt(a, y));
                                path.cubic_bezier_to(
                                    pt(b, y + 30.),
                                    pt(a, y + 15.),
                                    pt(b, y + 15.),
                                );
                            }
                            if let Ok(p) = path.build() {
                                w.paint_path(p, rgb(COLORS[e.color]))
                            }
                        }
                    }
                    let c = COLORS[r.lane.color];
                    let mut circle =
                        |radius: f32, fill: Hsla, stroke: Hsla, border: f32, dashed: bool| {
                            w.paint_quad(quad(
                                Bounds::new(
                                    pt(x(r.lane.x) - radius, 15. - radius),
                                    size(px(radius * 2.), px(radius * 2.)),
                                ),
                                px(radius),
                                fill,
                                px(border),
                                stroke,
                                if dashed {
                                    BorderStyle::Dashed
                                } else {
                                    BorderStyle::Solid
                                },
                            ))
                        };
                    if r.head {
                        circle(
                            9.25,
                            transparent_black(),
                            rgba((c << 8) | 140).into(),
                            1.5,
                            false,
                        )
                    }
                    if r.pending || r.merge {
                        circle(
                            if r.pending { 6. } else { 5. },
                            white(),
                            rgb(c).into(),
                            2.,
                            r.pending,
                        )
                    } else {
                        circle(6., rgb(c).into(), white(), 2., false)
                    }
                });
            },
        )
        .w(px(width))
        .h(px(30.))
        .flex_none()
    }
}

#[cfg(test)]
mod tests {
    use super::layout;
    use crate::git::{Commit, File, Repo};

    #[test]
    fn worktree_connects_to_older_head_without_intercepting_child() {
        for branch in ["feat/reset-amend", "main"] {
            let mut repo = Repo {
                head: "d85e858".into(),
                refs: vec![
                    ("refs/heads/release".into(), "d85e858".into()),
                    (format!("refs/heads/{branch}"), "tip".into()),
                ],
                files: vec![File::default()],
                ..Default::default()
            };
            for (id, parent) in [
                ("tip", Some("2cebe65")),
                ("2cebe65", Some("d85e858")),
                ("d85e858", None),
            ] {
                repo.log.push(Commit {
                    id: id.into(),
                    parents: parent.into_iter().map(String::from).collect(),
                    ..Default::default()
                });
            }
            let rows = layout(&repo, false, false);
            let [work, tip, child, head] = rows.as_slice() else {
                panic!("unexpected row count")
            };
            assert!(work.pending && head.head);
            let x = head.lane.x;
            assert_eq!(work.lane.x, x);
            for row in [tip, child] {
                assert_ne!(row.lane.x, x);
            }
            for pair in rows.windows(2) {
                for edges in [&pair[0].below, &pair[1].above] {
                    assert!(edges.iter().any(|e| e.dashed && e.a == x && e.b == x));
                }
            }
            for edges in [&child.below, &head.above] {
                assert!(
                    edges
                        .iter()
                        .any(|e| !e.dashed && e.a == child.lane.x && e.b == x)
                );
            }
        }
    }
}
