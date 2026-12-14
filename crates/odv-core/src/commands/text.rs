use super::{CommandOutcome, CommandRejection};
use crate::ast::{BlockNode, DocumentAst, InlineNode, ViewMode, Visibility};
use crate::editor::{
    EditorState, StyledRun, flatten_runs, inlines_to_runs, insert_into_runs,
    remove_range_from_runs, runs_to_inlines, split_runs_at, style_at_offset,
};
use crate::history::{EditGroup, TextEditKind, is_coalescing_boundary_text};
use crate::model::selection::{
    Cursor, Selection, SelectionSpan, block_children_mut, block_children_slice, block_plain_len,
    clamp_char_boundary, locate_list_item,
};
use crate::projection::{is_block_visible_in_mode, plain_inlines};
use crate::typo::{AutoTextCatalog, TypoProfile, apply_micro_typo};

pub(super) fn check_merge_visibility(
    target: Visibility,
    source: Visibility,
) -> Result<(), CommandRejection> {
    if target != source {
        return Err(CommandRejection::VisibilityConflict { source, target });
    }
    Ok(())
}

pub(super) fn list_flat_offset(
    items: &[Vec<InlineNode>],
    item_idx: usize,
    local_offset: usize,
) -> usize {
    let mut off = 0usize;
    for item in items.iter().take(item_idx) {
        off += plain_inlines(item).len() + 1;
    }
    off + local_offset
}

pub(super) fn delete_range_in_list_items(
    items: &mut Vec<Vec<InlineNode>>,
    start: usize,
    end: usize,
) -> usize {
    if start >= end || items.is_empty() {
        return start;
    }
    let Some((s_item, s_local)) = locate_list_item(items, start) else {
        return start;
    };
    let Some((e_item, e_local)) = locate_list_item(items, end) else {
        return start;
    };
    if s_item == e_item {
        let runs = inlines_to_runs(&items[s_item]);
        let updated = remove_range_from_runs(&runs, s_local, e_local);
        items[s_item] = runs_to_inlines(&updated);
    } else {
        let s_runs = inlines_to_runs(&items[s_item]);
        let (head, _) = split_runs_at(&s_runs, s_local);
        let e_runs = inlines_to_runs(&items[e_item]);
        let (_, tail) = split_runs_at(&e_runs, e_local);
        let mut merged = head;
        merged.extend(tail);
        items[s_item] = runs_to_inlines(&merged);
        items.drain(s_item + 1..=e_item);
    }
    list_flat_offset(items, s_item, s_local)
}

pub(super) fn truncate_block_from(block: &mut BlockNode, offset: usize) {
    let total = block_plain_len(block);
    match block {
        BlockNode::List { items, .. } => {
            delete_range_in_list_items(items, offset.min(total), total);
        }
        _ => {
            if let Some(children) = block_children_mut(block) {
                let runs = inlines_to_runs(children);
                let len = flatten_runs(&runs).len();
                let updated = remove_range_from_runs(&runs, offset.min(len), len);
                *children = runs_to_inlines(&updated);
            }
        }
    }
}

pub(super) fn truncate_block_head(block: &mut BlockNode, offset: usize) {
    match block {
        BlockNode::List { items, .. } => {
            delete_range_in_list_items(items, 0, offset);
        }
        _ => {
            if let Some(children) = block_children_mut(block) {
                let runs = inlines_to_runs(children);
                let len = flatten_runs(&runs).len();
                let updated = remove_range_from_runs(&runs, 0, offset.min(len));
                *children = runs_to_inlines(&updated);
            }
        }
    }
}

/// Delete a resolved selection span inside `doc` without mutating `doc` if rejected.
/// Preserves any blocks hidden in `active_view` without merging across them.
pub(super) fn delete_span_in_doc(
    doc: &mut DocumentAst,
    span: SelectionSpan,
    active_view: ViewMode,
) -> Result<Cursor, CommandRejection> {
    if span.start_idx == span.end_idx {
        match &mut doc.blocks[span.start_idx] {
            BlockNode::List { items, .. } => {
                let pos = delete_range_in_list_items(items, span.start.offset, span.end.offset);
                return Ok(Cursor {
                    block_id: span.start.block_id,
                    offset: pos,
                });
            }
            block => {
                if let Some(children) = block_children_mut(block) {
                    let runs = inlines_to_runs(children);
                    let len = flatten_runs(&runs).len();
                    let s = span.start.offset.min(len);
                    let e = span.end.offset.min(len);
                    let updated = remove_range_from_runs(&runs, s, e);
                    *children = runs_to_inlines(&updated);
                    return Ok(Cursor {
                        block_id: span.start.block_id,
                        offset: s,
                    });
                }
            }
        }
        return Ok(span.start);
    }

    let has_hidden_between = ((span.start_idx + 1)..span.end_idx)
        .any(|i| !is_block_visible_in_mode(&doc.blocks[i], active_view));

    if has_hidden_between {
        truncate_block_from(&mut doc.blocks[span.start_idx], span.start.offset);
        let end_len = block_plain_len(&doc.blocks[span.end_idx]);
        let remove_end = span.end.offset >= end_len;
        if !remove_end {
            truncate_block_head(&mut doc.blocks[span.end_idx], span.end.offset);
        }
        if remove_end && is_block_visible_in_mode(&doc.blocks[span.end_idx], active_view) {
            doc.blocks.remove(span.end_idx);
        }
        for i in ((span.start_idx + 1)..span.end_idx).rev() {
            if is_block_visible_in_mode(&doc.blocks[i], active_view) {
                doc.blocks.remove(i);
            }
        }
        return Ok(Cursor {
            block_id: span.start.block_id,
            offset: span.start.offset,
        });
    }

    let end_len = block_plain_len(&doc.blocks[span.end_idx]);
    let end_has_tail = span.end.offset < end_len;
    if end_has_tail {
        check_merge_visibility(
            doc.blocks[span.start_idx].visibility(),
            doc.blocks[span.end_idx].visibility(),
        )?;
    }

    if matches!(doc.blocks[span.start_idx], BlockNode::ThematicBreak { .. }) {
        if end_has_tail {
            truncate_block_head(&mut doc.blocks[span.end_idx], span.end.offset);
            let end_id = doc.blocks[span.end_idx].id();
            doc.blocks.drain(span.start_idx..span.end_idx);
            return Ok(Cursor {
                block_id: end_id,
                offset: 0,
            });
        }
        doc.blocks.drain(span.start_idx + 1..=span.end_idx);
        return Ok(Cursor {
            block_id: span.start.block_id,
            offset: 0,
        });
    }

    if !end_has_tail {
        truncate_block_from(&mut doc.blocks[span.start_idx], span.start.offset);
        doc.blocks.drain(span.start_idx + 1..=span.end_idx);
        return Ok(Cursor {
            block_id: span.start.block_id,
            offset: span.start.offset,
        });
    }

    truncate_block_head(&mut doc.blocks[span.end_idx], span.end.offset);
    truncate_block_from(&mut doc.blocks[span.start_idx], span.start.offset);

    if matches!(doc.blocks[span.start_idx], BlockNode::List { .. }) {
        let (left, right) = doc.blocks.split_at_mut(span.end_idx);
        let BlockNode::List {
            items: start_items, ..
        } = &mut left[span.start_idx]
        else {
            unreachable!();
        };
        let mut tail_items: Vec<Vec<InlineNode>> = Vec::new();
        if let BlockNode::List {
            items: end_items, ..
        } = &mut right[0]
        {
            tail_items = std::mem::take(end_items);
        } else if let Some(end_children) = block_children_mut(&mut right[0]) {
            tail_items.push(std::mem::take(end_children));
        }
        if let Some(first_tail) = tail_items.first().cloned() {
            if let Some(last_start) = start_items.last_mut() {
                let mut runs = inlines_to_runs(last_start);
                runs.extend(inlines_to_runs(&first_tail));
                *last_start = runs_to_inlines(&runs);
            } else {
                start_items.push(first_tail);
            }
            start_items.extend(tail_items.into_iter().skip(1));
        }
        doc.blocks.drain(span.start_idx + 1..=span.end_idx);
        return Ok(Cursor {
            block_id: span.start.block_id,
            offset: span.start.offset,
        });
    }

    if matches!(doc.blocks[span.end_idx], BlockNode::List { .. }) {
        let (left, right) = doc.blocks.split_at_mut(span.end_idx);
        let BlockNode::List {
            items: end_items, ..
        } = &mut right[0]
        else {
            unreachable!();
        };
        let first_tail = if end_items.is_empty() {
            Vec::new()
        } else {
            end_items.remove(0)
        };
        if let Some(start_children) = block_children_mut(&mut left[span.start_idx]) {
            let mut runs = inlines_to_runs(start_children);
            runs.extend(inlines_to_runs(&first_tail));
            *start_children = runs_to_inlines(&runs);
        }
        let end_empty = end_items.is_empty();
        if end_empty {
            doc.blocks.drain(span.start_idx + 1..=span.end_idx);
        } else {
            doc.blocks.drain(span.start_idx + 1..span.end_idx);
        }
        return Ok(Cursor {
            block_id: span.start.block_id,
            offset: span.start.offset,
        });
    }

    let tail_runs = block_children_slice(&doc.blocks[span.end_idx])
        .map(inlines_to_runs)
        .unwrap_or_default();
    if let Some(start_children) = block_children_mut(&mut doc.blocks[span.start_idx]) {
        let mut merged_runs = inlines_to_runs(start_children);
        merged_runs.extend(tail_runs);
        *start_children = runs_to_inlines(&merged_runs);
    }
    doc.blocks.drain(span.start_idx + 1..=span.end_idx);

    Ok(Cursor {
        block_id: span.start.block_id,
        offset: span.start.offset,
    })
}

/// Insert single-line plain text into a single block, returning the new flat offset inside the block.
pub(super) fn insert_text_in_block(
    block: &mut BlockNode,
    offset: usize,
    text: &str,
) -> Option<usize> {
    if let BlockNode::List { items, .. } = block {
        let (item_idx, local) = locate_list_item(items, offset)?;
        let runs = inlines_to_runs(&items[item_idx]);
        let plain = flatten_runs(&runs);
        let pos = clamp_char_boundary(&plain, local);
        let style = style_at_offset(&runs, pos);
        let updated = insert_into_runs(&runs, pos, text, style);
        items[item_idx] = runs_to_inlines(&updated);
        return Some(list_flat_offset(items, item_idx, pos + text.len()));
    }

    let children = block_children_mut(block)?;
    let runs = inlines_to_runs(children);
    let plain = flatten_runs(&runs);
    let pos = clamp_char_boundary(&plain, offset);
    let style = style_at_offset(&runs, pos);
    let updated = insert_into_runs(&runs, pos, text, style);
    *children = runs_to_inlines(&updated);
    Some(pos + text.len())
}

/// Insert plain text at `cur`, splitting `\n` into semantic `Paragraph` blocks (or list items).
/// Never applies automatic micro-typography.
pub(super) fn insert_text_in_doc(doc: &mut DocumentAst, cur: Cursor, text: &str) -> Option<Cursor> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let idx = doc.index_of(cur.block_id)?;

    if !normalized.contains('\n') && !matches!(doc.blocks[idx], BlockNode::ThematicBreak { .. }) {
        let new_offset = insert_text_in_block(&mut doc.blocks[idx], cur.offset, &normalized)?;
        return Some(Cursor {
            block_id: cur.block_id,
            offset: new_offset,
        });
    }

    if matches!(doc.blocks[idx], BlockNode::ThematicBreak { .. }) {
        let lines: Vec<&str> = normalized.split('\n').collect();
        let mut new_blocks = Vec::with_capacity(lines.len());
        let mut last_id = cur.block_id;
        let mut last_offset = 0;
        for line in lines {
            let new_id = doc.alloc_id();
            last_id = new_id;
            last_offset = line.len();
            new_blocks.push(BlockNode::Paragraph {
                id: new_id,
                children: vec![InlineNode::Text {
                    text: line.to_string(),
                }],
                visibility: Visibility::All,
            });
        }
        doc.blocks.splice(idx + 1..idx + 1, new_blocks);
        return Some(Cursor {
            block_id: last_id,
            offset: last_offset,
        });
    }

    if let BlockNode::List { items, .. } = &mut doc.blocks[idx] {
        let (item_idx, local) = locate_list_item(items, cur.offset)?;
        if !normalized.contains('\n') {
            let runs = inlines_to_runs(&items[item_idx]);
            let plain = flatten_runs(&runs);
            let pos = clamp_char_boundary(&plain, local);
            let style = style_at_offset(&runs, pos);
            let updated = insert_into_runs(&runs, pos, &normalized, style);
            items[item_idx] = runs_to_inlines(&updated);
            return Some(Cursor {
                block_id: cur.block_id,
                offset: list_flat_offset(items, item_idx, pos + normalized.len()),
            });
        }

        let lines: Vec<&str> = normalized.split('\n').collect();
        let runs = inlines_to_runs(&items[item_idx]);
        let plain = flatten_runs(&runs);
        let pos = clamp_char_boundary(&plain, local);
        let style = style_at_offset(&runs, pos);
        let (mut first_runs, tail_runs) = split_runs_at(&runs, pos);
        if !lines[0].is_empty() {
            first_runs.push(StyledRun {
                text: lines[0].to_string(),
                style,
            });
        }
        items[item_idx] = runs_to_inlines(&first_runs);

        let mut inserted = Vec::with_capacity(lines.len().saturating_sub(1));
        let mut last_local_offset = 0;
        for (i, line) in lines.iter().enumerate().skip(1) {
            let is_last = i + 1 == lines.len();
            if is_last {
                last_local_offset = line.len();
                let mut r = Vec::new();
                if !line.is_empty() {
                    r.push(StyledRun {
                        text: (*line).to_string(),
                        style,
                    });
                }
                r.extend(tail_runs.clone());
                inserted.push(runs_to_inlines(&r));
            } else {
                inserted.push(vec![InlineNode::Text {
                    text: (*line).to_string(),
                }]);
            }
        }
        let last_item_idx = item_idx + inserted.len();
        items.splice(item_idx + 1..item_idx + 1, inserted);
        return Some(Cursor {
            block_id: cur.block_id,
            offset: list_flat_offset(items, last_item_idx, last_local_offset),
        });
    }

    if !normalized.contains('\n') {
        let new_offset = insert_text_in_block(&mut doc.blocks[idx], cur.offset, &normalized)?;
        return Some(Cursor {
            block_id: cur.block_id,
            offset: new_offset,
        });
    }

    let lines: Vec<&str> = normalized.split('\n').collect();
    let block_vis = doc.blocks[idx].visibility();
    let (head_runs, tail_runs, style) = {
        let children = block_children_mut(&mut doc.blocks[idx])?;
        let runs = inlines_to_runs(children);
        let plain = flatten_runs(&runs);
        let pos = clamp_char_boundary(&plain, cur.offset);
        let style = style_at_offset(&runs, pos);
        let (head, tail) = split_runs_at(&runs, pos);
        let mut first_runs = head;
        if !lines[0].is_empty() {
            first_runs.push(StyledRun {
                text: lines[0].to_string(),
                style,
            });
        }
        *children = runs_to_inlines(&first_runs);
        (first_runs, tail, style)
    };
    let _ = head_runs;

    let mut new_blocks = Vec::with_capacity(lines.len().saturating_sub(1));
    let mut last_id = cur.block_id;
    let mut last_offset = 0;

    for (i, line) in lines.iter().enumerate().skip(1) {
        let is_last = i + 1 == lines.len();
        let new_id = doc.alloc_id();
        let children = if is_last {
            last_id = new_id;
            last_offset = line.len();
            let mut runs = Vec::new();
            if !line.is_empty() {
                runs.push(StyledRun {
                    text: (*line).to_string(),
                    style,
                });
            }
            runs.extend(tail_runs.clone());
            runs_to_inlines(&runs)
        } else {
            vec![InlineNode::Text {
                text: (*line).to_string(),
            }]
        };
        new_blocks.push(BlockNode::Paragraph {
            id: new_id,
            children,
            visibility: block_vis,
        });
    }

    doc.blocks.splice(idx + 1..idx + 1, new_blocks);
    Some(Cursor {
        block_id: last_id,
        offset: last_offset,
    })
}

fn insert_edit_group(raw_text: &str, effective_text: &str) -> EditGroup {
    if raw_text.chars().count() == 1 {
        EditGroup::Coalesce {
            kind: TextEditKind::Insert,
            breaks_after: is_coalescing_boundary_text(raw_text)
                || is_coalescing_boundary_text(effective_text),
        }
    } else {
        EditGroup::Isolated
    }
}

pub(super) fn apply_insert_text(editor: &mut EditorState, text: &str) -> CommandOutcome {
    if text.is_empty() {
        return CommandOutcome::NoOp;
    }
    let selection = editor.selection;
    let active_view = editor.active_view;

    if selection.ordered_span(editor.history.current()).is_none()
        && !text.contains('\n')
        && !text.contains('\r')
        && let Some(cur) = selection.focus
        && let Some(idx) = editor.history.current().index_of(cur.block_id)
        && !matches!(
            editor.history.current().blocks[idx],
            BlockNode::ThematicBreak { .. }
        )
    {
        let group = insert_edit_group(text, text);
        if let Some(Some(new_off)) = editor
            .history
            .apply_block_edit(cur.block_id, group, |block| {
                insert_text_in_block(block, cur.offset, text)
            })
        {
            editor.selection = Selection::caret(cur.block_id, new_off);
            return CommandOutcome::Applied;
        }
        return CommandOutcome::NoOp;
    }

    let res = editor.history.apply(|doc| {
        let cur = if let Some(span) = selection.ordered_span(doc) {
            delete_span_in_doc(doc, span, active_view)?
        } else {
            let Some(cur) = selection.focus else {
                return Ok(None);
            };
            cur
        };
        Ok(insert_text_in_doc(doc, cur, text))
    });
    match res {
        Ok(Some(final_cur)) => {
            editor.selection = Selection::caret(final_cur.block_id, final_cur.offset);
            CommandOutcome::Applied
        }
        Ok(None) => CommandOutcome::NoOp,
        Err(rej) => CommandOutcome::Rejected(rej),
    }
}

pub(super) fn apply_insert_text_with_typo(editor: &mut EditorState, text: &str) -> CommandOutcome {
    if text.is_empty() {
        return CommandOutcome::NoOp;
    }
    let has_selection = editor
        .selection
        .ordered_span(editor.history.current())
        .is_some();
    let profile = TypoProfile::from_language_tag(&editor.history.current().language);
    if profile == TypoProfile::None || has_selection {
        return apply_insert_text(editor, text);
    }

    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let Some(block) = editor
        .history
        .current()
        .blocks
        .iter()
        .find(|b| b.id() == cur.block_id)
    else {
        return apply_insert_text(editor, text);
    };

    if let BlockNode::List { items, .. } = block {
        let Some((item_idx, local)) = locate_list_item(items, cur.offset) else {
            return apply_insert_text(editor, text);
        };
        let item_plain = plain_inlines(&items[item_idx]);
        let pos = clamp_char_boundary(&item_plain, local);
        let (erase_bytes, replacement) = apply_micro_typo(profile, &item_plain[..pos], text);
        let erase_local = clamp_char_boundary(&item_plain, pos.saturating_sub(erase_bytes));

        if !replacement.contains('\n') && !replacement.contains('\r') {
            let group = insert_edit_group(text, &replacement);
            let final_off = editor
                .history
                .apply_block_edit(cur.block_id, group, |block| {
                    let BlockNode::List { items, .. } = block else {
                        return None;
                    };
                    if erase_bytes > 0 && erase_local < pos {
                        let runs = inlines_to_runs(&items[item_idx]);
                        let updated = remove_range_from_runs(&runs, erase_local, pos);
                        items[item_idx] = runs_to_inlines(&updated);
                    }
                    let flat_erase = list_flat_offset(items, item_idx, erase_local);
                    insert_text_in_block(block, flat_erase, &replacement)
                });
            return if let Some(Some(new_off)) = final_off {
                editor.selection = Selection::caret(cur.block_id, new_off);
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            };
        }

        let final_cur = editor.history.apply(|doc| {
            let Some(BlockNode::List { items, .. }) = doc.block_mut(cur.block_id) else {
                return None;
            };
            if erase_bytes > 0 && erase_local < pos {
                let runs = inlines_to_runs(&items[item_idx]);
                let updated = remove_range_from_runs(&runs, erase_local, pos);
                items[item_idx] = runs_to_inlines(&updated);
            }
            let flat_erase = list_flat_offset(items, item_idx, erase_local);
            insert_text_in_doc(
                doc,
                Cursor {
                    block_id: cur.block_id,
                    offset: flat_erase,
                },
                &replacement,
            )
        });
        return if let Some(next_cur) = final_cur {
            editor.selection = Selection::caret(next_cur.block_id, next_cur.offset);
            CommandOutcome::Applied
        } else {
            CommandOutcome::NoOp
        };
    }

    let Some(plain) = editor.active_block_text(cur.block_id) else {
        return apply_insert_text(editor, text);
    };
    let pos = clamp_char_boundary(&plain, cur.offset);
    let (erase_bytes, replacement) = apply_micro_typo(profile, &plain[..pos], text);
    let erase_start = clamp_char_boundary(&plain, pos.saturating_sub(erase_bytes));

    if !replacement.contains('\n') && !replacement.contains('\r') {
        let group = insert_edit_group(text, &replacement);
        let final_off = editor
            .history
            .apply_block_edit(cur.block_id, group, |block| {
                if erase_bytes > 0
                    && erase_start < pos
                    && let Some(children) = block_children_mut(block)
                {
                    let runs = inlines_to_runs(children);
                    let updated = remove_range_from_runs(&runs, erase_start, pos);
                    *children = runs_to_inlines(&updated);
                }
                insert_text_in_block(block, erase_start, &replacement)
            });
        return if let Some(Some(new_off)) = final_off {
            editor.selection = Selection::caret(cur.block_id, new_off);
            CommandOutcome::Applied
        } else {
            CommandOutcome::NoOp
        };
    }

    let final_cur = editor.history.apply(|doc| {
        if erase_bytes > 0
            && erase_start < pos
            && let Some(block) = doc.block_mut(cur.block_id)
            && let Some(children) = block_children_mut(block)
        {
            let runs = inlines_to_runs(children);
            let updated = remove_range_from_runs(&runs, erase_start, pos);
            *children = runs_to_inlines(&updated);
        }
        insert_text_in_doc(
            doc,
            Cursor {
                block_id: cur.block_id,
                offset: erase_start,
            },
            &replacement,
        )
    });

    if let Some(next_cur) = final_cur {
        editor.selection = Selection::caret(next_cur.block_id, next_cur.offset);
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

pub(super) fn apply_trigger_autotext(
    editor: &mut EditorState,
    catalog: &AutoTextCatalog,
) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let Some(plain) = editor.active_block_text(cur.block_id) else {
        return CommandOutcome::NoOp;
    };
    let pos = clamp_char_boundary(&plain, cur.offset);
    let before = &plain[..pos];
    let token_start = before
        .rfind(|c: char| c.is_whitespace())
        .map(|i| i + 1)
        .unwrap_or(0);
    let token = &before[token_start..];
    if token.is_empty() {
        return CommandOutcome::NoOp;
    }

    let expanded_id = editor.history.apply(|doc| {
        let mut next_id = || doc.alloc_id();
        let new_blocks = catalog.materialize(token, &mut next_id)?;
        let idx = doc.index_of(cur.block_id)?;
        let remaining_is_empty = token_start == 0 && pos == plain.len();
        let first_id = new_blocks.first().map(|b| b.id());

        if remaining_is_empty {
            doc.blocks.splice(idx..=idx, new_blocks);
        } else {
            if let Some(children) = block_children_mut(&mut doc.blocks[idx]) {
                let runs = inlines_to_runs(children);
                let updated = remove_range_from_runs(&runs, token_start, pos);
                *children = runs_to_inlines(&updated);
            }
            doc.blocks.splice(idx + 1..idx + 1, new_blocks);
        }
        first_id
    });

    if let Some(id) = expanded_id {
        let len = editor
            .history
            .current()
            .index_of(id)
            .map(|idx| block_plain_len(&editor.history.current().blocks[idx]))
            .unwrap_or(0);
        editor.selection = Selection::caret(id, len);
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}
