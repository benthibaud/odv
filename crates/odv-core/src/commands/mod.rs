mod delete;
mod formatting;
mod mindmap;
mod navigation;
mod rich_blocks;
mod text;

#[cfg(test)]
mod tests;

use delete::{apply_backspace, apply_delete_forward};
use formatting::{
    apply_insert_page_break, apply_insert_thematic_break, apply_set_heading, apply_split_block,
    apply_toggle_list, apply_toggle_style,
};
use mindmap::{
    apply_add_mindmap_relative, apply_move_active_branch, apply_toggle_heading_collapsed,
};
use navigation::{
    apply_move_end, apply_move_home, apply_move_left, apply_move_right, apply_move_vertical,
    apply_move_word_left, apply_move_word_right, apply_select_word_at,
};
use rich_blocks::{
    apply_active_calc_add_dim_item, apply_active_calc_add_metric, apply_active_calc_input_value,
    apply_active_calc_metric_formula, apply_active_calc_rename_metric, apply_active_calc_title,
    apply_active_list_add_col, apply_active_list_add_record, apply_active_list_cell,
    apply_active_list_col_label, apply_active_list_cycle_col_type, apply_active_list_remove_record,
    apply_active_list_title, apply_active_media_alt, apply_active_media_paper_url,
    apply_active_table_add_col, apply_active_table_add_row, apply_active_table_cell,
    apply_active_table_header, apply_active_table_remove_col, apply_active_table_remove_row,
    apply_active_table_title, apply_insert_blocks, apply_insert_default_calc,
    apply_insert_default_structured_list, apply_insert_default_table, apply_insert_media,
};
use text::{apply_insert_text, apply_insert_text_with_typo, apply_trigger_autotext};

use crate::ast::{
    BlockNode, BreakTarget, ListReveal, NodeId, SlideTransition, ViewMode, Visibility,
};
use crate::editor::EditorState;
use crate::model::selection::{
    Cursor, Selection, block_plain_len, block_plain_text, clamp_char_boundary, is_focusable_block,
};
use crate::typo::AutoTextCatalog;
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
    // Rich blocks: Media
    InsertMedia {
        media_id: String,
        alt: String,
        paper_url: Option<String>,
    },
    SetActiveMediaAlt {
        alt: String,
    },
    SetActiveMediaPaperUrl {
        paper_url: Option<String>,
    },
    // Rich blocks: Semantic Table
    InsertDefaultTable {
        title: String,
    },
    SetActiveTableTitle {
        title: Option<String>,
    },
    AddActiveTableRow,
    RemoveActiveTableRow {
        index: usize,
    },
    AddActiveTableColumn,
    RemoveActiveTableColumn {
        index: usize,
    },
    SetActiveTableHeader {
        col: usize,
        value: String,
    },
    SetActiveTableCell {
        row: usize,
        col: usize,
        value: String,
    },
    // Rich blocks: Structured List
    InsertDefaultStructuredList {
        title: String,
    },
    SetActiveListTitle {
        title: String,
    },
    AddActiveListRecord,
    RemoveActiveListRecord {
        index: usize,
    },
    AddActiveListColumn,
    SetActiveListColumnLabel {
        col: usize,
        label: String,
    },
    CycleActiveListColumnType {
        col: usize,
    },
    SetActiveListCell {
        record: usize,
        col: usize,
        raw_value: String,
    },
    // Rich blocks: CalcModel
    InsertDefaultCalc {
        title: String,
    },
    SetActiveCalcTitle {
        title: String,
    },
    AddActiveCalcMetric,
    AddActiveCalcFormulaMetric,
    AddActiveCalcDimensionItem,
    RenameActiveCalcMetric {
        metric_idx: usize,
        name: String,
    },
    SetActiveCalcMetricFormula {
        metric_idx: usize,
        formula: Option<String>,
    },
    SetActiveCalcInputValue {
        metric_idx: usize,
        item_idx: usize,
        raw_value: String,
    },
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
                editor.history.break_coalescing();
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
            editor.history.break_coalescing();
            CommandOutcome::Applied
        }
        Command::SelectWordAt { block_id, offset } => {
            let outcome = apply_select_word_at(editor, block_id, offset);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
        Command::MoveLeft { extend_selection } => {
            let outcome = apply_move_left(editor, extend_selection);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
        Command::MoveRight { extend_selection } => {
            let outcome = apply_move_right(editor, extend_selection);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
        Command::MoveWordLeft { extend_selection } => {
            let outcome = apply_move_word_left(editor, extend_selection);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
        Command::MoveWordRight { extend_selection } => {
            let outcome = apply_move_word_right(editor, extend_selection);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
        Command::MoveHome { extend_selection } => {
            let outcome = apply_move_home(editor, extend_selection);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
        Command::MoveEnd { extend_selection } => {
            let outcome = apply_move_end(editor, extend_selection);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
        Command::MoveUp { mode } => {
            let outcome = apply_move_vertical(editor, mode, true);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
        Command::MoveDown { mode } => {
            let outcome = apply_move_vertical(editor, mode, false);
            if outcome == CommandOutcome::Applied {
                editor.history.break_coalescing();
            }
            outcome
        }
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
        Command::InsertMedia {
            media_id,
            alt,
            paper_url,
        } => apply_insert_media(editor, media_id, alt, paper_url),
        Command::SetActiveMediaAlt { alt } => apply_active_media_alt(editor, alt),
        Command::SetActiveMediaPaperUrl { paper_url } => {
            apply_active_media_paper_url(editor, paper_url)
        }
        Command::InsertDefaultTable { title } => apply_insert_default_table(editor, title),
        Command::SetActiveTableTitle { title } => apply_active_table_title(editor, title),
        Command::AddActiveTableRow => apply_active_table_add_row(editor),
        Command::RemoveActiveTableRow { index } => apply_active_table_remove_row(editor, index),
        Command::AddActiveTableColumn => apply_active_table_add_col(editor),
        Command::RemoveActiveTableColumn { index } => apply_active_table_remove_col(editor, index),
        Command::SetActiveTableHeader { col, value } => {
            apply_active_table_header(editor, col, value)
        }
        Command::SetActiveTableCell { row, col, value } => {
            apply_active_table_cell(editor, row, col, value)
        }
        Command::InsertDefaultStructuredList { title } => {
            apply_insert_default_structured_list(editor, title)
        }
        Command::SetActiveListTitle { title } => apply_active_list_title(editor, title),
        Command::AddActiveListRecord => apply_active_list_add_record(editor),
        Command::RemoveActiveListRecord { index } => apply_active_list_remove_record(editor, index),
        Command::AddActiveListColumn => apply_active_list_add_col(editor),
        Command::SetActiveListColumnLabel { col, label } => {
            apply_active_list_col_label(editor, col, label)
        }
        Command::CycleActiveListColumnType { col } => apply_active_list_cycle_col_type(editor, col),
        Command::SetActiveListCell {
            record,
            col,
            raw_value,
        } => apply_active_list_cell(editor, record, col, raw_value),
        Command::InsertDefaultCalc { title } => apply_insert_default_calc(editor, title),
        Command::SetActiveCalcTitle { title } => apply_active_calc_title(editor, title),
        Command::AddActiveCalcMetric => apply_active_calc_add_metric(editor, false),
        Command::AddActiveCalcFormulaMetric => apply_active_calc_add_metric(editor, true),
        Command::AddActiveCalcDimensionItem => apply_active_calc_add_dim_item(editor),
        Command::RenameActiveCalcMetric { metric_idx, name } => {
            apply_active_calc_rename_metric(editor, metric_idx, name)
        }
        Command::SetActiveCalcMetricFormula {
            metric_idx,
            formula,
        } => apply_active_calc_metric_formula(editor, metric_idx, formula),
        Command::SetActiveCalcInputValue {
            metric_idx,
            item_idx,
            raw_value,
        } => apply_active_calc_input_value(editor, metric_idx, item_idx, raw_value),
    }
}
