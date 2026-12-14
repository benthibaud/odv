use super::CommandOutcome;
use super::text::*;
use crate::ast::{BlockNode, DocumentAst, InlineNode, Visibility};
use crate::editor::{
    EditorState, flatten_runs, inlines_to_runs, remove_range_from_runs, runs_to_inlines,
};
use crate::history::{EditGroup, TextEditKind, is_coalescing_boundary_char};
use crate::model::selection::{
    Cursor, Selection, block_children_mut, block_children_slice, block_plain_len, block_plain_text,
    clamp_char_boundary, locate_list_item,
};
use crate::projection::{is_block_visible_in_mode, plain_inlines};

fn remove_thematic_break_at(doc: &mut DocumentAst, idx: usize, prefer_prev: bool) -> Cursor {
    if doc.blocks.len() == 1 {
        let new_id = doc.alloc_id();
        doc.blocks[0] = BlockNode::Paragraph {
            id: new_id,
            children: vec![InlineNode::Text {
                text: String::new(),
            }],
            visibility: Visibility::All,
        };
        return Cursor {
            block_id: new_id,
            offset: 0,
        };
    }
    doc.blocks.remove(idx);
    if prefer_prev && idx > 0 {
        let prev = &doc.blocks[idx - 1];
        return Cursor {
            block_id: prev.id(),
            offset: block_plain_len(prev),
        };
    }
    let fallback_idx = idx.min(doc.blocks.len() - 1);
    Cursor {
        block_id: doc.blocks[fallback_idx].id(),
        offset: 0,
    }
}

pub(super) fn apply_backspace(editor: &mut EditorState) -> CommandOutcome {
    let selection = editor.selection;
    let active_view = editor.active_view;

    if selection.ordered_span(editor.history.current()).is_none()
        && let Some(cur) = selection.focus
        && let Some(idx) = editor.history.current().index_of(cur.block_id)
    {
        match &editor.history.current().blocks[idx] {
            BlockNode::List { items, .. } => {
                if let Some((item_idx, local)) = locate_list_item(items, cur.offset) {
                    let item_plain = plain_inlines(&items[item_idx]);
                    let pos = clamp_char_boundary(&item_plain, local);
                    if pos > 0 {
                        let (prev, deleted_char) = item_plain[..pos]
                            .char_indices()
                            .next_back()
                            .unwrap_or((0, '\0'));
                        let group = EditGroup::Coalesce {
                            kind: TextEditKind::DeleteBackward,
                            breaks_after: is_coalescing_boundary_char(deleted_char),
                        };
                        if let Some(Some(new_off)) =
                            editor
                                .history
                                .apply_block_edit(cur.block_id, group, |block| {
                                    let BlockNode::List { items, .. } = block else {
                                        return None;
                                    };
                                    let runs = inlines_to_runs(&items[item_idx]);
                                    let updated = remove_range_from_runs(&runs, prev, pos);
                                    items[item_idx] = runs_to_inlines(&updated);
                                    Some(list_flat_offset(items, item_idx, prev))
                                })
                        {
                            editor.selection = Selection::caret(cur.block_id, new_off);
                            return CommandOutcome::Applied;
                        }
                        return CommandOutcome::NoOp;
                    }
                }
            }
            block => {
                if let Some(plain) = block_plain_text(block) {
                    let pos = clamp_char_boundary(&plain, cur.offset);
                    if pos > 0 {
                        let (prev, deleted_char) =
                            plain[..pos].char_indices().next_back().unwrap_or((0, '\0'));
                        let group = EditGroup::Coalesce {
                            kind: TextEditKind::DeleteBackward,
                            breaks_after: is_coalescing_boundary_char(deleted_char),
                        };
                        if editor
                            .history
                            .apply_block_edit(cur.block_id, group, |block| {
                                if let Some(children) = block_children_mut(block) {
                                    let runs = inlines_to_runs(children);
                                    let updated = remove_range_from_runs(&runs, prev, pos);
                                    *children = runs_to_inlines(&updated);
                                }
                            })
                            .is_some()
                        {
                            editor.selection = Selection::caret(cur.block_id, prev);
                            return CommandOutcome::Applied;
                        }
                        return CommandOutcome::NoOp;
                    }
                }
            }
        }
    }

    let res = editor.history.apply(|doc| {
        if let Some(span) = selection.ordered_span(doc) {
            return delete_span_in_doc(doc, span, active_view).map(Some);
        }
        let Some(cur) = selection.focus else {
            return Ok(None);
        };
        let Some(idx) = doc.index_of(cur.block_id) else {
            return Ok(None);
        };

        if matches!(doc.blocks[idx], BlockNode::ThematicBreak { .. }) {
            return Ok(Some(remove_thematic_break_at(doc, idx, true)));
        }

        if let BlockNode::List {
            items, visibility, ..
        } = &doc.blocks[idx]
        {
            let list_vis = *visibility;
            let Some((item_idx, local)) = locate_list_item(items, cur.offset) else {
                return Ok(None);
            };
            let item_plain = plain_inlines(&items[item_idx]);
            let pos = clamp_char_boundary(&item_plain, local);

            if pos > 0 {
                let prev = item_plain[..pos]
                    .char_indices()
                    .next_back()
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                if let BlockNode::List { items, .. } = &mut doc.blocks[idx] {
                    let runs = inlines_to_runs(&items[item_idx]);
                    let updated = remove_range_from_runs(&runs, prev, pos);
                    items[item_idx] = runs_to_inlines(&updated);
                    let new_off = list_flat_offset(items, item_idx, prev);
                    return Ok(Some(Cursor {
                        block_id: cur.block_id,
                        offset: new_off,
                    }));
                }
            }

            if item_idx > 0
                && let BlockNode::List { items, .. } = &mut doc.blocks[idx]
            {
                let removed = items.remove(item_idx);
                let prev_runs = inlines_to_runs(&items[item_idx - 1]);
                let prev_len = flatten_runs(&prev_runs).len();
                let mut merged = prev_runs;
                merged.extend(inlines_to_runs(&removed));
                items[item_idx - 1] = runs_to_inlines(&merged);
                let new_off = list_flat_offset(items, item_idx - 1, prev_len);
                return Ok(Some(Cursor {
                    block_id: cur.block_id,
                    offset: new_off,
                }));
            }

            // item_idx == 0 && pos == 0: merge with previous visible block
            if idx == 0 || !is_block_visible_in_mode(&doc.blocks[idx - 1], active_view) {
                return Ok(None);
            }
            let prev_idx = idx - 1;
            if matches!(doc.blocks[prev_idx], BlockNode::ThematicBreak { .. }) {
                doc.blocks.remove(prev_idx);
                return Ok(Some(Cursor {
                    block_id: cur.block_id,
                    offset: 0,
                }));
            }
            check_merge_visibility(doc.blocks[prev_idx].visibility(), list_vis)?;
            let prev_id = doc.blocks[prev_idx].id();
            if matches!(doc.blocks[prev_idx], BlockNode::List { .. }) {
                let cur_items = if let BlockNode::List { items, .. } = doc.blocks.remove(idx) {
                    items
                } else {
                    Vec::new()
                };
                if let BlockNode::List {
                    items: prev_items, ..
                } = &mut doc.blocks[prev_idx]
                {
                    let join_idx = prev_items.len();
                    let off = if join_idx == 0 {
                        0
                    } else {
                        list_flat_offset(prev_items, join_idx, 0) - 1
                    };
                    if let (Some(last_prev), Some(first_cur)) =
                        (prev_items.last_mut(), cur_items.first())
                    {
                        let mut runs = inlines_to_runs(last_prev);
                        let join_len = flatten_runs(&runs).len();
                        runs.extend(inlines_to_runs(first_cur));
                        *last_prev = runs_to_inlines(&runs);
                        let new_off = list_flat_offset(prev_items, join_idx - 1, join_len);
                        prev_items.extend(cur_items.into_iter().skip(1));
                        return Ok(Some(Cursor {
                            block_id: prev_id,
                            offset: new_off,
                        }));
                    }
                    prev_items.extend(cur_items);
                    return Ok(Some(Cursor {
                        block_id: prev_id,
                        offset: off,
                    }));
                }
            }
            if block_children_slice(&doc.blocks[prev_idx]).is_none() {
                return Ok(None);
            }
            let first_item = if let BlockNode::List { items, .. } = &mut doc.blocks[idx] {
                if items.is_empty() {
                    Vec::new()
                } else {
                    items.remove(0)
                }
            } else {
                Vec::new()
            };
            let prev_len =
                if let Some(prev_children) = block_children_mut(&mut doc.blocks[prev_idx]) {
                    let mut prev_runs = inlines_to_runs(prev_children);
                    let prev_len = flatten_runs(&prev_runs).len();
                    prev_runs.extend(inlines_to_runs(&first_item));
                    *prev_children = runs_to_inlines(&prev_runs);
                    prev_len
                } else {
                    0
                };
            if let BlockNode::List { items, .. } = &doc.blocks[idx]
                && items.is_empty()
            {
                doc.blocks.remove(idx);
            }
            return Ok(Some(Cursor {
                block_id: prev_id,
                offset: prev_len,
            }));
        }

        let Some(plain) = block_plain_text(&doc.blocks[idx]) else {
            return Ok(None);
        };
        let pos = clamp_char_boundary(&plain, cur.offset);

        if pos == 0 {
            if idx == 0 {
                return Ok(None);
            }
            let prev_idx = idx - 1;
            if !is_block_visible_in_mode(&doc.blocks[prev_idx], active_view) {
                return Ok(None);
            }
            if matches!(doc.blocks[prev_idx], BlockNode::ThematicBreak { .. }) {
                doc.blocks.remove(prev_idx);
                return Ok(Some(Cursor {
                    block_id: cur.block_id,
                    offset: 0,
                }));
            }
            if matches!(doc.blocks[prev_idx], BlockNode::List { .. }) {
                check_merge_visibility(
                    doc.blocks[prev_idx].visibility(),
                    doc.blocks[idx].visibility(),
                )?;
                let prev_id = doc.blocks[prev_idx].id();
                let cur_runs = block_children_slice(&doc.blocks[idx])
                    .map(inlines_to_runs)
                    .unwrap_or_default();
                if let BlockNode::List {
                    items: prev_items, ..
                } = &mut doc.blocks[prev_idx]
                {
                    let last_idx = prev_items.len().saturating_sub(1);
                    let prev_len = if let Some(last_item) = prev_items.last_mut() {
                        let mut runs = inlines_to_runs(last_item);
                        let len = flatten_runs(&runs).len();
                        runs.extend(cur_runs);
                        *last_item = runs_to_inlines(&runs);
                        len
                    } else {
                        prev_items.push(runs_to_inlines(&cur_runs));
                        0
                    };
                    let new_off = list_flat_offset(prev_items, last_idx, prev_len);
                    doc.blocks.remove(idx);
                    return Ok(Some(Cursor {
                        block_id: prev_id,
                        offset: new_off,
                    }));
                }
            }
            if block_children_slice(&doc.blocks[prev_idx]).is_none() {
                return Ok(None);
            }
            check_merge_visibility(
                doc.blocks[prev_idx].visibility(),
                doc.blocks[idx].visibility(),
            )?;
            let prev_id = doc.blocks[prev_idx].id();
            let cur_runs = block_children_slice(&doc.blocks[idx])
                .map(inlines_to_runs)
                .unwrap_or_default();
            let prev_len =
                if let Some(prev_children) = block_children_mut(&mut doc.blocks[prev_idx]) {
                    let mut prev_runs = inlines_to_runs(prev_children);
                    let prev_len = flatten_runs(&prev_runs).len();
                    prev_runs.extend(cur_runs);
                    *prev_children = runs_to_inlines(&prev_runs);
                    prev_len
                } else {
                    0
                };
            doc.blocks.remove(idx);
            return Ok(Some(Cursor {
                block_id: prev_id,
                offset: prev_len,
            }));
        }

        let prev = plain[..pos]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0);
        if let Some(children) = block_children_mut(&mut doc.blocks[idx]) {
            let runs = inlines_to_runs(children);
            let updated = remove_range_from_runs(&runs, prev, pos);
            *children = runs_to_inlines(&updated);
        }
        Ok(Some(Cursor {
            block_id: cur.block_id,
            offset: prev,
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

pub(super) fn apply_delete_forward(editor: &mut EditorState) -> CommandOutcome {
    let selection = editor.selection;
    let active_view = editor.active_view;

    if selection.ordered_span(editor.history.current()).is_none()
        && let Some(cur) = selection.focus
        && let Some(idx) = editor.history.current().index_of(cur.block_id)
    {
        match &editor.history.current().blocks[idx] {
            BlockNode::List { items, .. } => {
                if let Some((item_idx, local)) = locate_list_item(items, cur.offset) {
                    let item_plain = plain_inlines(&items[item_idx]);
                    let pos = clamp_char_boundary(&item_plain, local);
                    if pos < item_plain.len() {
                        let mut chars = item_plain[pos..].char_indices();
                        let deleted_char = chars.next().map(|(_, c)| c).unwrap_or('\0');
                        let next = chars
                            .next()
                            .map(|(i, _)| pos + i)
                            .unwrap_or(item_plain.len());
                        let group = EditGroup::Coalesce {
                            kind: TextEditKind::DeleteForward,
                            breaks_after: is_coalescing_boundary_char(deleted_char),
                        };
                        if let Some(Some(new_off)) =
                            editor
                                .history
                                .apply_block_edit(cur.block_id, group, |block| {
                                    let BlockNode::List { items, .. } = block else {
                                        return None;
                                    };
                                    let runs = inlines_to_runs(&items[item_idx]);
                                    let updated = remove_range_from_runs(&runs, pos, next);
                                    items[item_idx] = runs_to_inlines(&updated);
                                    Some(list_flat_offset(items, item_idx, pos))
                                })
                        {
                            editor.selection = Selection::caret(cur.block_id, new_off);
                            return CommandOutcome::Applied;
                        }
                        return CommandOutcome::NoOp;
                    }
                }
            }
            block => {
                if let Some(plain) = block_plain_text(block) {
                    let pos = clamp_char_boundary(&plain, cur.offset);
                    if pos < plain.len() {
                        let mut chars = plain[pos..].char_indices();
                        let deleted_char = chars.next().map(|(_, c)| c).unwrap_or('\0');
                        let next = chars.next().map(|(i, _)| pos + i).unwrap_or(plain.len());
                        let group = EditGroup::Coalesce {
                            kind: TextEditKind::DeleteForward,
                            breaks_after: is_coalescing_boundary_char(deleted_char),
                        };
                        if editor
                            .history
                            .apply_block_edit(cur.block_id, group, |block| {
                                if let Some(children) = block_children_mut(block) {
                                    let runs = inlines_to_runs(children);
                                    let updated = remove_range_from_runs(&runs, pos, next);
                                    *children = runs_to_inlines(&updated);
                                }
                            })
                            .is_some()
                        {
                            editor.selection = Selection::caret(cur.block_id, pos);
                            return CommandOutcome::Applied;
                        }
                        return CommandOutcome::NoOp;
                    }
                }
            }
        }
    }

    let res = editor.history.apply(|doc| {
        if let Some(span) = selection.ordered_span(doc) {
            return delete_span_in_doc(doc, span, active_view).map(Some);
        }
        let Some(cur) = selection.focus else {
            return Ok(None);
        };
        let Some(idx) = doc.index_of(cur.block_id) else {
            return Ok(None);
        };

        if matches!(doc.blocks[idx], BlockNode::ThematicBreak { .. }) {
            return Ok(Some(remove_thematic_break_at(doc, idx, false)));
        }

        if let BlockNode::List {
            items, visibility, ..
        } = &doc.blocks[idx]
        {
            let list_vis = *visibility;
            let Some((item_idx, local)) = locate_list_item(items, cur.offset) else {
                return Ok(None);
            };
            let item_plain = plain_inlines(&items[item_idx]);
            let pos = clamp_char_boundary(&item_plain, local);
            let item_count = items.len();

            if pos < item_plain.len() {
                let next = item_plain[pos..]
                    .char_indices()
                    .nth(1)
                    .map(|(i, _)| pos + i)
                    .unwrap_or(item_plain.len());
                if let BlockNode::List { items, .. } = &mut doc.blocks[idx] {
                    let runs = inlines_to_runs(&items[item_idx]);
                    let updated = remove_range_from_runs(&runs, pos, next);
                    items[item_idx] = runs_to_inlines(&updated);
                    let new_off = list_flat_offset(items, item_idx, pos);
                    return Ok(Some(Cursor {
                        block_id: cur.block_id,
                        offset: new_off,
                    }));
                }
            }

            if item_idx + 1 < item_count
                && let BlockNode::List { items, .. } = &mut doc.blocks[idx]
            {
                let next_item = items.remove(item_idx + 1);
                let mut runs = inlines_to_runs(&items[item_idx]);
                let join_len = flatten_runs(&runs).len();
                runs.extend(inlines_to_runs(&next_item));
                items[item_idx] = runs_to_inlines(&runs);
                let new_off = list_flat_offset(items, item_idx, join_len);
                return Ok(Some(Cursor {
                    block_id: cur.block_id,
                    offset: new_off,
                }));
            }

            // End of last item: merge with next visible block
            let next_idx = idx + 1;
            if next_idx >= doc.blocks.len()
                || !is_block_visible_in_mode(&doc.blocks[next_idx], active_view)
            {
                return Ok(None);
            }
            if matches!(doc.blocks[next_idx], BlockNode::ThematicBreak { .. }) {
                doc.blocks.remove(next_idx);
                return Ok(Some(Cursor {
                    block_id: cur.block_id,
                    offset: cur.offset,
                }));
            }
            check_merge_visibility(list_vis, doc.blocks[next_idx].visibility())?;
            if matches!(doc.blocks[next_idx], BlockNode::List { .. }) {
                let next_items = if let BlockNode::List { items, .. } = doc.blocks.remove(next_idx)
                {
                    items
                } else {
                    Vec::new()
                };
                if let BlockNode::List { items, .. } = &mut doc.blocks[idx] {
                    if let (Some(last_cur), Some(first_next)) =
                        (items.last_mut(), next_items.first())
                    {
                        let mut runs = inlines_to_runs(last_cur);
                        runs.extend(inlines_to_runs(first_next));
                        *last_cur = runs_to_inlines(&runs);
                        items.extend(next_items.into_iter().skip(1));
                    } else {
                        items.extend(next_items);
                    }
                    return Ok(Some(Cursor {
                        block_id: cur.block_id,
                        offset: cur.offset,
                    }));
                }
            }
            if block_children_slice(&doc.blocks[next_idx]).is_none() {
                return Ok(None);
            }
            let next_runs = block_children_slice(&doc.blocks[next_idx])
                .map(inlines_to_runs)
                .unwrap_or_default();
            if let BlockNode::List { items, .. } = &mut doc.blocks[idx]
                && let Some(last_item) = items.last_mut()
            {
                let mut runs = inlines_to_runs(last_item);
                runs.extend(next_runs);
                *last_item = runs_to_inlines(&runs);
            }
            doc.blocks.remove(next_idx);
            return Ok(Some(Cursor {
                block_id: cur.block_id,
                offset: cur.offset,
            }));
        }

        let Some(plain) = block_plain_text(&doc.blocks[idx]) else {
            return Ok(None);
        };
        let pos = clamp_char_boundary(&plain, cur.offset);

        if pos >= plain.len() {
            let next_idx = idx + 1;
            if next_idx >= doc.blocks.len()
                || !is_block_visible_in_mode(&doc.blocks[next_idx], active_view)
            {
                return Ok(None);
            }
            if matches!(doc.blocks[next_idx], BlockNode::ThematicBreak { .. }) {
                doc.blocks.remove(next_idx);
                return Ok(Some(Cursor {
                    block_id: cur.block_id,
                    offset: pos,
                }));
            }
            if matches!(doc.blocks[next_idx], BlockNode::List { .. }) {
                check_merge_visibility(
                    doc.blocks[idx].visibility(),
                    doc.blocks[next_idx].visibility(),
                )?;
                let first_item = if let BlockNode::List { items, .. } = &mut doc.blocks[next_idx] {
                    if items.is_empty() {
                        Vec::new()
                    } else {
                        items.remove(0)
                    }
                } else {
                    Vec::new()
                };
                if let Some(children) = block_children_mut(&mut doc.blocks[idx]) {
                    let mut runs = inlines_to_runs(children);
                    runs.extend(inlines_to_runs(&first_item));
                    *children = runs_to_inlines(&runs);
                }
                if let BlockNode::List { items, .. } = &doc.blocks[next_idx]
                    && items.is_empty()
                {
                    doc.blocks.remove(next_idx);
                }
                return Ok(Some(Cursor {
                    block_id: cur.block_id,
                    offset: pos,
                }));
            }
            if block_children_slice(&doc.blocks[next_idx]).is_none() {
                return Ok(None);
            }
            check_merge_visibility(
                doc.blocks[idx].visibility(),
                doc.blocks[next_idx].visibility(),
            )?;
            let next_runs = block_children_slice(&doc.blocks[next_idx])
                .map(inlines_to_runs)
                .unwrap_or_default();
            if let Some(children) = block_children_mut(&mut doc.blocks[idx]) {
                let mut runs = inlines_to_runs(children);
                runs.extend(next_runs);
                *children = runs_to_inlines(&runs);
            }
            doc.blocks.remove(next_idx);
            return Ok(Some(Cursor {
                block_id: cur.block_id,
                offset: pos,
            }));
        }

        let next = plain[pos..]
            .char_indices()
            .nth(1)
            .map(|(i, _)| pos + i)
            .unwrap_or(plain.len());
        if let Some(children) = block_children_mut(&mut doc.blocks[idx]) {
            let runs = inlines_to_runs(children);
            let updated = remove_range_from_runs(&runs, pos, next);
            *children = runs_to_inlines(&updated);
        }
        Ok(Some(Cursor {
            block_id: cur.block_id,
            offset: pos,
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
