use super::{InlineStyle, StyledRun};
use crate::ast::InlineNode;
use crate::model::selection::clamp_char_boundary;

pub(crate) fn inlines_to_runs(nodes: &[InlineNode]) -> Vec<StyledRun> {
    let mut out = Vec::new();
    collect_runs(nodes, InlineStyle::default(), &mut out);
    normalize_runs(out)
}

fn collect_runs(nodes: &[InlineNode], style: InlineStyle, out: &mut Vec<StyledRun>) {
    for node in nodes {
        match node {
            InlineNode::Text { text } => {
                if !text.is_empty() {
                    out.push(StyledRun {
                        text: text.clone(),
                        style,
                    });
                }
            }
            InlineNode::Code { text } => {
                if !text.is_empty() {
                    let mut next = style;
                    next.code = true;
                    out.push(StyledRun {
                        text: text.clone(),
                        style: next,
                    });
                }
            }
            InlineNode::Strong { children } => {
                let mut next = style;
                next.bold = true;
                collect_runs(children, next, out);
            }
            InlineNode::Emphasis { children } => {
                let mut next = style;
                next.italic = true;
                collect_runs(children, next, out);
            }
        }
    }
}

fn normalize_runs(runs: Vec<StyledRun>) -> Vec<StyledRun> {
    let mut out: Vec<StyledRun> = Vec::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        if let Some(last) = out.last_mut()
            && last.style == run.style
        {
            last.text.push_str(&run.text);
        } else {
            out.push(run);
        }
    }
    out
}

pub(crate) fn runs_to_inlines(runs: &[StyledRun]) -> Vec<InlineNode> {
    if runs.is_empty() {
        return vec![InlineNode::Text {
            text: String::new(),
        }];
    }
    runs.iter()
        .map(|run| {
            let mut node = if run.style.code {
                InlineNode::Code {
                    text: run.text.clone(),
                }
            } else {
                InlineNode::Text {
                    text: run.text.clone(),
                }
            };
            if run.style.italic {
                node = InlineNode::Emphasis {
                    children: vec![node],
                };
            }
            if run.style.bold {
                node = InlineNode::Strong {
                    children: vec![node],
                };
            }
            node
        })
        .collect()
}

pub(crate) fn flatten_runs(runs: &[StyledRun]) -> String {
    let mut s = String::new();
    for r in runs {
        s.push_str(&r.text);
    }
    s
}

pub(crate) fn style_at_offset(runs: &[StyledRun], offset: usize) -> InlineStyle {
    let mut pos = 0;
    for r in runs {
        let end = pos + r.text.len();
        if offset <= end {
            return r.style;
        }
        pos = end;
    }
    runs.last().map(|r| r.style).unwrap_or_default()
}

pub(crate) fn insert_into_runs(
    runs: &[StyledRun],
    offset: usize,
    text: &str,
    style: InlineStyle,
) -> Vec<StyledRun> {
    let (mut head, tail) = split_runs_at(runs, offset);
    head.push(StyledRun {
        text: text.to_string(),
        style,
    });
    head.extend(tail);
    normalize_runs(head)
}

pub(crate) fn remove_range_from_runs(
    runs: &[StyledRun],
    start: usize,
    end: usize,
) -> Vec<StyledRun> {
    if start >= end {
        return runs.to_vec();
    }
    let (head, _) = split_runs_at(runs, start);
    let (_, tail) = split_runs_at(runs, end);
    let mut out = head;
    out.extend(tail);
    normalize_runs(out)
}

pub(crate) fn split_runs_at(runs: &[StyledRun], offset: usize) -> (Vec<StyledRun>, Vec<StyledRun>) {
    let plain = flatten_runs(runs);
    let target = clamp_char_boundary(&plain, offset);
    let mut head = Vec::new();
    let mut tail = Vec::new();
    let mut cursor = 0;

    for r in runs {
        let len = r.text.len();
        let end = cursor + len;
        if end <= target {
            head.push(r.clone());
        } else if cursor >= target {
            tail.push(r.clone());
        } else {
            let local = clamp_char_boundary(&r.text, target - cursor);
            if local > 0 {
                head.push(StyledRun {
                    text: r.text[..local].to_string(),
                    style: r.style,
                });
            }
            if local < len {
                tail.push(StyledRun {
                    text: r.text[local..].to_string(),
                    style: r.style,
                });
            }
        }
        cursor = end;
    }
    (normalize_runs(head), normalize_runs(tail))
}

pub(crate) fn toggle_style_in_range<F>(
    runs: &[StyledRun],
    start: usize,
    end: usize,
    field: &F,
) -> Vec<StyledRun>
where
    F: Fn(&mut InlineStyle) -> &mut bool,
{
    let (head, rest) = split_runs_at(runs, start);
    let (mid, tail) = split_runs_at(&rest, end.saturating_sub(start));

    let all_set = !mid.is_empty()
        && mid.iter().all(|r| {
            let mut copy = r.style;
            *field(&mut copy)
        });
    let target_val = !all_set;

    let mut out = head;
    for mut r in mid {
        *field(&mut r.style) = target_val;
        out.push(r);
    }
    out.extend(tail);
    normalize_runs(out)
}
