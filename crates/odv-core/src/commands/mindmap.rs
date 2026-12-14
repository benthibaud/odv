use super::CommandOutcome;
use crate::ast::{BlockNode, InlineNode, Visibility};
use crate::editor::EditorState;
use crate::model::selection::{Selection, block_plain_len};

pub(super) fn apply_toggle_heading_collapsed(editor: &mut EditorState) -> CommandOutcome {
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

pub(super) fn apply_add_mindmap_relative(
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

pub(super) fn apply_move_active_branch(editor: &mut EditorState, up: bool) -> CommandOutcome {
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
