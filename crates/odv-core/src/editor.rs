use crate::ast::{BlockNode, BreakTarget, DocumentAst, InlineNode, NodeId, ViewMode, escape_html};
pub use crate::commands::{Command, CommandOutcome, CommandRejection};
use crate::history::DocumentHistory;
pub use crate::model::selection::{Cursor, Selection, SelectionSpan};
use crate::model::selection::{block_plain_text, clamp_char_boundary, list_item_ranges};
use crate::projection::document::{PaperFormat, paginate_document};
use crate::projection::mindmap::{MindMapStructure, render_mindmap_tree_html};
use crate::projection::presentation::{ScreenRatio, build_slides, render_slide_stage_html};
use crate::projection::{is_block_visible_in_mode, visible_editable_block_ids};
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

/// Interactive semantic editor state combining `DocumentHistory` and unified `Selection`.
#[derive(Debug, Clone)]
pub struct EditorState {
    pub history: DocumentHistory,
    pub selection: Selection,
    spell_checker: Option<Arc<SpellChecker>>,
    pub(crate) spell_enabled: bool,
    pub(crate) active_view: ViewMode,
}

impl EditorState {
    pub fn new(doc: DocumentAst) -> Self {
        let selection = Selection::from_first_block(&doc);
        Self {
            history: DocumentHistory::new(doc),
            selection,
            spell_checker: None,
            spell_enabled: true,
            active_view: ViewMode::Document,
        }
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
        let pkg = crate::format::OdvPackage::new(self.document().clone());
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

    /// Render the inner HTML of `<main>` with `id="odv-<id>"`, selection highlight, and caret.
    pub fn render_main_inner_html(
        &self,
        mode: ViewMode,
        title_label: &str,
        hint_label: &str,
    ) -> String {
        let doc = self.history.current();
        let mut out = format!(
            "<header class=\"odv-toolbar\">{} — {}</header>\n",
            escape_html(title_label),
            escape_html(hint_label)
        );
        if mode == ViewMode::MindMap {
            let outline = doc.mindmap_outline();
            let active_id = self.cursor().map(|c| c.block_id);
            let caret_offset = self.cursor().map(|c| c.offset);
            out.push_str(&render_mindmap_tree_html(
                &outline,
                active_id,
                caret_offset,
                MindMapStructure::Balanced,
            ));
            return out;
        }
        if mode == ViewMode::Presentation {
            let slides = build_slides(doc);
            out.push_str(&render_slide_stage_html(
                &slides,
                0,
                ScreenRatio::Desktop16x9,
                doc.presentation,
                true,
            ));
            return out;
        }

        for block in &doc.blocks {
            self.render_interactive_block(&mut out, mode, block);
        }
        out
    }

    /// Render the interactive paginated Document view (`A4` / `Letter`) with visible page
    /// boundaries, 20mm margins guide, DL envelope window, header, and footer.
    pub fn render_document_inner_html(
        &self,
        paper: PaperFormat,
        title_label: &str,
        hint_label: &str,
    ) -> String {
        let doc = self.history.current();
        let pages = paginate_document(doc, paper);
        let total = pages.len().max(1);
        let format_label = match paper {
            PaperFormat::A4 => "A4 (210 × 297 mm)",
            PaperFormat::Letter => "Letter (8.5 × 11 in)",
        };
        let mut out = format!(
            "<header class=\"odv-toolbar\">{} [{}] — {}</header>\n",
            escape_html(title_label),
            escape_html(format_label),
            escape_html(hint_label)
        );
        for page in &pages {
            out.push_str(&format!(
                "<section class=\"paper-sheet {}\" data-page=\"{}\">\n",
                paper.css_class(),
                page.page_number
            ));
            out.push_str(&format!(
                "<div class=\"paper-header\">{} — {}</div>\n",
                escape_html(&doc.title),
                escape_html(format_label)
            ));
            out.push_str("<div class=\"paper-body\">\n");
            if let Some(addr) = &page.dl_window_address {
                out.push_str(&format!(
                    "<address class=\"destinataire-fenetre\">{}</address>\n",
                    escape_html(addr).replace('\n', "<br>")
                ));
            }
            for block in &page.blocks {
                self.render_interactive_block(&mut out, ViewMode::Document, block);
            }
            out.push_str("</div>\n");
            out.push_str(&format!(
                "<div class=\"paper-footer\">Page {} / {}</div>\n",
                page.page_number, total
            ));
            out.push_str("</section>\n");
        }
        out
    }

    fn render_interactive_block(&self, out: &mut String, mode: ViewMode, block: &BlockNode) {
        if !is_block_visible_in_mode(block, mode) {
            return;
        }
        let is_active = self.cursor().is_some_and(|c| c.block_id == block.id());
        let caret_offset = if is_active {
            self.cursor().map(|c| c.offset)
        } else {
            None
        };
        let sel = self.selection_block_range(block.id());
        let active_cls = if is_active { " odv-active-block" } else { "" };

        match (mode, block) {
            (ViewMode::MindMap, _) => {}
            (
                ViewMode::Presentation,
                BlockNode::Heading {
                    id,
                    level,
                    children,
                    note,
                    ..
                },
            ) => {
                let lvl = (*level).clamp(1, 5);
                let misspelled = self.spell_ranges_for(children);
                let content = render_inlines_interactive(children, caret_offset, sel, &misspelled);
                out.push_str(&format!(
                    "<h{lvl} id=\"odv-{}\" class=\"odv-block{active_cls}\">{content}</h{lvl}>\n",
                    id.0
                ));
                if let Some(n) = note {
                    out.push_str(&format!(
                        "<p class=\"slide-keypoint\">{}</p>\n",
                        escape_html(n)
                    ));
                }
            }
            (ViewMode::Presentation, _) => {}
            (
                _,
                BlockNode::Heading {
                    id,
                    level,
                    children,
                    ..
                },
            ) => {
                let lvl = (*level).clamp(1, 5);
                let misspelled = self.spell_ranges_for(children);
                let content = render_inlines_interactive(children, caret_offset, sel, &misspelled);
                out.push_str(&format!(
                    "<h{lvl} id=\"odv-{}\" class=\"odv-block{active_cls}\">{content}</h{lvl}>\n",
                    id.0
                ));
            }
            (_, BlockNode::Paragraph { id, children, .. }) => {
                let misspelled = self.spell_ranges_for(children);
                let content = render_inlines_interactive(children, caret_offset, sel, &misspelled);
                out.push_str(&format!(
                    "<p id=\"odv-{}\" class=\"odv-block{active_cls}\">{content}</p>\n",
                    id.0
                ));
            }
            (_, BlockNode::Blockquote { id, children, .. }) => {
                let misspelled = self.spell_ranges_for(children);
                let content = render_inlines_interactive(children, caret_offset, sel, &misspelled);
                out.push_str(&format!(
                    "<blockquote id=\"odv-{}\" class=\"odv-block{active_cls}\">{content}</blockquote>\n",
                    id.0
                ));
            }
            (
                _,
                BlockNode::List {
                    id, ordered, items, ..
                },
            ) => {
                let tag = if *ordered { "ol" } else { "ul" };
                let ranges = list_item_ranges(items);
                out.push_str(&format!(
                    "<{tag} id=\"odv-{}\" class=\"odv-block{active_cls}\">\n",
                    id.0
                ));
                for (i, item) in items.iter().enumerate() {
                    let (item_start, item_end) = ranges[i];
                    let local_caret = caret_offset
                        .filter(|&c| c >= item_start && c <= item_end)
                        .map(|c| c - item_start);
                    let local_sel = sel.and_then(|(s, e)| {
                        let ls = s.max(item_start);
                        let le = e.min(item_end);
                        (ls < le).then_some((ls - item_start, le - item_start))
                    });
                    let misspelled = self.spell_ranges_for(item);
                    let content =
                        render_inlines_interactive(item, local_caret, local_sel, &misspelled);
                    out.push_str(&format!(
                        "<li data-item-offset=\"{item_start}\">{content}</li>\n"
                    ));
                }
                out.push_str(&format!("</{tag}>\n"));
            }
            (
                _,
                BlockNode::Aside {
                    id,
                    kind,
                    title,
                    children,
                    ..
                },
            ) => {
                let misspelled = self.spell_ranges_for(children);
                let content = render_inlines_interactive(children, caret_offset, sel, &misspelled);
                out.push_str(&format!(
                    "<aside id=\"odv-{}\" class=\"{} odv-block{active_cls}\"><h4>{}</h4><p>{content}</p></aside>\n",
                    id.0,
                    escape_html(kind),
                    escape_html(title)
                ));
            }
            (
                _,
                BlockNode::Media {
                    id,
                    media_id,
                    alt,
                    paper_url,
                    ..
                },
            ) => {
                let link = paper_url
                    .as_deref()
                    .filter(|u| !u.trim().is_empty())
                    .map(|u| {
                        format!(
                            " <span class=\"media-paper-link\">{}</span>",
                            escape_html(u)
                        )
                    })
                    .unwrap_or_default();
                out.push_str(&format!(
                    "<figure id=\"odv-{}\" class=\"odv-media odv-block{active_cls}\"><img src=\"medias/{}.avif\" alt=\"{}\" /><figcaption>{}{}</figcaption></figure>\n",
                    id.0,
                    escape_html(media_id),
                    escape_html(alt),
                    escape_html(alt),
                    link
                ));
            }
            (_, BlockNode::Calc { id, model, .. }) => {
                let table = crate::model::calc::project_table(model, &model.default_view);
                let table_html = crate::model::calc::render_calc_table_html(&table, false, false);
                out.push_str(&format!(
                    "<div id=\"odv-{}\" class=\"odv-calc odv-block{active_cls}\">{table_html}</div>\n",
                    id.0
                ));
            }
            (
                _,
                BlockNode::Table {
                    id,
                    title,
                    headers,
                    rows,
                    ..
                },
            ) => {
                let table_html = crate::model::lists::render_semantic_table_html(
                    title.as_deref(),
                    headers,
                    rows,
                );
                out.push_str(&format!(
                    "<div id=\"odv-{}\" class=\"odv-table odv-block{active_cls}\">{table_html}</div>\n",
                    id.0
                ));
            }
            (_, BlockNode::StructuredList { id, list, .. }) => {
                let projected = crate::model::lists::project_list(list, None);
                let html = crate::model::lists::render_list_table_html(&projected, false);
                out.push_str(&format!(
                    "<div id=\"odv-{}\" class=\"odv-list-block odv-block{active_cls}\">{html}</div>\n",
                    id.0
                ));
            }
            (_, BlockNode::ThematicBreak { id }) => {
                let sel_cls = if self
                    .selection
                    .is_block_in_span(self.history.current(), *id, mode)
                {
                    " odv-selected-block"
                } else {
                    ""
                };
                out.push_str(&format!(
                    "<hr id=\"odv-{}\" class=\"odv-block odv-thematic-break{active_cls}{sel_cls}\" />\n",
                    id.0
                ));
            }
            (view_mode, BlockNode::PageBreak { id, target }) => match (view_mode, target) {
                (ViewMode::Document, BreakTarget::Print) => {
                    out.push_str(&format!(
                        "<hr id=\"odv-{}\" class=\"page-break\" />\n",
                        id.0
                    ));
                }
                (ViewMode::Presentation, BreakTarget::Screen) => {
                    out.push_str(&format!(
                        "<hr id=\"odv-{}\" class=\"screen-break\" />\n",
                        id.0
                    ));
                }
                _ => {}
            },
        }
    }

    /// Render the interactive Presentation view for a specific slide index, ratio, and presenter notes toggle.
    pub fn render_presentation_inner_html(
        &self,
        slide_index: usize,
        ratio: ScreenRatio,
        show_presenter_notes: bool,
        title_label: &str,
        hint_label: &str,
    ) -> String {
        let doc = self.history.current();
        let slides = build_slides(doc);
        let mut out = format!(
            "<header class=\"odv-toolbar\">{} — {}</header>\n",
            escape_html(title_label),
            escape_html(hint_label)
        );
        out.push_str(&render_slide_stage_html(
            &slides,
            slide_index,
            ratio,
            doc.presentation,
            show_presenter_notes,
        ));
        out
    }
}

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

fn render_inlines_interactive(
    nodes: &[InlineNode],
    caret: Option<usize>,
    selection: Option<(usize, usize)>,
    misspelled: &[(usize, usize)],
) -> String {
    let runs = inlines_to_runs(nodes);
    let total_len = flatten_runs(&runs).len();
    let caret_pos = caret.map(|c| c.min(total_len));
    let mut out = String::new();
    let mut cursor = 0;

    if runs.is_empty() && caret_pos == Some(0) {
        return "<mark class=\"odv-caret\">|</mark>".to_string();
    }

    for r in &runs {
        let len = r.text.len();
        let run_start = cursor;
        let run_end = cursor + len;

        // Collect split points within [run_start..=run_end]
        let mut cuts = vec![0usize, len];
        if let Some(cp) = caret_pos
            && cp >= run_start
            && cp <= run_end
        {
            cuts.push(clamp_char_boundary(&r.text, cp - run_start));
        }
        if let Some((s, e)) = selection {
            if s > run_start && s < run_end {
                cuts.push(clamp_char_boundary(&r.text, s - run_start));
            }
            if e > run_start && e < run_end {
                cuts.push(clamp_char_boundary(&r.text, e - run_start));
            }
        }
        for &(ms, me) in misspelled {
            if ms > run_start && ms < run_end {
                cuts.push(clamp_char_boundary(&r.text, ms - run_start));
            }
            if me > run_start && me < run_end {
                cuts.push(clamp_char_boundary(&r.text, me - run_start));
            }
        }
        cuts.sort_unstable();
        cuts.dedup();

        for win in cuts.windows(2) {
            let a = win[0];
            let b = win[1];
            let global_a = run_start + a;
            let global_b = run_start + b;
            if caret_pos == Some(global_a) && a == b {
                continue;
            }
            if caret_pos == Some(global_a) {
                out.push_str("<mark class=\"odv-caret\">|</mark>");
            }
            let slice = escape_html(&r.text[a..b]);
            let in_sel = selection.is_some_and(|(s, e)| global_a >= s && global_b <= e);
            let is_misspelled = misspelled
                .iter()
                .any(|&(ms, me)| global_a >= ms && global_b <= me);
            let mut html = wrap_style(&slice, r.style);
            if is_misspelled {
                html = format!("<u class=\"odv-misspelled\">{html}</u>");
            }
            if in_sel {
                html = format!("<mark class=\"odv-selection\">{html}</mark>");
            }
            out.push_str(&html);
        }

        if caret_pos == Some(run_end) && run_end == total_len {
            out.push_str("<mark class=\"odv-caret\">|</mark>");
        }

        cursor = run_end;
    }

    out
}

fn wrap_style(escaped_text: &str, style: InlineStyle) -> String {
    let mut out = if style.code {
        format!("<code>{escaped_text}</code>")
    } else {
        escaped_text.to_string()
    };
    if style.italic {
        out = format!("<em>{out}</em>");
    }
    if style.bold {
        out = format!("<strong>{out}</strong>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Visibility;

    #[test]
    fn contract_editor_typing_split_bold_and_undo() {
        let mut doc = DocumentAst::new("Editor", "fr");
        let p_id = doc.push_paragraph("Bonjour", Visibility::All);
        let mut editor = EditorState::new(doc);
        editor.focus_block(p_id);

        editor.insert_text(" à tous");
        assert_eq!(
            editor.active_block_plain_text().as_deref(),
            Some("Bonjour à tous")
        );

        editor.toggle_strong();
        let html = editor.render_main_inner_html(ViewMode::Document, "ODV", "F2");
        assert!(html.contains("<strong>Bonjour à tous</strong><mark class=\"odv-caret\">|</mark>"));

        editor.split_block();
        assert_eq!(editor.document().blocks.len(), 2);

        assert!(editor.undo());
        assert_eq!(editor.document().blocks.len(), 1);
    }

    #[test]
    fn contract_intrablock_selection_bold_italic_and_copy() {
        let mut doc = DocumentAst::new("Selection", "fr");
        let p_id = doc.push_paragraph("Hello semantic world", Visibility::All);
        let mut editor = EditorState::new(doc);
        editor.focus_block(p_id);

        // Move back 6 bytes (" world"), then select "semantic" (8 bytes)
        for _ in 0..6 {
            editor.move_left(false);
        }
        for _ in 0..8 {
            editor.move_left(true);
        }

        assert_eq!(editor.copy_text().as_deref(), Some("semantic"));

        // Apply bold + italic only to "semantic"
        editor.toggle_strong();
        editor.toggle_emphasis();

        let html = editor.render_main_inner_html(ViewMode::Document, "ODV", "F2");
        assert!(html.contains("Hello "));
        assert!(html.contains("<mark class=\"odv-caret\">|</mark><mark class=\"odv-selection\"><strong><em>semantic</em></strong></mark>"));
        assert!(html.contains(" world"));

        // Convert paragraph to h2 and back
        editor.set_active_block_heading(Some(2));
        assert!(matches!(
            editor.document().blocks[0],
            BlockNode::Heading { level: 2, .. }
        ));
        editor.set_active_block_heading(None);
        assert!(matches!(
            editor.document().blocks[0],
            BlockNode::Paragraph { .. }
        ));
    }

    #[test]
    fn contract_autotext_f3_expansion_and_micro_typo() {
        let mut doc = DocumentAst::new("AutoText", "fr");
        let p_id = doc.push_paragraph("", Visibility::All);
        let mut editor = EditorState::new(doc);
        editor.focus_block(p_id);

        for ch in ["o", "e", "u", "f", " ", "!", " "] {
            editor.insert_text_with_typo(ch);
        }
        assert_eq!(
            editor.active_block_plain_text().as_deref(),
            Some("œuf\u{00A0}! ")
        );

        for ch in ["f", "o", "c", "u", "s"] {
            editor.insert_text_with_typo(ch);
        }
        let catalog = AutoTextCatalog::default_catalog();
        assert!(editor.trigger_autotext(&catalog));
        assert!(matches!(
            editor.document().blocks.last(),
            Some(BlockNode::Aside { kind, .. }) if kind == "encadre-focus"
        ));
    }

    #[test]
    fn contract_word_navigation_home_end_select_all_and_delete() {
        let mut doc = DocumentAst::new("Nav", "fr");
        let p_id = doc.push_paragraph("Alpha Beta Gamma", Visibility::All);
        let mut editor = EditorState::new(doc);
        editor.focus_block(p_id);

        editor.move_home(false);
        assert_eq!(editor.cursor().unwrap().offset, 0);

        editor.move_word_right(true);
        assert_eq!(editor.copy_text().as_deref(), Some("Alpha "));

        editor.move_end(false);
        editor.move_word_left(true);
        assert_eq!(editor.copy_text().as_deref(), Some("Gamma"));

        editor.select_all_in_block();
        assert_eq!(editor.copy_text().as_deref(), Some("Alpha Beta Gamma"));

        editor.move_home(false);
        editor.delete_forward();
        assert_eq!(
            editor.active_block_plain_text().as_deref(),
            Some("lpha Beta Gamma")
        );
    }

    #[test]
    fn contract_mouse_click_drag_and_double_click_word() {
        let mut doc = DocumentAst::new("Mouse", "fr");
        let p_id = doc.push_paragraph("Bonjour sémantique rapide", Visibility::All);
        let mut editor = EditorState::new(doc);

        // Double-click inside "sémantique" (byte offset ~12)
        editor.select_word_at(p_id, 12);
        assert_eq!(editor.copy_text().as_deref(), Some("sémantique"));

        // Click at offset 0 then drag to offset 7 ("Bonjour")
        editor.set_cursor_at(p_id, 0, false);
        assert!(editor.selection_range().is_none());
        editor.set_cursor_at(p_id, 7, true);
        assert_eq!(editor.copy_text().as_deref(), Some("Bonjour"));
    }

    #[test]
    fn contract_ctrl_a_whole_document_vs_ctrl_shift_a_block() {
        let mut doc = DocumentAst::new("SelectAll", "fr");
        doc.push_heading(1, "Titre", None);
        let p_id = doc.push_paragraph("Paragraphe", Visibility::All);
        let mut editor = EditorState::new(doc);
        editor.focus_block(p_id);

        editor.select_all_doc();
        assert_eq!(editor.copy_text().as_deref(), Some("Titre\n\nParagraphe"));
        let html = editor.render_main_inner_html(ViewMode::Document, "ODV", "F2");
        assert!(html.contains("<mark class=\"odv-selection\">Titre</mark>"));
        assert!(html.contains("<mark class=\"odv-selection\">Paragraphe</mark>"));

        editor.select_all_in_block();
        assert_eq!(editor.copy_text().as_deref(), Some("Paragraphe"));
    }

    #[test]
    fn contract_mindmap_keyboard_workflow_preserves_explanations() {
        let mut doc = DocumentAst::new("MM", "fr");
        let h1 = doc.push_heading(1, "Branche A", Some("Note A".into()));
        doc.push_paragraph("Texte explicatif A", Visibility::All);
        let h2 = doc.push_heading(1, "Branche B", None);
        doc.push_paragraph("Texte explicatif B", Visibility::All);

        let mut editor = EditorState::new(doc);
        editor.focus_block(h1);
        assert!(editor.toggle_heading_collapsed());
        assert!(editor.document().mindmap_outline()[0].collapsed);

        let child = editor.add_mindmap_child("Sous-branche A1").unwrap();
        assert_eq!(editor.document().mindmap_outline()[1].id, child);
        assert_eq!(editor.document().mindmap_outline()[1].level, 2);

        editor.focus_block(h2);
        assert!(editor.move_active_branch(true));
        let outline = editor.document().mindmap_outline();
        assert_eq!(outline[0].id, h2);
        assert_eq!(outline[1].id, h1);
    }

    #[test]
    fn contract_cross_block_mouse_selection_and_paginated_document_view() {
        let mut doc = DocumentAst::new("Multi", "fr");
        let h_id = doc.push_heading(1, "Bonjour", None);
        let p_id = doc.push_paragraph("Monde entier", Visibility::All);
        let mut editor = EditorState::new(doc);

        editor.set_cursor_at(h_id, 3, false);
        editor.set_cursor_at(p_id, 5, true);
        assert_eq!(editor.copy_text().as_deref(), Some("jour\n\nMonde"));

        let html = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F2");
        assert!(html.contains("class=\"paper-sheet paper-a4\""));
        assert!(html.contains("class=\"paper-body\""));
        assert!(html.contains("Page 1 / 1"));
        assert!(html.contains("<mark class=\"odv-selection\">jour</mark>"));
        assert!(html.contains("<mark class=\"odv-selection\">Monde</mark>"));

        editor.backspace();
        assert_eq!(editor.document().blocks.len(), 1);
        assert_eq!(
            editor.active_block_plain_text().as_deref(),
            Some("Bon entier")
        );
    }

    #[test]
    fn contract_dirty_flag_tracks_edits_undo_and_atomic_save() {
        let mut doc = DocumentAst::new("Dirty Contract", "en");
        doc.push_paragraph("Hello", Visibility::All);
        let mut editor = EditorState::new(doc);

        assert!(!editor.is_dirty());

        editor.insert_text(" world");
        assert!(editor.is_dirty());

        assert!(editor.undo());
        assert!(!editor.is_dirty());

        assert!(editor.redo());
        assert!(editor.is_dirty());

        let test_dir =
            std::env::temp_dir().join(format!("odv_editor_dirty_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&test_dir);
        std::fs::create_dir_all(&test_dir).unwrap();
        let target = test_dir.join("saved.odv");

        editor
            .save_odv(&target)
            .expect("save_odv must succeed atomically");
        assert!(!editor.is_dirty());

        let loaded = crate::format::OdvPackage::load_from_file(&target).unwrap();
        assert_eq!(&loaded.document, editor.document());

        editor.insert_text("!");
        assert!(editor.is_dirty());

        let _ = std::fs::remove_dir_all(&test_dir);
    }

    #[test]
    fn contract_spellchecker_highlights_misspelled_words_without_mutating_ast() {
        let aff = "SET UTF-8\n";
        let dic = "3\nbonjour\nmonde\nvalide\n";
        let checker = Arc::new(SpellChecker::from_aff_dic(aff, dic).unwrap());

        let mut doc = DocumentAst::new("Spell Contract", "fr");
        let p_id = doc.push_paragraph("bonjour erreurxyz monde", Visibility::All);
        let mut editor = EditorState::new(doc.clone());
        editor.set_spell_checker(Some(checker));

        assert!(editor.is_spell_check_active());
        assert_eq!(
            editor.spell_errors_in_block(p_id),
            vec![(8, "erreurxyz".to_string())]
        );

        let html = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F7");
        assert!(html.contains("<u class=\"odv-misspelled\">erreurxyz</u>"));
        assert!(!html.contains("<u class=\"odv-misspelled\">bonjour</u>"));
        assert!(!editor.is_dirty());
        assert_eq!(editor.document(), &doc);

        assert!(!editor.toggle_spell_check());
        let html_off = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F7");
        assert!(!html_off.contains("odv-misspelled"));

        assert!(editor.toggle_spell_check());
        editor.set_cursor_at(p_id, 8, false);
        editor.select_word_at(p_id, 10);
        editor.insert_text("valide");
        let html_fixed = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F7");
        assert!(!html_fixed.contains("odv-misspelled"));
    }

    #[test]
    fn contract_list_and_thematic_break_interactive_rendering() {
        let mut doc = DocumentAst::new("Orphans", "fr");
        let ul_id = doc.push_list(false, vec!["Alpha".into(), "Beta".into()], Visibility::All);
        let hr_id = doc.push_thematic_break();
        let ol_id = doc.push_list(true, vec!["Un".into(), "Deux".into()], Visibility::All);

        let mut editor = EditorState::new(doc);
        editor.set_cursor_at(ul_id, 6 + 2, false); // inside "Beta" at offset 2
        editor.set_cursor_at(ul_id, 6 + 4, true); // select "ta"

        let doc_html = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F2");
        assert!(doc_html.contains(&format!(
            "<ul id=\"odv-{}\" class=\"odv-block odv-active-block\">",
            ul_id.0
        )));
        assert!(doc_html.contains("<li data-item-offset=\"0\">Alpha</li>"));
        assert!(doc_html.contains("<li data-item-offset=\"6\">Be<mark class=\"odv-selection\">ta</mark><mark class=\"odv-caret\">|</mark></li>"));
        assert!(doc_html.contains(&format!(
            "<hr id=\"odv-{}\" class=\"odv-block odv-thematic-break\" />",
            hr_id.0
        )));
        assert!(doc_html.contains(&format!("<ol id=\"odv-{}\" class=\"odv-block\">", ol_id.0)));

        // Active ThematicBreak
        editor.focus_block(hr_id);
        let main_html = editor.render_main_inner_html(ViewMode::Document, "Doc", "F2");
        assert!(main_html.contains(&format!(
            "<hr id=\"odv-{}\" class=\"odv-block odv-thematic-break odv-active-block\" />",
            hr_id.0
        )));

        // Selected ThematicBreak inside Ctrl+A span
        editor.select_all_doc();
        let sel_html = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F2");
        assert!(sel_html.contains("odv-selected-block"));
    }
}
