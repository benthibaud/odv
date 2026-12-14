use super::CommandOutcome;
use crate::ast::{NodeId, ViewMode};
use crate::editor::EditorState;
use crate::model::selection::{Cursor, Selection, block_plain_len, clamp_char_boundary};

pub(super) fn apply_select_word_at(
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

pub(super) fn apply_move_left(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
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

pub(super) fn apply_move_right(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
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

pub(super) fn apply_move_word_left(
    editor: &mut EditorState,
    extend_selection: bool,
) -> CommandOutcome {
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

pub(super) fn apply_move_word_right(
    editor: &mut EditorState,
    extend_selection: bool,
) -> CommandOutcome {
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

pub(super) fn apply_move_home(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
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

pub(super) fn apply_move_end(editor: &mut EditorState, extend_selection: bool) -> CommandOutcome {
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

pub(super) fn apply_move_vertical(
    editor: &mut EditorState,
    mode: ViewMode,
    up: bool,
) -> CommandOutcome {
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
