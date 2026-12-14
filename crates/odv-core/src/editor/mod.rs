mod render;
mod runs;

#[cfg(test)]
mod tests;

pub(crate) use runs::*;

use crate::ast::{BreakTarget, DocumentAst, InlineNode, NodeId, ViewMode};
pub use crate::commands::{Command, CommandOutcome, CommandRejection};
use crate::history::DocumentHistory;
pub use crate::model::selection::{Cursor, Selection, SelectionSpan};
use crate::model::selection::{block_plain_text, clamp_char_boundary};
use crate::projection::document::PaperFormat;
use crate::projection::visible_editable_block_ids;
use crate::spell::SpellChecker;
use crate::typo::AutoTextCatalog;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct InlineStyle {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) code: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StyledRun {
    pub(crate) text: String,
    pub(crate) style: InlineStyle,
}

/// Page window metadata returned by [`EditorState::render_document_inner_html_windowed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageWindow {
    pub start_page: usize,
    pub end_page: usize,
    pub total_pages: usize,
}

/// Targeted DOM update payload for a single editable `#odv-{id}` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockDomPatch {
    pub class_attr: String,
    pub inner_html: String,
}

/// Vertical pitch (sheet height + bottom margin) of one page in points, matching `styles/document.css`.
pub fn paper_page_step_pt(paper: PaperFormat) -> f32 {
    paper.dimensions_pt().1 + crate::layout::PAGE_SHEET_GAP_PT
}

/// Interactive semantic editor state combining `DocumentHistory`, `Selection` and media assets.
#[derive(Debug, Clone)]
pub struct EditorState {
    pub history: DocumentHistory,
    pub selection: Selection,
    pub(super) medias: std::collections::BTreeMap<String, Vec<u8>>,
    pub(super) spell_checker: Option<Arc<SpellChecker>>,
    pub(crate) spell_enabled: bool,
    pub(crate) active_view: ViewMode,
}

impl EditorState {
    pub fn new(doc: DocumentAst) -> Self {
        Self::with_medias(doc, std::collections::BTreeMap::new())
    }

    pub fn with_medias(
        doc: DocumentAst,
        medias: std::collections::BTreeMap<String, Vec<u8>>,
    ) -> Self {
        let selection = Selection::from_first_block(&doc);
        Self {
            history: DocumentHistory::new(doc),
            selection,
            medias,
            spell_checker: None,
            spell_enabled: true,
            active_view: ViewMode::Document,
        }
    }

    pub fn medias(&self) -> &std::collections::BTreeMap<String, Vec<u8>> {
        &self.medias
    }

    pub fn next_media_id(&self, stem: &str) -> String {
        let base = crate::media::sanitize_media_id_stem(stem);
        let mut candidate = base.clone();
        let mut suffix = 2usize;
        while self
            .medias
            .contains_key(&crate::media::avif_entry_name(&candidate))
            || self
                .medias
                .contains_key(&crate::media::png_fallback_entry_name(&candidate))
        {
            candidate = format!("{base}_{suffix}");
            suffix += 1;
        }
        candidate
    }

    pub fn attach_media_bytes(
        &mut self,
        id: &str,
        input_bytes: &[u8],
    ) -> Result<(String, String), crate::media::MediaError> {
        let mut pkg = crate::format::OdvPackage::new(self.document().clone());
        pkg.medias = self.medias.clone();
        let entries = pkg.attach_media_bytes(id, input_bytes)?;
        self.medias = pkg.medias;
        Ok(entries)
    }

    pub fn active_view(&self) -> ViewMode {
        self.active_view
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.apply(Command::SetViewMode { mode });
    }

    pub fn cursor(&self) -> Option<Cursor> {
        self.selection.focus
    }

    pub fn apply(&mut self, command: Command) -> CommandOutcome {
        crate::commands::apply_command(self, command)
    }

    pub fn document(&self) -> &DocumentAst {
        self.history.current()
    }

    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
    }

    pub fn save_odv(&mut self, path: &std::path::Path) -> Result<(), crate::format::FormatError> {
        let mut pkg = crate::format::OdvPackage::new(self.document().clone());
        pkg.medias = self.medias.clone();
        pkg.save_to_file(path)?;
        self.mark_saved();
        Ok(())
    }

    pub fn set_spell_checker(&mut self, checker: Option<Arc<SpellChecker>>) {
        self.spell_checker = checker;
    }

    pub fn toggle_spell_check(&mut self) -> bool {
        self.apply(Command::ToggleSpellCheck);
        self.is_spell_check_active()
    }

    pub fn is_spell_check_active(&self) -> bool {
        self.spell_enabled && self.spell_checker.is_some()
    }

    pub fn spell_errors_in_block(&self, block_id: NodeId) -> Vec<(usize, String)> {
        if !self.spell_enabled {
            return Vec::new();
        }
        let Some(checker) = &self.spell_checker else {
            return Vec::new();
        };
        let Some(text) = self.active_block_text(block_id) else {
            return Vec::new();
        };
        checker
            .check_indices(&text)
            .into_iter()
            .map(|(offset, word)| (offset, word.to_string()))
            .collect()
    }

    fn spell_ranges_for(&self, children: &[InlineNode]) -> Vec<(usize, usize)> {
        if !self.spell_enabled {
            return Vec::new();
        }
        let Some(checker) = &self.spell_checker else {
            return Vec::new();
        };
        let plain = flatten_runs(&inlines_to_runs(children));
        checker
            .check_indices(&plain)
            .into_iter()
            .map(|(start, word)| (start, start + word.len()))
            .collect()
    }

    pub fn focus_block(&mut self, block_id: NodeId) {
        self.apply(Command::FocusBlock { block_id });
    }

    /// Place the caret at an exact UTF-8 byte `offset` inside `block_id`,
    /// optionally extending an existing selection (intra-block or multi-block).
    pub fn set_cursor_at(&mut self, block_id: NodeId, offset: usize, extend_selection: bool) {
        self.apply(Command::SetCursorAt {
            block_id,
            offset,
            extend_selection,
        });
    }

    /// Select the whole word surrounding `offset` inside `block_id` (double-click).
    pub fn select_word_at(&mut self, block_id: NodeId, offset: usize) {
        self.apply(Command::SelectWordAt { block_id, offset });
    }

    /// Return ordered `(start, end)` byte range of the active intra-block selection, if non-empty.
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.selection.intra_block_range()
    }

    /// Return ordered `(start, end)` byte range selected inside `block_id`
    /// (supports `Ctrl+A`, intra-block selection, and cross-block multi-paragraph selection).
    pub fn selection_block_range(&self, block_id: NodeId) -> Option<(usize, usize)> {
        self.selection
            .block_range_in_view(self.history.current(), block_id, self.active_view)
    }

    pub fn move_left(&mut self, extend_selection: bool) {
        self.apply(Command::MoveLeft { extend_selection });
    }

    pub fn move_right(&mut self, extend_selection: bool) {
        self.apply(Command::MoveRight { extend_selection });
    }

    pub fn move_word_left(&mut self, extend_selection: bool) {
        self.apply(Command::MoveWordLeft { extend_selection });
    }

    pub fn move_word_right(&mut self, extend_selection: bool) {
        self.apply(Command::MoveWordRight { extend_selection });
    }

    pub fn move_home(&mut self, extend_selection: bool) {
        self.apply(Command::MoveHome { extend_selection });
    }

    pub fn move_end(&mut self, extend_selection: bool) {
        self.apply(Command::MoveEnd { extend_selection });
    }

    pub fn select_all_in_block(&mut self) {
        self.apply(Command::SelectAllInBlock);
    }

    /// Select the entire document (`Ctrl+A`).
    pub fn select_all_doc(&mut self) {
        self.apply(Command::SelectAllDocument);
    }

    /// Insert an explicit print or screen page break after the active block.
    pub fn insert_page_break(&mut self, target: BreakTarget) -> Option<NodeId> {
        let cur = self.cursor()?;
        if self.apply(Command::InsertPageBreak { target }) == CommandOutcome::Applied {
            let doc = self.history.current();
            let idx = doc.index_of(cur.block_id)?;
            doc.blocks.get(idx + 1).map(|b| b.id())
        } else {
            None
        }
    }

    /// Mind Map: toggle `collapsed` state on the active heading (`Space`).
    pub fn toggle_heading_collapsed(&mut self) -> bool {
        self.apply(Command::ToggleHeadingCollapsed) == CommandOutcome::Applied
    }

    /// Mind Map: insert a sibling heading (same level) after the active branch (`Enter` in Mind Map).
    pub fn add_mindmap_sibling(&mut self, default_title: &str) -> Option<NodeId> {
        if self.apply(Command::AddMindMapSibling {
            default_title: default_title.to_string(),
        }) == CommandOutcome::Applied
        {
            self.cursor().map(|c| c.block_id)
        } else {
            None
        }
    }

    /// Mind Map: insert a child heading (`level + 1`) inside the active branch (`Tab` in Mind Map).
    pub fn add_mindmap_child(&mut self, default_title: &str) -> Option<NodeId> {
        if self.apply(Command::AddMindMapChild {
            default_title: default_title.to_string(),
        }) == CommandOutcome::Applied
        {
            self.cursor().map(|c| c.block_id)
        } else {
            None
        }
    }

    /// Mind Map: move the active heading branch up or down among sibling branches (`Ctrl+Up`/`Down`).
    pub fn move_active_branch(&mut self, up: bool) -> bool {
        self.apply(Command::MoveActiveBranch { up }) == CommandOutcome::Applied
    }

    pub fn delete_forward(&mut self) {
        self.apply(Command::DeleteForward);
    }

    pub fn move_up(&mut self, mode: ViewMode) {
        self.apply(Command::MoveUp { mode });
    }

    pub fn move_down(&mut self, mode: ViewMode) {
        self.apply(Command::MoveDown { mode });
    }

    pub(crate) fn visible_block_ids(&self, mode: ViewMode) -> Vec<NodeId> {
        visible_editable_block_ids(self.history.current(), mode)
    }

    pub fn insert_text(&mut self, text: &str) {
        self.apply(Command::InsertText {
            text: text.to_string(),
        });
    }

    /// Insert text while applying automatic regional micro-typography based on document language.
    pub fn insert_text_with_typo(&mut self, text: &str) {
        self.apply(Command::InsertTextWithTypo {
            text: text.to_string(),
        });
    }

    /// Expand an AutoText shortcut (e.g. `focus` or `/focus`) immediately before the caret (`F3`).
    pub fn trigger_autotext(&mut self, catalog: &AutoTextCatalog) -> bool {
        self.apply(Command::TriggerAutoText {
            catalog: Arc::new(catalog.clone()),
        }) == CommandOutcome::Applied
    }

    pub fn backspace(&mut self) {
        self.apply(Command::Backspace);
    }

    pub fn split_block(&mut self) {
        self.apply(Command::SplitBlock);
    }

    /// Toggle semantic `<strong>` on the active selection (or whole block if no selection).
    pub fn toggle_strong(&mut self) {
        self.apply(Command::ToggleStrong);
    }

    /// Toggle semantic `<em>` on the active selection (or whole block if no selection).
    pub fn toggle_emphasis(&mut self) {
        self.apply(Command::ToggleEmphasis);
    }

    /// Convert the active block between Heading (`Some(1..=5)`) and Paragraph (`None`).
    pub fn set_active_block_heading(&mut self, level: Option<u8>) {
        self.apply(Command::SetActiveBlockHeading { level });
    }

    /// Toggle the active block between List (`ordered` or bullet) and Paragraph(s).
    pub fn toggle_list(&mut self, ordered: bool) {
        self.apply(Command::ToggleList { ordered });
    }

    /// Insert a `ThematicBreak` (`<hr />`) after the active block.
    pub fn insert_thematic_break(&mut self) -> Option<NodeId> {
        if self.apply(Command::InsertThematicBreak) == CommandOutcome::Applied {
            self.cursor().map(|c| c.block_id)
        } else {
            None
        }
    }

    /// Return the currently selected plain text (intra-block, multi-block, or `Ctrl+A`),
    /// or the active block's plain text if no selection is active.
    pub fn copy_text(&self) -> Option<String> {
        if self.selection.is_cross_block() {
            let doc = self.history.current();
            let parts: Vec<String> = doc
                .blocks
                .iter()
                .filter_map(|b| {
                    let (start, end) = self.selection_block_range(b.id())?;
                    let text = block_plain_text(b)?;
                    let s = clamp_char_boundary(&text, start);
                    let e = clamp_char_boundary(&text, end);
                    (s < e).then(|| text[s..e].to_string())
                })
                .collect();
            return Some(parts.join("\n\n"));
        }
        let cur = self.cursor()?;
        let text = self.active_block_text(cur.block_id)?;
        if let Some((start, end)) = self.selection_range() {
            let s = clamp_char_boundary(&text, start);
            let e = clamp_char_boundary(&text, end);
            Some(text[s..e].to_string())
        } else {
            Some(text)
        }
    }

    pub fn active_block_plain_text(&self) -> Option<String> {
        let cur = self.cursor()?;
        self.active_block_text(cur.block_id)
    }

    pub fn undo(&mut self) -> bool {
        self.apply(Command::Undo) == CommandOutcome::Applied
    }

    pub fn redo(&mut self) -> bool {
        self.apply(Command::Redo) == CommandOutcome::Applied
    }

    pub(crate) fn active_block_text(&self, id: NodeId) -> Option<String> {
        self.history
            .current()
            .blocks
            .iter()
            .find(|b| b.id() == id)
            .and_then(block_plain_text)
    }
}
