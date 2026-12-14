use super::CommandOutcome;
use super::text::*;
use crate::ast::{BlockNode, BreakTarget, InlineNode, Visibility};
use crate::editor::{
    EditorState, InlineStyle, flatten_runs, inlines_to_runs, runs_to_inlines, split_runs_at,
};
use crate::model::selection::{
    Cursor, Selection, block_children_mut, block_children_slice, block_plain_len, list_item_ranges,
    locate_list_item,
};
use crate::projection::plain_inlines;

pub(super) fn apply_split_block(editor: &mut EditorState) -> CommandOutcome {
    let selection = editor.selection;
    let active_view = editor.active_view;
    let res = editor.history.apply(|doc| {
        let cur = if let Some(span) = selection.ordered_span(doc) {
            delete_span_in_doc(doc, span, active_view)?
        } else {
            let Some(cur) = selection.focus else {
                return Ok(None);
            };
            cur
        };
        let Some(idx) = doc.index_of(cur.block_id) else {
            return Ok(None);
        };

        if matches!(doc.blocks[idx], BlockNode::ThematicBreak { .. }) {
            let new_id = doc.alloc_id();
            doc.blocks.insert(
                idx + 1,
                BlockNode::Paragraph {
                    id: new_id,
                    children: vec![InlineNode::Text {
                        text: String::new(),
                    }],
                    visibility: Visibility::All,
                },
            );
            return Ok(Some(Cursor {
                block_id: new_id,
                offset: 0,
            }));
        }

        if let BlockNode::List {
            id: list_id,
            items,
            visibility,
            ..
        } = &mut doc.blocks[idx]
        {
            let list_id = *list_id;
            let list_vis = *visibility;
            let Some((item_idx, local)) = locate_list_item(items, cur.offset) else {
                return Ok(None);
            };
            let item_plain = plain_inlines(&items[item_idx]);
            if item_plain.is_empty() && item_idx + 1 == items.len() {
                if items.len() == 1 {
                    doc.blocks[idx] = BlockNode::Paragraph {
                        id: list_id,
                        children: vec![InlineNode::Text {
                            text: String::new(),
                        }],
                        visibility: list_vis,
                    };
                    return Ok(Some(Cursor {
                        block_id: list_id,
                        offset: 0,
                    }));
                }
                items.pop();
                let new_id = doc.alloc_id();
                doc.blocks.insert(
                    idx + 1,
                    BlockNode::Paragraph {
                        id: new_id,
                        children: vec![InlineNode::Text {
                            text: String::new(),
                        }],
                        visibility: list_vis,
                    },
                );
                return Ok(Some(Cursor {
                    block_id: new_id,
                    offset: 0,
                }));
            }

            let runs = inlines_to_runs(&items[item_idx]);
            let (head_runs, tail_runs) = split_runs_at(&runs, local);
            items[item_idx] = runs_to_inlines(&head_runs);
            items.insert(item_idx + 1, runs_to_inlines(&tail_runs));
            let new_off = list_flat_offset(items, item_idx + 1, 0);
            return Ok(Some(Cursor {
                block_id: list_id,
                offset: new_off,
            }));
        }

        let block_vis = doc.blocks[idx].visibility();
        let Some(children) = block_children_mut(&mut doc.blocks[idx]) else {
            return Ok(None);
        };
        let runs = inlines_to_runs(children);
        let (head_runs, tail_runs) = split_runs_at(&runs, cur.offset);
        *children = runs_to_inlines(&head_runs);
        let tail_inlines = runs_to_inlines(&tail_runs);
        let new_id = doc.alloc_id();
        doc.blocks.insert(
            idx + 1,
            BlockNode::Paragraph {
                id: new_id,
                children: tail_inlines,
                visibility: block_vis,
            },
        );
        Ok(Some(Cursor {
            block_id: new_id,
            offset: 0,
        }))
    });

    match res {
        Ok(Some(next_cur)) => {
            editor.selection = Selection::caret(next_cur.block_id, next_cur.offset);
            CommandOutcome::Applied
        }
        Ok(None) => CommandOutcome::NoOp,
        Err(rej) => CommandOutcome::Rejected(rej),
    }
}

pub(super) fn apply_insert_page_break(
    editor: &mut EditorState,
    target: BreakTarget,
) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let inserted = editor.history.apply(|doc| {
        let Some(idx) = doc.index_of(cur.block_id) else {
            return false;
        };
        let id = doc.alloc_id();
        doc.blocks
            .insert(idx + 1, BlockNode::PageBreak { id, target });
        true
    });
    if inserted {
        editor.selection.collapse_to_focus();
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

fn check_style_in_range<F>(inlines: &[InlineNode], s: usize, e: usize, field: &F) -> (bool, bool)
where
    F: Fn(&mut InlineStyle) -> &mut bool,
{
    if s >= e {
        return (false, true);
    }
    let runs = inlines_to_runs(inlines);
    let (head_rest, _) = split_runs_at(&runs, e);
    let (_, mid) = split_runs_at(&head_rest, s);
    if mid.is_empty() {
        return (false, true);
    }
    let all_set = mid.iter().all(|r| {
        let mut copy = r.style;
        *field(&mut copy)
    });
    (true, all_set)
}

fn set_style_in_range<F>(
    inlines: &mut Vec<InlineNode>,
    s: usize,
    e: usize,
    target_val: bool,
    field: &F,
) where
    F: Fn(&mut InlineStyle) -> &mut bool,
{
    if s >= e {
        return;
    }
    let runs = inlines_to_runs(inlines);
    let (head, rest) = split_runs_at(&runs, s);
    let (mid, tail) = split_runs_at(&rest, e.saturating_sub(s));
    let mut out = head;
    for mut r in mid {
        *field(&mut r.style) = target_val;
        out.push(r);
    }
    out.extend(tail);
    *inlines = runs_to_inlines(&out);
}

pub(super) fn apply_toggle_style<F>(editor: &mut EditorState, field: F) -> CommandOutcome
where
    F: Fn(&mut InlineStyle) -> &mut bool,
{
    let selection = editor.selection;
    let active_view = editor.active_view;
    let applied = editor.history.apply(|doc| {
        if let Some(span) = selection.ordered_span(doc) {
            let mut ranges: Vec<(usize, usize, usize)> = Vec::new();
            let mut all_set = true;
            let mut any_non_empty = false;

            for idx in span.start_idx..=span.end_idx {
                let block_id = doc.blocks[idx].id();
                let Some((s, e)) = selection.block_range_in_view(doc, block_id, active_view) else {
                    continue;
                };
                if s >= e {
                    continue;
                }
                match &doc.blocks[idx] {
                    BlockNode::List { items, .. } => {
                        let item_ranges = list_item_ranges(items);
                        for (i, item) in items.iter().enumerate() {
                            let (is, ie) = item_ranges[i];
                            let ls = s.max(is);
                            let le = e.min(ie);
                            if ls < le {
                                let (non_empty, set) =
                                    check_style_in_range(item, ls - is, le - is, &field);
                                if non_empty {
                                    any_non_empty = true;
                                    if !set {
                                        all_set = false;
                                    }
                                }
                            }
                        }
                        ranges.push((idx, s, e));
                    }
                    b => {
                        if let Some(children) = block_children_slice(b) {
                            let (non_empty, set) = check_style_in_range(children, s, e, &field);
                            if non_empty {
                                any_non_empty = true;
                                if !set {
                                    all_set = false;
                                }
                                ranges.push((idx, s, e));
                            }
                        }
                    }
                }
            }

            if !any_non_empty {
                return false;
            }
            let target_val = !all_set;
            for (idx, s, e) in ranges {
                match &mut doc.blocks[idx] {
                    BlockNode::List { items, .. } => {
                        let item_ranges = list_item_ranges(items);
                        for (i, item) in items.iter_mut().enumerate() {
                            let (is, ie) = item_ranges[i];
                            let ls = s.max(is);
                            let le = e.min(ie);
                            if ls < le {
                                set_style_in_range(item, ls - is, le - is, target_val, &field);
                            }
                        }
                    }
                    b => {
                        if let Some(children) = block_children_mut(b) {
                            set_style_in_range(children, s, e, target_val, &field);
                        }
                    }
                }
            }
            return true;
        }

        let Some(cur) = selection.focus else {
            return false;
        };
        let Some(block) = doc.block_mut(cur.block_id) else {
            return false;
        };
        if let BlockNode::List { items, .. } = block {
            let Some((item_idx, _)) = locate_list_item(items, cur.offset) else {
                return false;
            };
            let runs = inlines_to_runs(&items[item_idx]);
            let total_len = flatten_runs(&runs).len();
            if total_len == 0 {
                return false;
            }
            let updated = crate::editor::toggle_style_in_range(&runs, 0, total_len, &field);
            items[item_idx] = runs_to_inlines(&updated);
            return true;
        }
        let Some(children) = block_children_mut(block) else {
            return false;
        };
        let runs = inlines_to_runs(children);
        let total_len = flatten_runs(&runs).len();
        if total_len == 0 {
            return false;
        }
        let updated = crate::editor::toggle_style_in_range(&runs, 0, total_len, &field);
        *children = runs_to_inlines(&updated);
        true
    });

    if applied {
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

pub(super) fn apply_toggle_list(editor: &mut EditorState, ordered: bool) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let next_cursor = editor.history.apply(|doc| {
        let idx = doc.index_of(cur.block_id)?;
        let id = doc.blocks[idx].id();
        let vis = doc.blocks[idx].visibility();
        match &mut doc.blocks[idx] {
            BlockNode::Heading { children, .. }
            | BlockNode::Paragraph { children, .. }
            | BlockNode::Blockquote { children, .. } => {
                let items = vec![std::mem::take(children)];
                doc.blocks[idx] = BlockNode::List {
                    id,
                    ordered,
                    items,
                    visibility: vis,
                };
                Some(Cursor {
                    block_id: id,
                    offset: cur.offset.min(block_plain_len(&doc.blocks[idx])),
                })
            }
            BlockNode::List {
                ordered: cur_ord,
                items,
                ..
            } => {
                if *cur_ord != ordered {
                    *cur_ord = ordered;
                    return Some(cur);
                }
                let drained = std::mem::take(items);
                if drained.is_empty() {
                    doc.blocks[idx] = BlockNode::Paragraph {
                        id,
                        children: vec![InlineNode::Text {
                            text: String::new(),
                        }],
                        visibility: vis,
                    };
                } else {
                    let mut new_blocks = Vec::with_capacity(drained.len());
                    for (i, item_children) in drained.into_iter().enumerate() {
                        let pid = if i == 0 { id } else { doc.alloc_id() };
                        new_blocks.push(BlockNode::Paragraph {
                            id: pid,
                            children: item_children,
                            visibility: vis,
                        });
                    }
                    doc.blocks.splice(idx..=idx, new_blocks);
                }
                Some(Cursor {
                    block_id: id,
                    offset: 0,
                })
            }
            BlockNode::Aside { .. }
            | BlockNode::Media { .. }
            | BlockNode::Calc { .. }
            | BlockNode::Table { .. }
            | BlockNode::StructuredList { .. }
            | BlockNode::PageBreak { .. }
            | BlockNode::ThematicBreak { .. } => None,
        }
    });
    if let Some(next_cur) = next_cursor {
        editor.selection = Selection::caret(next_cur.block_id, next_cur.offset);
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

pub(super) fn apply_insert_thematic_break(editor: &mut EditorState) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let new_id = editor.history.apply(|doc| {
        let idx = doc.index_of(cur.block_id)?;
        let id = doc.alloc_id();
        doc.blocks.insert(idx + 1, BlockNode::ThematicBreak { id });
        Some(id)
    });
    if let Some(id) = new_id {
        editor.selection = Selection::caret(id, 0);
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

pub(super) fn apply_set_heading(editor: &mut EditorState, level: Option<u8>) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let applied = editor.history.apply(|doc| {
        let Some(block) = doc.block_mut(cur.block_id) else {
            return false;
        };
        let id = block.id();
        let vis = block.visibility();
        let children = match block {
            BlockNode::Heading { children, .. }
            | BlockNode::Paragraph { children, .. }
            | BlockNode::Blockquote { children, .. } => std::mem::take(children),
            _ => return false,
        };
        let (note, collapsed, status) = match block {
            BlockNode::Heading {
                note,
                collapsed,
                status,
                ..
            } => (note.take(), *collapsed, *status),
            _ => (None, false, None),
        };
        *block = match level {
            Some(lvl) => BlockNode::Heading {
                id,
                level: lvl.clamp(1, 5),
                children,
                note,
                collapsed,
                status,
                visibility: vis,
            },
            None => BlockNode::Paragraph {
                id,
                children,
                visibility: vis,
            },
        };
        true
    });
    if applied {
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}
