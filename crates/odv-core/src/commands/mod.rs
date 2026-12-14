use crate::ast::{
    BlockNode, BreakTarget, DocumentAst, InlineNode, ListReveal, NodeId, SlideTransition, ViewMode,
    Visibility,
};
use crate::editor::{
    EditorState, InlineStyle, StyledRun, flatten_runs, inlines_to_runs, insert_into_runs,
    remove_range_from_runs, runs_to_inlines, split_runs_at, style_at_offset,
};
use crate::model::selection::{
    Cursor, Selection, SelectionSpan, block_children_mut, block_children_slice, block_plain_len,
    block_plain_text, clamp_char_boundary, is_focusable_block, list_item_ranges, locate_list_item,
};
use crate::projection::{is_block_visible_in_mode, plain_inlines};
use crate::typo::{AutoTextCatalog, TypoProfile, apply_micro_typo};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandRejection {
    VisibilityConflict {
        source: Visibility,
        target: Visibility,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutcome {
    Applied,
    NoOp,
    Rejected(CommandRejection),
}

#[derive(Debug, Clone)]
pub enum Command {
    // Editing & structure
    InsertText {
        text: String,
    },
    InsertTextWithTypo {
        text: String,
    },
    Backspace,
    DeleteForward,
    SplitBlock,
    InsertPageBreak {
        target: BreakTarget,
    },
    ToggleStrong,
    ToggleEmphasis,
    SetActiveBlockHeading {
        level: Option<u8>,
    },
    ToggleList {
        ordered: bool,
    },
    InsertThematicBreak,
    TriggerAutoText {
        catalog: Arc<AutoTextCatalog>,
    },
    // Mind Map
    ToggleHeadingCollapsed,
    AddMindMapSibling {
        default_title: String,
    },
    AddMindMapChild {
        default_title: String,
    },
    MoveActiveBranch {
        up: bool,
    },
    // History
    Undo,
    Redo,
    // Navigation & selection
    FocusBlock {
        block_id: NodeId,
    },
    SetCursorAt {
        block_id: NodeId,
        offset: usize,
        extend_selection: bool,
    },
    SelectWordAt {
        block_id: NodeId,
        offset: usize,
    },
    MoveLeft {
        extend_selection: bool,
    },
    MoveRight {
        extend_selection: bool,
    },
    MoveWordLeft {
        extend_selection: bool,
    },
    MoveWordRight {
        extend_selection: bool,
    },
    MoveHome {
        extend_selection: bool,
    },
    MoveEnd {
        extend_selection: bool,
    },
    MoveUp {
        mode: ViewMode,
    },
    MoveDown {
        mode: ViewMode,
    },
    SelectAllInBlock,
    SelectAllDocument,
    // Editor options & inspector properties
    ToggleSpellCheck,
    SetViewMode {
        mode: ViewMode,
    },
    SetDocumentTitle {
        title: String,
    },
    SetDocumentAuthor {
        author: String,
    },
    SetDocumentLanguage {
        language: String,
    },
    SetActiveBlockVisibility {
        visibility: Visibility,
    },
    SetActiveHeadingNote {
        note: Option<String>,
    },
    SetActiveBlockPresenterNote {
        note: Option<String>,
    },
    SetSlideTransition {
        transition: SlideTransition,
    },
    SetListReveal {
        reveal: ListReveal,
    },
    InsertBlocks {
        blocks: Vec<BlockNode>,
    },
}

fn check_merge_visibility(target: Visibility, source: Visibility) -> Result<(), CommandRejection> {
    if target != source {
        return Err(CommandRejection::VisibilityConflict { source, target });
    }
    Ok(())
}

fn list_flat_offset(items: &[Vec<InlineNode>], item_idx: usize, local_offset: usize) -> usize {
    let mut off = 0usize;
    for item in items.iter().take(item_idx) {
        off += plain_inlines(item).len() + 1;
    }
    off + local_offset
}

fn delete_range_in_list_items(items: &mut Vec<Vec<InlineNode>>, start: usize, end: usize) -> usize {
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

fn truncate_block_from(block: &mut BlockNode, offset: usize) {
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

fn truncate_block_head(block: &mut BlockNode, offset: usize) {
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
fn delete_span_in_doc(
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

/// Insert plain text at `cur`, splitting `\n` into semantic `Paragraph` blocks (or list items).
/// Never applies automatic micro-typography.
fn insert_text_in_doc(doc: &mut DocumentAst, cur: Cursor, text: &str) -> Option<Cursor> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let idx = doc.index_of(cur.block_id)?;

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
        let children = block_children_mut(&mut doc.blocks[idx])?;
        let runs = inlines_to_runs(children);
        let plain = flatten_runs(&runs);
        let pos = clamp_char_boundary(&plain, cur.offset);
        let style = style_at_offset(&runs, pos);
        let updated = insert_into_runs(&runs, pos, &normalized, style);
        *children = runs_to_inlines(&updated);
        return Some(Cursor {
            block_id: cur.block_id,
            offset: pos + normalized.len(),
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

pub(crate) fn apply_command(editor: &mut EditorState, command: Command) -> CommandOutcome {
    match command {
        Command::InsertText { text } => apply_insert_text(editor, &text),
        Command::InsertTextWithTypo { text } => apply_insert_text_with_typo(editor, &text),
        Command::Backspace => apply_backspace(editor),
        Command::DeleteForward => apply_delete_forward(editor),
        Command::SplitBlock => apply_split_block(editor),
        Command::InsertPageBreak { target } => apply_insert_page_break(editor, target),
        Command::ToggleStrong => apply_toggle_style(editor, |s| &mut s.bold),
        Command::ToggleEmphasis => apply_toggle_style(editor, |s| &mut s.italic),
        Command::SetActiveBlockHeading { level } => apply_set_heading(editor, level),
        Command::ToggleList { ordered } => apply_toggle_list(editor, ordered),
        Command::InsertThematicBreak => apply_insert_thematic_break(editor),
        Command::TriggerAutoText { catalog } => apply_trigger_autotext(editor, &catalog),
        Command::ToggleHeadingCollapsed => apply_toggle_heading_collapsed(editor),
        Command::AddMindMapSibling { default_title } => {
            apply_add_mindmap_relative(editor, &default_title, 0)
        }
        Command::AddMindMapChild { default_title } => {
            apply_add_mindmap_relative(editor, &default_title, 1)
        }
        Command::MoveActiveBranch { up } => apply_move_active_branch(editor, up),
        Command::Undo => {
            if editor.history.undo() {
                editor.selection.collapse_to_focus();
                editor.selection.clamp(editor.history.current());
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::Redo => {
            if editor.history.redo() {
                editor.selection.collapse_to_focus();
                editor.selection.clamp(editor.history.current());
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::FocusBlock { block_id } => {
            if let Some(block) = editor
                .history
                .current()
                .blocks
                .iter()
                .find(|b| b.id() == block_id)
            {
                let len = block_plain_len(block);
                editor.selection = Selection::caret(block_id, len);
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SetCursorAt {
            block_id,
            offset,
            extend_selection,
        } => {
            let doc = editor.history.current();
            let Some(idx) = doc.index_of(block_id) else {
                return CommandOutcome::NoOp;
            };
            let clamped = if let Some(text) = block_plain_text(&doc.blocks[idx]) {
                clamp_char_boundary(&text, offset)
            } else if is_focusable_block(&doc.blocks[idx]) {
                0
            } else {
                return CommandOutcome::NoOp;
            };
            let anchor = if extend_selection {
                editor.selection.anchor.or(editor.selection.focus)
            } else {
                None
            };
            editor.selection = Selection {
                anchor,
                focus: Some(Cursor {
                    block_id,
                    offset: clamped,
                }),
            };
            CommandOutcome::Applied
        }
        Command::SelectWordAt { block_id, offset } => {
            apply_select_word_at(editor, block_id, offset)
        }
        Command::MoveLeft { extend_selection } => apply_move_left(editor, extend_selection),
        Command::MoveRight { extend_selection } => apply_move_right(editor, extend_selection),
        Command::MoveWordLeft { extend_selection } => {
            apply_move_word_left(editor, extend_selection)
        }
        Command::MoveWordRight { extend_selection } => {
            apply_move_word_right(editor, extend_selection)
        }
        Command::MoveHome { extend_selection } => apply_move_home(editor, extend_selection),
        Command::MoveEnd { extend_selection } => apply_move_end(editor, extend_selection),
        Command::MoveUp { mode } => apply_move_vertical(editor, mode, true),
        Command::MoveDown { mode } => apply_move_vertical(editor, mode, false),
        Command::SelectAllInBlock => {
            let Some(cur) = editor.selection.focus else {
                return CommandOutcome::NoOp;
            };
            if let Some(sel) =
                Selection::select_all_in_block(editor.history.current(), cur.block_id)
            {
                editor.selection = sel;
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SelectAllDocument => {
            if let Some(sel) =
                Selection::select_all_in_view(editor.history.current(), editor.active_view)
            {
                editor.selection = sel;
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::ToggleSpellCheck => {
            editor.spell_enabled = !editor.spell_enabled;
            CommandOutcome::Applied
        }
        Command::SetViewMode { mode } => {
            editor.active_view = mode;
            CommandOutcome::Applied
        }
        Command::SetDocumentTitle { title } => {
            if editor.history.current().title == title {
                return CommandOutcome::NoOp;
            }
            let applied = editor.history.apply(|doc| {
                doc.title = title;
                Some(())
            });
            if applied.is_some() {
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SetDocumentAuthor { author } => {
            if editor.history.current().author == author {
                return CommandOutcome::NoOp;
            }
            let applied = editor.history.apply(|doc| {
                doc.author = author;
                Some(())
            });
            if applied.is_some() {
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SetDocumentLanguage { language } => {
            if editor.history.current().language == language {
                return CommandOutcome::NoOp;
            }
            let applied = editor.history.apply(|doc| {
                doc.language = language;
                Some(())
            });
            if applied.is_some() {
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SetActiveBlockVisibility { visibility } => {
            let Some(cur) = editor.selection.focus else {
                return CommandOutcome::NoOp;
            };
            let current_vis = editor
                .history
                .current()
                .blocks
                .iter()
                .find(|b| b.id() == cur.block_id)
                .map(BlockNode::visibility);
            if current_vis == Some(visibility) {
                return CommandOutcome::NoOp;
            }
            let applied = editor.history.apply(|doc| {
                let block = doc.block_mut(cur.block_id)?;
                block.set_visibility(visibility).then_some(())
            });
            if applied.is_some() {
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SetActiveHeadingNote { note } => {
            let Some(cur) = editor.selection.focus else {
                return CommandOutcome::NoOp;
            };
            let normalized = note.and_then(|s| (!s.trim().is_empty()).then_some(s));
            let applied = editor.history.apply(|doc| {
                let Some(BlockNode::Heading { note: slot, .. }) = doc.block_mut(cur.block_id)
                else {
                    return None;
                };
                if *slot == normalized {
                    return None;
                }
                *slot = normalized;
                Some(())
            });
            if applied.is_some() {
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SetActiveBlockPresenterNote { note } => {
            let Some(cur) = editor.selection.focus else {
                return CommandOutcome::NoOp;
            };
            let applied = editor
                .history
                .apply(|doc| doc.set_presenter_note(cur.block_id, note).then_some(()));
            if applied.is_some() {
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SetSlideTransition { transition } => {
            if editor.history.current().presentation.transition == transition {
                return CommandOutcome::NoOp;
            }
            let applied = editor.history.apply(|doc| {
                doc.presentation.transition = transition;
                Some(())
            });
            if applied.is_some() {
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::SetListReveal { reveal } => {
            if editor.history.current().presentation.list_reveal == reveal {
                return CommandOutcome::NoOp;
            }
            let applied = editor.history.apply(|doc| {
                doc.presentation.list_reveal = reveal;
                Some(())
            });
            if applied.is_some() {
                CommandOutcome::Applied
            } else {
                CommandOutcome::NoOp
            }
        }
        Command::InsertBlocks { blocks } => apply_insert_blocks(editor, blocks),
    }
}

fn apply_insert_text(editor: &mut EditorState, text: &str) -> CommandOutcome {
    if text.is_empty() {
        return CommandOutcome::NoOp;
    }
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

fn apply_insert_text_with_typo(editor: &mut EditorState, text: &str) -> CommandOutcome {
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

fn apply_backspace(editor: &mut EditorState) -> CommandOutcome {
    let selection = editor.selection;
    let active_view = editor.active_view;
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

fn apply_delete_forward(editor: &mut EditorState) -> CommandOutcome {
    let selection = editor.selection;
    let active_view = editor.active_view;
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

fn apply_split_block(editor: &mut EditorState) -> CommandOutcome {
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

fn apply_insert_page_break(editor: &mut EditorState, target: BreakTarget) -> CommandOutcome {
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

fn apply_toggle_style<F>(editor: &mut EditorState, field: F) -> CommandOutcome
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

fn apply_toggle_list(editor: &mut EditorState, ordered: bool) -> CommandOutcome {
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

fn apply_insert_blocks(editor: &mut EditorState, blocks: Vec<BlockNode>) -> CommandOutcome {
    if blocks.is_empty() {
        return CommandOutcome::NoOp;
    }
    let anchor_id = editor.selection.focus.map(|c| c.block_id);
    let first_id = editor.history.apply(|doc| {
        let insert_idx = anchor_id
            .and_then(|id| doc.index_of(id))
            .map(|i| i + 1)
            .unwrap_or(doc.blocks.len());
        let mut first_inserted = None;
        let mut allocated = Vec::with_capacity(blocks.len());
        for mut blk in blocks {
            let new_id = doc.alloc_id();
            if first_inserted.is_none() {
                first_inserted = Some(new_id);
            }
            match &mut blk {
                BlockNode::Heading { id, .. }
                | BlockNode::Paragraph { id, .. }
                | BlockNode::Blockquote { id, .. }
                | BlockNode::List { id, .. }
                | BlockNode::Aside { id, .. }
                | BlockNode::Media { id, .. }
                | BlockNode::Calc { id, .. }
                | BlockNode::Table { id, .. }
                | BlockNode::StructuredList { id, .. }
                | BlockNode::PageBreak { id, .. }
                | BlockNode::ThematicBreak { id } => *id = new_id,
            }
            allocated.push(blk);
        }
        doc.blocks.splice(insert_idx..insert_idx, allocated);
        first_inserted
    });
    if let Some(id) = first_id {
        editor.selection = Selection::caret(id, 0);
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

fn apply_insert_thematic_break(editor: &mut EditorState) -> CommandOutcome {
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

fn apply_set_heading(editor: &mut EditorState, level: Option<u8>) -> CommandOutcome {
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

fn apply_trigger_autotext(editor: &mut EditorState, catalog: &AutoTextCatalog) -> CommandOutcome {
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

fn apply_toggle_heading_collapsed(editor: &mut EditorState) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let ok = editor.history.apply(|doc| {
        if let Some(BlockNode::Heading { collapsed, .. }) = doc.block_mut(cur.block_id) {
            *collapsed = !*collapsed;
            true
        } else {
            false
        }
    });
    if ok {
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

fn apply_add_mindmap_relative(
    editor: &mut EditorState,
    default_title: &str,
    level_delta: u8,
) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let new_id = editor.history.apply(|doc| {
        let item = doc
            .mindmap_outline()
            .into_iter()
            .find(|it| it.id == cur.block_id)?;
        let new_level = (item.level + level_delta).clamp(1, 5);
        let insert_at = if level_delta == 0 {
            item.end_index_exclusive
        } else {
            (item.start_index + 1).min(doc.blocks.len())
        };
        let id = doc.alloc_id();
        doc.blocks.insert(
            insert_at,
            BlockNode::Heading {
                id,
                level: new_level,
                children: vec![InlineNode::Text {
                    text: default_title.to_string(),
                }],
                note: None,
                collapsed: false,
                status: None,
                visibility: Visibility::All,
            },
        );
        Some(id)
    });
    if let Some(id) = new_id {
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

fn apply_move_active_branch(editor: &mut EditorState, up: bool) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let ok = editor.history.apply(|doc| {
        let outline = doc.mindmap_outline();
        let Some(pos) = outline.iter().position(|it| it.id == cur.block_id) else {
            return false;
        };
        let current = &outline[pos];
        if up {
            let Some(prev_sibling) = outline[..pos].iter().rfind(|it| it.level == current.level)
            else {
                return false;
            };
            doc.move_branch(cur.block_id, prev_sibling.start_index)
        } else {
            let Some(next_sibling) = outline[pos + 1..]
                .iter()
                .find(|it| it.level == current.level)
            else {
                return false;
            };
            doc.move_branch(cur.block_id, next_sibling.end_index_exclusive)
        }
    });
    if ok {
        CommandOutcome::Applied
    } else {
        CommandOutcome::NoOp
    }
}

fn apply_select_word_at(
    editor: &mut EditorState,
    block_id: NodeId,
    offset: usize,
) -> CommandOutcome {
    let Some(text) = editor.active_block_text(block_id) else {
        return CommandOutcome::NoOp;
    };
    if text.is_empty() {
        editor.selection = Selection::caret(block_id, 0);
        return CommandOutcome::Applied;
    }
    let pos = clamp_char_boundary(&text, offset).min(text.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '-' || c == '\'' || c == '’';

    let mut start = pos;
    while let Some((prev_idx, ch)) = text[..start].char_indices().next_back() {
        if !is_word(ch) {
            break;
        }
        start = prev_idx;
    }
    let mut end = pos;
    while let Some(ch) = text[end..].chars().next() {
        if !is_word(ch) {
            break;
        }
        end += ch.len_utf8();
    }
    editor.selection = Selection::range(
        Cursor {
            block_id,
            offset: start,
        },
        Cursor {
            block_id,
            offset: end,
        },
    );
    CommandOutcome::Applied
}

fn apply_move_left(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
    if !extend_selection && let Some(span) = editor.selection.ordered_span(editor.history.current())
    {
        editor.selection = Selection::caret(span.start.block_id, span.start.offset);
        return CommandOutcome::Applied;
    }
    let Some(mut cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let Some(text) = editor.active_block_text(cur.block_id) else {
        return CommandOutcome::NoOp;
    };
    if extend_selection && editor.selection.anchor.is_none() {
        editor.selection.anchor = Some(cur);
    } else if !extend_selection {
        editor.selection.collapse_to_focus();
    }
    if cur.offset > 0 {
        let prev = text[..cur.offset]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0);
        cur.offset = prev;
        editor.selection.focus = Some(cur);
    }
    CommandOutcome::Applied
}

fn apply_move_right(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
    if !extend_selection && let Some(span) = editor.selection.ordered_span(editor.history.current())
    {
        editor.selection = Selection::caret(span.end.block_id, span.end.offset);
        return CommandOutcome::Applied;
    }
    let Some(mut cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let Some(text) = editor.active_block_text(cur.block_id) else {
        return CommandOutcome::NoOp;
    };
    if extend_selection && editor.selection.anchor.is_none() {
        editor.selection.anchor = Some(cur);
    } else if !extend_selection {
        editor.selection.collapse_to_focus();
    }
    if cur.offset < text.len() {
        let next = text[cur.offset..]
            .char_indices()
            .nth(1)
            .map(|(i, _)| cur.offset + i)
            .unwrap_or(text.len());
        cur.offset = next;
        editor.selection.focus = Some(cur);
    }
    CommandOutcome::Applied
}

fn apply_move_word_left(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
    let Some(mut cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let Some(text) = editor.active_block_text(cur.block_id) else {
        return CommandOutcome::NoOp;
    };
    if extend_selection && editor.selection.anchor.is_none() {
        editor.selection.anchor = Some(cur);
    } else if !extend_selection {
        editor.selection.collapse_to_focus();
    }
    let mut pos = clamp_char_boundary(&text, cur.offset);
    while let Some((prev_idx, ch)) = text[..pos].char_indices().next_back() {
        if !ch.is_whitespace() {
            break;
        }
        pos = prev_idx;
    }
    while let Some((prev_idx, ch)) = text[..pos].char_indices().next_back() {
        if ch.is_whitespace() {
            break;
        }
        pos = prev_idx;
    }
    cur.offset = pos;
    editor.selection.focus = Some(cur);
    CommandOutcome::Applied
}

fn apply_move_word_right(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
    let Some(mut cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let Some(text) = editor.active_block_text(cur.block_id) else {
        return CommandOutcome::NoOp;
    };
    if extend_selection && editor.selection.anchor.is_none() {
        editor.selection.anchor = Some(cur);
    } else if !extend_selection {
        editor.selection.collapse_to_focus();
    }
    let mut pos = clamp_char_boundary(&text, cur.offset);
    while let Some(ch) = text[pos..].chars().next() {
        if ch.is_whitespace() {
            break;
        }
        pos += ch.len_utf8();
    }
    while let Some(ch) = text[pos..].chars().next() {
        if !ch.is_whitespace() {
            break;
        }
        pos += ch.len_utf8();
    }
    cur.offset = pos;
    editor.selection.focus = Some(cur);
    CommandOutcome::Applied
}

fn apply_move_home(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
    let Some(mut cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    if extend_selection && editor.selection.anchor.is_none() {
        editor.selection.anchor = Some(cur);
    } else if !extend_selection {
        editor.selection.collapse_to_focus();
    }
    cur.offset = 0;
    editor.selection.focus = Some(cur);
    CommandOutcome::Applied
}

fn apply_move_end(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
    let Some(mut cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let Some(text) = editor.active_block_text(cur.block_id) else {
        return CommandOutcome::NoOp;
    };
    if extend_selection && editor.selection.anchor.is_none() {
        editor.selection.anchor = Some(cur);
    } else if !extend_selection {
        editor.selection.collapse_to_focus();
    }
    cur.offset = text.len();
    editor.selection.focus = Some(cur);
    CommandOutcome::Applied
}

fn apply_move_vertical(editor: &mut EditorState, mode: ViewMode, up: bool) -> CommandOutcome {
    let Some(cur) = editor.selection.focus else {
        return CommandOutcome::NoOp;
    };
    let visible = editor.visible_block_ids(mode);
    let Some(pos) = visible.iter().position(|&id| id == cur.block_id) else {
        return CommandOutcome::NoOp;
    };
    let target_id = if up {
        if pos > 0 {
            Some(visible[pos - 1])
        } else {
            None
        }
    } else if pos + 1 < visible.len() {
        Some(visible[pos + 1])
    } else {
        None
    };
    if let Some(id) = target_id {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{ScreenRatio, export_standalone_html};

    #[test]
    fn contract_ctrl_a_delete_and_typing_single_undo() {
        let mut doc = DocumentAst::new("Ctrl+A Contract", "fr");
        let h_id = doc.push_heading(1, "Titre principal", None);
        doc.push_paragraph("Premier paragraphe", Visibility::All);
        let last_id = doc.push_paragraph("Dernier paragraphe", Visibility::All);
        let original_doc = doc.clone();

        let mut editor = EditorState::new(doc);

        // Ctrl+A produces an ordinary selection from start of first block to end of last block
        assert_eq!(
            editor.apply(Command::SelectAllDocument),
            CommandOutcome::Applied
        );
        assert_eq!(
            editor.selection.anchor,
            Some(Cursor {
                block_id: h_id,
                offset: 0
            })
        );
        assert_eq!(
            editor.selection.focus,
            Some(Cursor {
                block_id: last_id,
                offset: "Dernier paragraphe".len()
            })
        );

        // Backspace deletes all content in a single Undo step
        assert_eq!(editor.apply(Command::Backspace), CommandOutcome::Applied);
        assert_eq!(editor.document().blocks.len(), 1);
        assert_eq!(editor.active_block_plain_text().as_deref(), Some(""));

        assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
        assert_eq!(editor.document(), &original_doc);
        assert!(!editor.history.can_undo());

        // DeleteForward after Ctrl+A also works in a single Undo step
        assert_eq!(
            editor.apply(Command::SelectAllDocument),
            CommandOutcome::Applied
        );
        assert_eq!(
            editor.apply(Command::DeleteForward),
            CommandOutcome::Applied
        );
        assert_eq!(editor.document().blocks.len(), 1);
        assert_eq!(editor.active_block_plain_text().as_deref(), Some(""));
        assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
        assert_eq!(editor.document(), &original_doc);
        assert!(!editor.history.can_undo());

        // Typing after Ctrl+A replaces the whole document in 1 single Undo step
        assert_eq!(
            editor.apply(Command::SelectAllDocument),
            CommandOutcome::Applied
        );
        assert_eq!(
            editor.apply(Command::InsertTextWithTypo { text: "X".into() }),
            CommandOutcome::Applied
        );
        assert_eq!(editor.document().blocks.len(), 1);
        assert_eq!(editor.active_block_plain_text().as_deref(), Some("X"));

        assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
        assert_eq!(editor.document(), &original_doc);
        assert!(!editor.history.can_undo());

        // ToggleStrong after Ctrl+A applies to all blocks in 1 Undo step
        assert_eq!(
            editor.apply(Command::SelectAllDocument),
            CommandOutcome::Applied
        );
        assert_eq!(editor.apply(Command::ToggleStrong), CommandOutcome::Applied);
        for block in &editor.document().blocks {
            let children = block_children_slice(block).unwrap();
            assert!(matches!(children.first(), Some(InlineNode::Strong { .. })));
        }
        assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
        assert_eq!(editor.document(), &original_doc);
    }

    #[test]
    fn contract_gdpr_visibility_blocks_merge_and_preserves_purge() {
        let mut doc = DocumentAst::new("GDPR Merge Contract", "fr");
        let p_all = doc.push_paragraph("Public text", Visibility::All);
        let p_secret = doc.push_paragraph("Secret GDPR data", Visibility::OnlyPrint);
        let original_doc = doc.clone();

        let mut editor = EditorState::new(doc);

        // Cross-block selection from middle of All to middle of OnlyPrint
        editor.apply(Command::SetCursorAt {
            block_id: p_all,
            offset: 6,
            extend_selection: false,
        });
        editor.apply(Command::SetCursorAt {
            block_id: p_secret,
            offset: 6,
            extend_selection: true,
        });

        let expected_rejection = CommandOutcome::Rejected(CommandRejection::VisibilityConflict {
            source: Visibility::OnlyPrint,
            target: Visibility::All,
        });

        assert_eq!(editor.apply(Command::Backspace), expected_rejection);
        assert_eq!(editor.document(), &original_doc);
        assert!(!editor.history.can_undo());

        assert_eq!(
            editor.apply(Command::InsertText {
                text: "override".into()
            }),
            expected_rejection
        );
        assert_eq!(editor.document(), &original_doc);
        assert!(!editor.history.can_undo());

        // Backspace at offset 0 of OnlyPrint block must also be rejected
        editor.apply(Command::SetCursorAt {
            block_id: p_secret,
            offset: 0,
            extend_selection: false,
        });
        assert_eq!(editor.apply(Command::Backspace), expected_rejection);
        assert_eq!(editor.document(), &original_doc);

        // DeleteForward at end of All block must also be rejected
        editor.apply(Command::SetCursorAt {
            block_id: p_all,
            offset: "Public text".len(),
            extend_selection: false,
        });
        assert_eq!(editor.apply(Command::DeleteForward), expected_rejection);
        assert_eq!(editor.document(), &original_doc);

        // SplitBlock inside OnlyPrint preserves OnlyPrint visibility on the new block
        editor.apply(Command::SetCursorAt {
            block_id: p_secret,
            offset: 6,
            extend_selection: false,
        });
        assert_eq!(editor.apply(Command::SplitBlock), CommandOutcome::Applied);
        assert_eq!(editor.document().blocks.len(), 3);
        assert_eq!(
            editor.document().blocks[1].visibility(),
            Visibility::OnlyPrint
        );
        assert_eq!(
            editor.document().blocks[2].visibility(),
            Visibility::OnlyPrint
        );

        let standalone = export_standalone_html(editor.document(), ScreenRatio::Desktop16x9);
        assert!(!standalone.contains("Secret"));
        assert!(!standalone.contains("GDPR data"));
    }

    #[test]
    fn contract_multiline_paste_splits_paragraphs_without_micro_typo() {
        let mut doc = DocumentAst::new("Paste Contract", "fr");
        let p_id = doc.push_paragraph("Début Fin", Visibility::All);
        let original_doc = doc.clone();

        let mut editor = EditorState::new(doc);
        editor.apply(Command::SetCursorAt {
            block_id: p_id,
            offset: "Début ".len(),
            extend_selection: false,
        });

        assert_eq!(
            editor.apply(Command::InsertText {
                text: "Ligne --help \"brut\" !\r\nDeuxième : ?\nTroisième".into(),
            }),
            CommandOutcome::Applied
        );

        assert_eq!(editor.document().blocks.len(), 3);
        assert_eq!(
            block_plain_text(&editor.document().blocks[0]).as_deref(),
            Some("Début Ligne --help \"brut\" !")
        );
        assert_eq!(
            block_plain_text(&editor.document().blocks[1]).as_deref(),
            Some("Deuxième : ?")
        );
        assert_eq!(
            block_plain_text(&editor.document().blocks[2]).as_deref(),
            Some("TroisièmeFin")
        );

        for block in &editor.document().blocks {
            assert!(matches!(block, BlockNode::Paragraph { .. }));
            let plain = block_plain_text(block).unwrap();
            assert!(!plain.contains('\n'));
            assert!(!plain.contains('\r'));
            assert!(!plain.contains('\u{00A0}'));
            assert!(!plain.contains('—'));
            assert!(!plain.contains('«'));
        }

        // Single Undo restores the entire initial state
        assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
        assert_eq!(editor.document(), &original_doc);
        assert!(!editor.history.can_undo());

        // Multiline paste inside OnlyPrint propagates OnlyPrint to created paragraphs
        let mut gdpr_doc = DocumentAst::new("GDPR Paste", "fr");
        let gdpr_id = gdpr_doc.push_paragraph("Confidentiel ", Visibility::OnlyPrint);
        let mut gdpr_editor = EditorState::new(gdpr_doc);
        gdpr_editor.apply(Command::FocusBlock { block_id: gdpr_id });
        assert_eq!(
            gdpr_editor.apply(Command::InsertText {
                text: "L1\nL2".into(),
            }),
            CommandOutcome::Applied
        );
        assert_eq!(gdpr_editor.document().blocks.len(), 2);
        assert_eq!(
            gdpr_editor.document().blocks[0].visibility(),
            Visibility::OnlyPrint
        );
        assert_eq!(
            gdpr_editor.document().blocks[1].visibility(),
            Visibility::OnlyPrint
        );
    }

    #[test]
    fn contract_list_editing_split_merge_style_toggle_and_undo() {
        let mut doc = DocumentAst::new("List Contract", "fr");
        let p_id = doc.push_paragraph("Premier", Visibility::All);
        let mut editor = EditorState::new(doc);
        editor.focus_block(p_id);

        // Convert Paragraph -> unordered List
        editor.toggle_list(false);
        assert!(matches!(
            editor.document().blocks[0],
            BlockNode::List { ordered: false, .. }
        ));

        // Typing & French micro-typo inside List item
        editor.insert_text_with_typo(" ");
        editor.insert_text_with_typo("!");
        assert_eq!(
            editor.active_block_plain_text().as_deref(),
            Some("Premier\u{00A0}!")
        );

        // Split item with Enter -> 2 items in same List
        editor.split_block();
        editor.insert_text("Deuxième");
        if let BlockNode::List { items, .. } = &editor.document().blocks[0] {
            assert_eq!(items.len(), 2);
        } else {
            panic!("Expected List");
        }

        // Toggle ordered list
        editor.toggle_list(true);
        assert!(matches!(
            editor.document().blocks[0],
            BlockNode::List { ordered: true, .. }
        ));

        // Cross-item selection + ToggleStrong
        editor.select_all_in_block();
        editor.toggle_strong();
        if let BlockNode::List { items, .. } = &editor.document().blocks[0] {
            assert!(matches!(items[0].first(), Some(InlineNode::Strong { .. })));
            assert!(matches!(items[1].first(), Some(InlineNode::Strong { .. })));
        }

        // Backspace at start of second item merges items back into one
        let item2_start = editor
            .active_block_plain_text()
            .unwrap()
            .find('\n')
            .unwrap()
            + 1;
        editor.set_cursor_at(p_id, item2_start, false);
        editor.backspace();
        if let BlockNode::List { items, .. } = &editor.document().blocks[0] {
            assert_eq!(items.len(), 1);
        }

        // Double Enter at end of empty last item exits list to a new Paragraph
        editor.move_end(false);
        editor.split_block();
        editor.split_block();
        assert_eq!(editor.document().blocks.len(), 2);
        assert!(matches!(
            editor.document().blocks[1],
            BlockNode::Paragraph { .. }
        ));

        // Undo exits list back
        assert!(editor.undo());
        assert_eq!(editor.document().blocks.len(), 1);

        // ToggleList off converts List back to Paragraph(s)
        editor.focus_block(p_id);
        editor.toggle_list(true);
        assert!(matches!(
            editor.document().blocks[0],
            BlockNode::Paragraph { .. }
        ));
    }

    #[test]
    fn contract_thematic_break_insert_focus_edit_and_delete() {
        let mut doc = DocumentAst::new("HR Contract", "fr");
        let p1 = doc.push_paragraph("Avant", Visibility::All);
        let p2 = doc.push_paragraph("Après", Visibility::All);
        let mut editor = EditorState::new(doc);
        editor.focus_block(p1);

        let hr_id = editor.insert_thematic_break().expect("must insert HR");
        assert_eq!(editor.document().blocks.len(), 3);
        assert!(matches!(
            editor.document().blocks[1],
            BlockNode::ThematicBreak { id } if id == hr_id
        ));

        // Navigation skips into ThematicBreak
        editor.focus_block(p1);
        editor.move_down(ViewMode::Document);
        assert_eq!(editor.cursor().map(|c| c.block_id), Some(hr_id));
        editor.move_down(ViewMode::Document);
        assert_eq!(editor.cursor().map(|c| c.block_id), Some(p2));

        // Backspace at offset 0 of p2 deletes preceding ThematicBreak
        editor.move_home(false);
        editor.backspace();
        assert_eq!(editor.document().blocks.len(), 2);
        assert_eq!(editor.cursor().map(|c| c.block_id), Some(p2));

        // Undo restores ThematicBreak, then Backspace directly on ThematicBreak deletes it
        assert!(editor.undo());
        assert_eq!(editor.document().blocks.len(), 3);
        editor.focus_block(hr_id);
        editor.backspace();
        assert_eq!(editor.document().blocks.len(), 2);

        // Undo, then Enter on ThematicBreak inserts Paragraph after it
        assert!(editor.undo());
        editor.focus_block(hr_id);
        editor.split_block();
        assert_eq!(editor.document().blocks.len(), 4);
        assert!(matches!(
            editor.document().blocks[2],
            BlockNode::Paragraph { .. }
        ));
    }

    #[test]
    fn contract_ctrl_a_and_multiblock_selection_preserve_hidden_blocks() {
        // 1) Document view: OnlyMindMap & OnlyWeb blocks must never be selected or deleted by Ctrl+A
        let mut doc = DocumentAst::new("Hidden Safety", "fr");
        let h_id = doc.push_heading(1, "Visible", None);
        let mm_id = doc.push_heading_with_visibility(
            2,
            "CARTE_MENTALE_SECRETE",
            None,
            Visibility::OnlyMindMap,
        );
        let web_id = doc.push_paragraph("WEB_UNIQUEMENT", Visibility::OnlyWeb);
        let p_id = doc.push_paragraph("Corps visible", Visibility::All);
        let mm_end_id =
            doc.push_heading_with_visibility(2, "FIN_CARTE_MENTALE", None, Visibility::OnlyMindMap);

        let mut editor = EditorState::new(doc.clone());
        editor.set_view_mode(ViewMode::Document);
        editor.select_all_doc();

        let copied = editor.copy_text().unwrap_or_default();
        assert!(copied.contains("Visible"));
        assert!(copied.contains("Corps visible"));
        assert!(!copied.contains("CARTE_MENTALE_SECRETE"));
        assert!(!copied.contains("WEB_UNIQUEMENT"));
        assert!(!copied.contains("FIN_CARTE_MENTALE"));

        // Backspace after Ctrl+A in Document view deletes visible content but preserves hidden blocks
        assert_eq!(editor.apply(Command::Backspace), CommandOutcome::Applied);
        assert!(editor.document().index_of(mm_id).is_some());
        assert!(editor.document().index_of(web_id).is_some());
        assert!(editor.document().index_of(mm_end_id).is_some());

        // Single Undo restores exact initial document
        assert!(editor.undo());
        assert_eq!(editor.document(), &doc);

        // Adjacent Backspace/DeleteForward must not merge or delete hidden neighbor
        editor.set_cursor_at(p_id, 0, false);
        assert_eq!(editor.apply(Command::Backspace), CommandOutcome::NoOp);
        editor.set_cursor_at(h_id, "Visible".len(), false);
        assert_eq!(editor.apply(Command::DeleteForward), CommandOutcome::NoOp);
        assert_eq!(editor.document(), &doc);

        // 2) MindMap view: Ctrl+A must preserve hidden explanatory paragraphs
        let mut mm_doc = DocumentAst::new("MM Safety", "fr");
        mm_doc.push_heading(1, "Noeud 1", None);
        let exp_id = mm_doc.push_paragraph("Explication longue préservée", Visibility::All);
        mm_doc.push_heading(2, "Noeud 2", None);
        let mut mm_editor = EditorState::new(mm_doc.clone());
        mm_editor.set_view_mode(ViewMode::MindMap);
        mm_editor.select_all_doc();

        let mm_copied = mm_editor.copy_text().unwrap_or_default();
        assert!(mm_copied.contains("Noeud 1"));
        assert!(mm_copied.contains("Noeud 2"));
        assert!(!mm_copied.contains("Explication longue préservée"));

        assert_eq!(mm_editor.apply(Command::Backspace), CommandOutcome::Applied);
        assert!(mm_editor.document().index_of(exp_id).is_some());
        assert!(mm_editor.undo());
        assert_eq!(mm_editor.document(), &mm_doc);
    }

    #[test]
    fn contract_inspector_metadata_visibility_and_notes_roundtrip_and_undo() {
        use crate::format::OdvPackage;
        use crate::presentation::ScreenRatio;
        use crate::projection::presentation::{build_slides, export_standalone_html};

        let mut doc = DocumentAst::new("Initial Title", "en");
        let h1 = doc.push_heading(1, "Public Heading", None);
        let p_secret = doc.push_paragraph("Confidential internal block", Visibility::All);
        let mut editor = EditorState::new(doc);

        assert_eq!(
            editor.apply(Command::SetDocumentTitle {
                title: "Updated Title".into(),
            }),
            CommandOutcome::Applied
        );
        assert_eq!(
            editor.apply(Command::SetDocumentAuthor {
                author: "Ada Lovelace".into(),
            }),
            CommandOutcome::Applied
        );
        assert_eq!(
            editor.apply(Command::SetDocumentLanguage {
                language: "fr".into(),
            }),
            CommandOutcome::Applied
        );

        editor.focus_block(h1);
        assert_eq!(
            editor.apply(Command::SetActiveHeadingNote {
                note: Some("MindMap branch note".into()),
            }),
            CommandOutcome::Applied
        );
        assert_eq!(
            editor.apply(Command::SetActiveBlockPresenterNote {
                note: Some("SECRET_PRESENTER_SPEECH".into()),
            }),
            CommandOutcome::Applied
        );

        editor.focus_block(p_secret);
        assert_eq!(
            editor.apply(Command::SetActiveBlockVisibility {
                visibility: Visibility::OnlyPrint,
            }),
            CommandOutcome::Applied
        );

        assert!(editor.is_dirty());
        assert_eq!(editor.document().title, "Updated Title");
        assert_eq!(editor.document().author, "Ada Lovelace");
        assert_eq!(editor.document().language, "fr");
        assert_eq!(
            editor.document().blocks[0].note(),
            Some("MindMap branch note")
        );
        assert_eq!(
            editor.document().presenter_note(h1),
            Some("SECRET_PRESENTER_SPEECH")
        );
        assert_eq!(
            editor.document().blocks[1].visibility(),
            Visibility::OnlyPrint
        );

        // Undo reverts visibility, redo restores it
        assert!(editor.undo());
        assert_eq!(editor.document().blocks[1].visibility(), Visibility::All);
        assert!(editor.redo());
        assert_eq!(
            editor.document().blocks[1].visibility(),
            Visibility::OnlyPrint
        );

        // .odv ZIP round-trip preserves metadata, visibility, branch note & presenter note
        let pkg = OdvPackage::new(editor.document().clone());
        let bytes = pkg.write_to_bytes().expect("zip serialize");
        let restored = OdvPackage::read_from_bytes(&bytes).expect("zip deserialize");
        assert_eq!(restored.meta.author, "Ada Lovelace");
        assert_eq!(restored.document, *editor.document());

        // Presenter note appears in slide notes when enabled, never on public stage; OnlyPrint is purged from HTML
        let slides = build_slides(&restored.document);
        assert!(slides.iter().any(|s| {
            s.presenter_notes
                .contains(&"SECRET_PRESENTER_SPEECH".to_string())
        }));
        let stage_public = crate::projection::presentation::render_slide_stage_html(
            &slides,
            0,
            ScreenRatio::Desktop16x9,
            restored.document.presentation,
            false,
        );
        assert!(!stage_public.contains("SECRET_PRESENTER_SPEECH"));
        let html = export_standalone_html(&restored.document, ScreenRatio::Desktop16x9);
        assert!(!html.contains("Confidential internal block"));
    }
}
