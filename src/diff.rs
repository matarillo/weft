#[derive(Default, Clone)]
pub struct Line {
    pub old: usize,
    pub new: usize,
    pub text: String,
    pub right: Option<String>,
    pub id: usize,
    pub right_id: Option<usize>,
    pub hunk: usize,
}
pub fn parse(data: &str, split: bool) -> Vec<Line> {
    let mut out = vec![];
    let (mut a, mut b) = (0, 0);
    let mut pending = std::collections::VecDeque::<usize>::new();
    let mut hunk = false;
    let mut hunk_id = 0;
    for (id, text) in data.split_terminator('\n').take(50000).enumerate() {
        let mut line = Line {
            text: text.trim_end_matches('\r').to_owned(),
            id,
            hunk: hunk_id,
            ..Default::default()
        };
        if !text.starts_with(['+', '-']) {
            pending.clear()
        }
        if text.starts_with("@@ ") {
            let mut nums = text.split_whitespace().skip(1).map(|s| {
                s.trim_start_matches(['+', '-'])
                    .split(',')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap_or(0)
            });
            a = nums.next().unwrap_or(0);
            b = nums.next().unwrap_or(0);
            hunk = true;
            hunk_id = id;
            line.hunk = id;
        } else if !hunk {
            if ["diff ", "index ", "--- ", "+++ "]
                .iter()
                .any(|p| text.starts_with(*p))
            {
                continue;
            }
        } else if text.starts_with('-') {
            line.old = a;
            a += 1;
            if split {
                pending.push_back(out.len())
            }
        } else if text.starts_with('+') {
            line.new = b;
            b += 1;
            if split {
                if let Some(i) = pending.pop_front() {
                    let left: &mut Line = &mut out[i];
                    left.new = line.new;
                    left.right = Some(line.text);
                    left.right_id = Some(id);
                    continue;
                }
                line.right = Some(std::mem::take(&mut line.text));
                line.right_id = Some(id);
            }
        } else if text.starts_with(' ') {
            line.old = a;
            line.new = b;
            a += 1;
            b += 1;
            if split {
                line.right = Some(line.text.clone())
            }
        }
        out.push(line);
    }
    out
}
