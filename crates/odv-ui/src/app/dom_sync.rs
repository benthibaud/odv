use crate::chrome::{
    AirlockRowView, PathPromptView, RenderParams, SpreadsheetAirlockView, render_app_html,
    render_main_inner_html, window_title_for,
};
use crate::input::{ChromeAction, translate_chrome_id};
use blitz_dom::{DocumentConfig, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use odv_core::ast::{BlockNode, InlineNode, NodeId, ViewMode};
use odv_core::commands::Command;
use odv_core::document_view::{PaperFormat, PrintedPage, paginate_document};
use odv_core::editor::{EditorState, paper_page_step_pt};
use odv_core::presentation::build_slides;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;
use winit::window::WindowId;

use super::OdvApp;

const AUTOSCROLL_TOP_ZONE: f32 = 92.0;
pub(super) const AUTOSCROLL_BOTTOM_ZONE: f32 = 36.0;
pub(super) const AUTOSCROLL_MIN_VIEWPORT_H: f32 = 140.0;
pub(super) const AUTOSCROLL_STEP_PX: f64 = 24.0;
pub(super) const AUTOSCROLL_TICK_INTERVAL: Duration = Duration::from_millis(32);
pub(super) const DOC_VIRTUALIZE_MIN_PAGES: usize = 8;
pub(super) const DOC_WINDOW_BUFFER_PAGES: usize = 2;

pub(super) fn visible_page_bounds(
    scroll_y_px: f64,
    viewport_h_px: f64,
    total_pages: usize,
    paper: PaperFormat,
) -> (usize, usize) {
    let max_idx = total_pages.saturating_sub(1);
    let step_pt = (paper_page_step_pt(paper) as f64).max(1.0);
    let scroll_pt = (scroll_y_px.max(0.0)) * 72.0 / 96.0;
    let vp_pt = (viewport_h_px.max(1.0)) * 72.0 / 96.0;
    let vis_start = ((scroll_pt / step_pt).floor() as usize).min(max_idx);
    let vis_end = (((scroll_pt + vp_pt) / step_pt).floor() as usize).min(max_idx);
    (vis_start, vis_end.max(vis_start))
}

pub(super) fn compute_page_window(
    scroll_y_px: f64,
    viewport_h_px: f64,
    total_pages: usize,
    paper: PaperFormat,
    ensure_page: Option<usize>,
) -> Option<(usize, usize)> {
    if total_pages <= DOC_VIRTUALIZE_MIN_PAGES {
        return None;
    }
    let (vis_start, vis_end) = visible_page_bounds(scroll_y_px, viewport_h_px, total_pages, paper);
    let mut start = vis_start.saturating_sub(DOC_WINDOW_BUFFER_PAGES);
    let mut end = (vis_end + DOC_WINDOW_BUFFER_PAGES + 1).min(total_pages);
    if let Some(p) = ensure_page
        && (p < start || p >= end)
    {
        let p = p.min(total_pages.saturating_sub(1));
        start = p.saturating_sub(DOC_WINDOW_BUFFER_PAGES);
        end = (p + DOC_WINDOW_BUFFER_PAGES + 1).min(total_pages);
    }
    Some((start, end))
}

pub(super) fn page_window_needs_refresh(
    current: (usize, usize),
    scroll_y_px: f64,
    viewport_h_px: f64,
    total_pages: usize,
    paper: PaperFormat,
) -> bool {
    if total_pages <= DOC_VIRTUALIZE_MIN_PAGES {
        return false;
    }
    let (vis_start, vis_end) = visible_page_bounds(scroll_y_px, viewport_h_px, total_pages, paper);
    (vis_start < current.0 + 1 && current.0 > 0)
        || (vis_end + 1 >= current.1 && current.1 < total_pages)
}

pub(super) fn apply_targeted_block_sync(
    doc: &mut blitz_dom::BaseDocument,
    editor: &EditorState,
    mode: ViewMode,
    block_ids: &[NodeId],
) -> bool {
    if block_ids.is_empty() {
        return false;
    }
    let mut updates = Vec::with_capacity(block_ids.len());
    for &id in block_ids {
        let Some(dom_nid) = doc.get_element_by_id(&format!("odv-{}", id.0)) else {
            return false;
        };
        let Some(patch) = editor.render_block_dom_patch(mode, id) else {
            return false;
        };
        updates.push((dom_nid, patch));
    }

    let class_name =
        blitz_dom::QualName::new(None, blitz_dom::ns!(), blitz_dom::local_name!("class"));
    {
        let mut mutator = doc.mutate();
        for (dom_nid, patch) in updates {
            mutator.set_attribute(dom_nid, class_name.clone(), &patch.class_attr);
            mutator.set_inner_html(dom_nid, &patch.inner_html);
        }
    }
    doc.resolve(0.0);
    true
}

pub(super) fn pagination_signature(pages: &[PrintedPage]) -> Vec<Vec<u64>> {
    pages
        .iter()
        .map(|p| p.blocks.iter().map(|b| b.id().0).collect())
        .collect()
}

pub(super) fn active_block_page_index(pages: &[PrintedPage], block_id: NodeId) -> Option<usize> {
    pages
        .iter()
        .position(|p| p.blocks.iter().any(|b| b.id() == block_id))
}

pub(super) fn collect_touched_blocks(editor: &EditorState) -> Vec<NodeId> {
    let mut ids = Vec::new();
    if let Some(cur) = editor.cursor() {
        ids.push(cur.block_id);
    }
    let doc = editor.document();
    for b in &doc.blocks {
        let id = b.id();
        if editor.selection_block_range(id).is_some() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

#[derive(Debug, Clone, Default)]
pub(super) struct DomSyncCache {
    pub(super) last_chrome_fingerprint: u64,
    pub(super) last_pagination_sig: Vec<Vec<u64>>,
    pub(super) last_page_window: Option<(usize, usize)>,
    pub(super) last_touched_blocks: Vec<NodeId>,
}

pub(super) fn autoscroll_delta_y(cursor_y: f32, viewport_height: f32) -> f64 {
    if cursor_y < AUTOSCROLL_TOP_ZONE {
        -AUTOSCROLL_STEP_PX
    } else if viewport_height > AUTOSCROLL_MIN_VIEWPORT_H
        && cursor_y > viewport_height - AUTOSCROLL_BOTTOM_ZONE
    {
        AUTOSCROLL_STEP_PX
    } else {
        0.0
    }
}

pub(super) fn max_viewport_scroll_y(doc: &blitz_dom::BaseDocument) -> f64 {
    let content_height = doc
        .try_root_element()
        .map(|root| {
            let layout = root.final_layout();
            layout
                .size
                .height
                .max(layout.scrollable_overflow_rect.bottom) as f64
        })
        .unwrap_or(0.0);
    let vp = doc.viewport();
    let scale = vp.scale().max(f32::EPSILON) as f64;
    let viewport_height = vp.window_size.1 as f64 / scale;
    (content_height - viewport_height).max(0.0)
}

pub(super) fn advance_scroll_y(current_y: f64, delta_y: f64, max_scroll_y: f64) -> Option<f64> {
    let next_y = (current_y + delta_y).clamp(0.0, max_scroll_y.max(0.0));
    ((next_y - current_y).abs() > f64::EPSILON).then_some(next_y)
}

pub(super) fn inlines_are_empty(nodes: &[InlineNode]) -> bool {
    nodes.iter().all(|node| match node {
        InlineNode::Text { text } | InlineNode::Code { text } => text.is_empty(),
        InlineNode::Strong { children } | InlineNode::Emphasis { children } => {
            inlines_are_empty(children)
        }
    })
}

pub(super) fn block_has_empty_text(block: &BlockNode) -> bool {
    match block {
        BlockNode::Heading { children, .. }
        | BlockNode::Paragraph { children, .. }
        | BlockNode::Blockquote { children, .. }
        | BlockNode::Aside { children, .. } => inlines_are_empty(children),
        BlockNode::List { items, .. } => items.iter().all(|item| inlines_are_empty(item)),
        BlockNode::ThematicBreak { .. } | BlockNode::PageBreak { .. } => true,
        _ => false,
    }
}

pub(super) fn resolve_hit_block_and_offset(
    doc: &blitz_dom::BaseDocument,
    editor: &EditorState,
    x: f32,
    y: f32,
) -> Option<(NodeId, usize)> {
    let scroll = doc.viewport_scroll();
    let hit = doc.hit(x + scroll.x as f32, y + scroll.y as f32)?;

    let mut odv_id = None;
    let mut item_offset: usize = 0;
    let mut cur_id = Some(hit.node_id);
    while let Some(nid) = cur_id {
        let node = doc.get_node(nid)?;
        if item_offset == 0
            && let Some(off_str) = node.attr(blitz_dom::LocalName::from("data-item-offset"))
            && let Ok(parsed_off) = off_str.parse::<usize>()
        {
            item_offset = parsed_off;
        }
        if let Some(val) = node.attr(blitz_dom::local_name!("id"))
            && let Some(num) = val.strip_prefix("odv-")
            && let Ok(parsed) = num.parse::<u64>()
        {
            odv_id = Some(NodeId(parsed));
            break;
        }
        cur_id = node.parent;
    }
    let block_id = odv_id?;

    let is_rich_block = editor
        .document()
        .blocks
        .iter()
        .find(|b| b.id() == block_id)
        .is_some_and(|b| {
            matches!(
                b,
                BlockNode::Media { .. }
                    | BlockNode::Table { .. }
                    | BlockNode::Calc { .. }
                    | BlockNode::StructuredList { .. }
            )
        });
    if is_rich_block {
        return Some((block_id, 0));
    }

    let hit_node = doc.get_node(hit.node_id)?;
    if let Some(inline_root) = hit_node.inline_root_ancestor()
        && let Some(el) = inline_root.element_data()
        && let Some(ild) = el.inline_layout_data.as_ref()
    {
        let scale = ild.layout.scale();
        let adj_y = if hit.is_text {
            hit.y
        } else {
            hit.y - ild.block_offset
        };
        let parley_cursor =
            parley::layout::Cursor::from_point(&ild.layout, hit.x * scale, adj_y * scale);
        return Some((block_id, item_offset + parley_cursor.index()));
    }

    let is_empty_block = editor
        .document()
        .blocks
        .iter()
        .find(|b| b.id() == block_id)
        .is_some_and(block_has_empty_text);
    if is_empty_block {
        Some((block_id, 0))
    } else {
        None
    }
}

impl OdvApp {
    pub(super) fn hit_chrome_control(
        &self,
        window_id: WindowId,
        x: f32,
        y: f32,
    ) -> Option<ChromeAction> {
        let view = self.inner.windows.get(&window_id)?;
        let doc = view.doc.inner();
        let hit = doc.hit(x, y)?;
        let mut cur_id = Some(hit.node_id);
        while let Some(nid) = cur_id {
            let node = doc.get_node(nid)?;
            if let Some(val) = node.attr(blitz_dom::local_name!("id"))
                && let Some(action) = translate_chrome_id(val)
            {
                return Some(action);
            }
            cur_id = node.parent;
        }
        None
    }

    pub(super) fn current_chrome_fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        core::mem::discriminant(&self.active_view).hash(&mut h);
        self.active_slide.hash(&mut h);
        core::mem::discriminant(&self.screen_ratio).hash(&mut h);
        core::mem::discriminant(&self.paper_format).hash(&mut h);
        self.show_presenter_notes.hash(&mut h);
        self.inspector_open.hash(&mut h);
        self.focused_inspector.map(|f| f as u8).hash(&mut h);
        self.confirm_banner.map(|b| b as u8).hash(&mut h);
        self.path_prompt
            .as_ref()
            .map(|p| (&p.request.title, &p.value))
            .hash(&mut h);
        if let Some(a) = &self.spreadsheet_airlock {
            true.hash(&mut h);
            a.file_name.hash(&mut h);
            for item in &a.items {
                item.candidate_id.hash(&mut h);
                item.selected.hash(&mut h);
                (item.dest_kind as u8).hash(&mut h);
            }
        } else {
            false.hash(&mut h);
        }
        self.status_message.hash(&mut h);
        self.document_path.hash(&mut h);
        self.editor.is_dirty().hash(&mut h);
        self.editor.document().title.hash(&mut h);
        if self.inspector_open {
            self.inspector_row.hash(&mut h);
            self.inspector_col.hash(&mut h);
            let doc = self.editor.document();
            doc.author.hash(&mut h);
            doc.language.hash(&mut h);
            doc.presentation.transition.label().hash(&mut h);
            doc.presentation.list_reveal.label().hash(&mut h);
            if let Some(cur) = self.editor.cursor() {
                cur.block_id.hash(&mut h);
                doc.presenter_note(cur.block_id).hash(&mut h);
                if let Some(blk) = doc.blocks.iter().find(|b| b.id() == cur.block_id) {
                    format!("{blk:?}").hash(&mut h);
                }
            }
        }
        h.finish()
    }

    pub(super) fn build_render_params<'a>(
        &'a self,
        prompt_view: Option<PathPromptView<'a>>,
        airlock_view: Option<SpreadsheetAirlockView<'a>>,
        document_page_window: Option<(usize, usize)>,
    ) -> RenderParams<'a> {
        let (inspector_row, inspector_col) = self.clamped_inspector_coords();
        RenderParams {
            active_view: self.active_view,
            active_slide: self.active_slide,
            screen_ratio: self.screen_ratio,
            paper_format: self.paper_format,
            show_presenter_notes: self.show_presenter_notes,
            inspector_open: self.inspector_open,
            focused_inspector: self.focused_inspector,
            inspector_row,
            inspector_col,
            confirm_banner: self.confirm_banner,
            path_prompt: prompt_view,
            spreadsheet_airlock: airlock_view,
            status_message: self.status_message.as_deref(),
            document_path: self.document_path.as_deref(),
            document_page_window,
        }
    }

    pub(super) fn sync_dom(&mut self, window_id: WindowId) {
        if self.active_view == ViewMode::Presentation {
            let slides = build_slides(self.editor.document());
            let total_slides = slides.len().max(1);
            if self.active_slide >= total_slides {
                self.active_slide = total_slides - 1;
            }
            if let Some(cursor) = self.editor.cursor()
                && !slides[self.active_slide].contains_block(cursor.block_id)
                && let Some(target_idx) = slides
                    .iter()
                    .position(|s| s.contains_block(cursor.block_id))
            {
                self.active_slide = target_idx;
            }
        }
        let chrome_fp = self.current_chrome_fingerprint();
        let same_view = self.active_view == self.last_synced_view;
        let same_chrome = chrome_fp == self.dom_cache.last_chrome_fingerprint;

        let (pages_sig, page_window, active_page_in_window) =
            if self.active_view == ViewMode::Document {
                let pages = paginate_document(self.editor.document(), self.paper_format);
                let sig = pagination_signature(&pages);
                let ensure_page = self
                    .editor
                    .cursor()
                    .and_then(|c| active_block_page_index(&pages, c.block_id));
                let (scroll_y, vp_h) = self
                    .inner
                    .windows
                    .get(&window_id)
                    .map(|view| {
                        let scale = view.window.scale_factor().max(f64::EPSILON);
                        let vp_h = view.window.outer_size().height as f64 / scale;
                        let scroll_y = view.doc.inner().viewport_scroll().y;
                        (scroll_y, vp_h)
                    })
                    .unwrap_or((0.0, 760.0));
                let active_in_cached_win = match (self.dom_cache.last_page_window, ensure_page) {
                    (Some((ws, we)), Some(p)) => p >= ws && p < we,
                    (None, _) => true,
                    (Some(_), None) => true,
                };
                let win = compute_page_window(
                    if same_view { scroll_y } else { 0.0 },
                    vp_h,
                    pages.len(),
                    self.paper_format,
                    ensure_page,
                );
                (sig, win, active_in_cached_win)
            } else {
                (Vec::new(), None, false)
            };

        let new_title = window_title_for(&self.editor, self.document_path.as_deref());
        let current_touched = collect_touched_blocks(&self.editor);

        // Path 1 (hot): targeted in-place block DOM mutation when pagination & chrome are unchanged.
        if same_view
            && same_chrome
            && self.active_view == ViewMode::Document
            && pages_sig == self.dom_cache.last_pagination_sig
            && active_page_in_window
            && let Some(view) = self.inner.windows.get_mut(&window_id)
        {
            let mut dirty_blocks = self.dom_cache.last_touched_blocks.clone();
            for id in &current_touched {
                if !dirty_blocks.contains(id) {
                    dirty_blocks.push(*id);
                }
            }
            let mut doc = view.doc.inner_mut();
            if apply_targeted_block_sync(&mut doc, &self.editor, ViewMode::Document, &dirty_blocks)
            {
                drop(doc);
                view.window.set_title(&new_title);
                view.request_redraw();
                self.dom_cache.last_touched_blocks = current_touched;
                return;
            }
        }

        let prompt_view = self.path_prompt.as_ref().map(|p| PathPromptView {
            title: &p.request.title,
            value: &p.value,
        });
        let airlock_view = self.spreadsheet_airlock.as_ref().map(|a| {
            let rows = a
                .inspection
                .candidates
                .iter()
                .zip(a.items.iter())
                .enumerate()
                .map(|(idx, (cand, item))| AirlockRowView {
                    index: idx,
                    selected: item.selected,
                    name: cand.name.clone(),
                    range_label: cand.range_label.clone(),
                    dims_label: format!("{}x{}", cand.row_count, cand.col_count),
                    dest_label: item.dest_kind.label(),
                })
                .collect();
            SpreadsheetAirlockView {
                file_name: &a.file_name,
                rows,
            }
        });
        let params = self.build_render_params(prompt_view, airlock_view, page_window);
        let use_warm = same_view
            && same_chrome
            && self
                .inner
                .windows
                .get(&window_id)
                .is_some_and(|v| v.doc.inner().get_element_by_id("odv-main").is_some());

        // Path 2 (warm): in-place `#odv-main` replacement when view & chrome are unchanged.
        if use_warm {
            let main_html = render_main_inner_html(&self.editor, &params);
            if let Some(view) = self.inner.windows.get_mut(&window_id) {
                let mut doc = view.doc.inner_mut();
                if let Some(main_id) = doc.get_element_by_id("odv-main") {
                    let saved_scroll = doc.viewport_scroll();
                    doc.mutate().set_inner_html(main_id, &main_html);
                    doc.resolve(0.0);
                    doc.set_viewport_scroll(saved_scroll);
                    drop(doc);
                    view.window.set_title(&new_title);
                    view.request_redraw();
                    self.dom_cache = DomSyncCache {
                        last_chrome_fingerprint: chrome_fp,
                        last_pagination_sig: pages_sig,
                        last_page_window: page_window,
                        last_touched_blocks: current_touched,
                    };
                    return;
                }
            }
            return;
        }

        // Path 3 (cold): full document rebuild.
        let html = render_app_html(&self.editor, params);
        let ua_stylesheets = match self.active_view {
            ViewMode::MindMap => vec![
                UserAgentStylesheet::default_sheet(),
                self.tokens_sheet.clone(),
                self.mindmap_sheet.clone(),
            ],
            ViewMode::Presentation => vec![
                UserAgentStylesheet::default_sheet(),
                self.tokens_sheet.clone(),
                self.presentation_sheet.clone(),
            ],
            ViewMode::Epub => vec![
                UserAgentStylesheet::default_sheet(),
                self.epub_sheet.clone(),
                self.tokens_sheet.clone(),
            ],
            _ => vec![
                UserAgentStylesheet::default_sheet(),
                self.tokens_sheet.clone(),
                self.document_sheet.clone(),
            ],
        };
        let config = DocumentConfig {
            base_url: Some("odv://local/".to_string()),
            net_provider: Some(self.media_net_provider.clone()),
            font_ctx: Some(self.font_ctx.clone()),
            ua_stylesheets,
            html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
            ..Default::default()
        };
        let new_doc = HtmlDocument::from_html(&html, config);

        if let Some(view) = self.inner.windows.get_mut(&window_id) {
            let saved_scroll = if same_view {
                view.doc.inner().viewport_scroll()
            } else {
                blitz_dom::Point::ZERO
            };
            view.window.set_title(&new_title);
            view.replace_document(Box::new(new_doc), false);
            {
                let mut doc = view.doc.inner_mut();
                doc.resolve(0.0);
                doc.set_viewport_scroll(saved_scroll);
            }
            view.request_redraw();
        }
        self.last_synced_view = self.active_view;
        self.dom_cache = DomSyncCache {
            last_chrome_fingerprint: chrome_fp,
            last_pagination_sig: pages_sig,
            last_page_window: page_window,
            last_touched_blocks: current_touched,
        };
    }

    pub(super) fn maybe_refresh_document_window(&mut self, window_id: WindowId) {
        if self.active_view != ViewMode::Document {
            return;
        }
        let Some(current_win) = self.dom_cache.last_page_window else {
            return;
        };
        let total_pages = self.dom_cache.last_pagination_sig.len();
        let Some(view) = self.inner.windows.get(&window_id) else {
            return;
        };
        let scale = view.window.scale_factor().max(f64::EPSILON);
        let vp_h = view.window.outer_size().height as f64 / scale;
        let scroll_y = view.doc.inner().viewport_scroll().y;
        if !page_window_needs_refresh(current_win, scroll_y, vp_h, total_pages, self.paper_format) {
            return;
        }
        let next_win = compute_page_window(scroll_y, vp_h, total_pages, self.paper_format, None);
        if next_win == Some(current_win) {
            return;
        }
        let params = self.build_render_params(None, None, next_win);
        let main_html = render_main_inner_html(&self.editor, &params);
        if let Some(view) = self.inner.windows.get_mut(&window_id) {
            let mut doc = view.doc.inner_mut();
            if let Some(main_id) = doc.get_element_by_id("odv-main") {
                let saved_scroll = doc.viewport_scroll();
                doc.mutate().set_inner_html(main_id, &main_html);
                doc.resolve(0.0);
                doc.set_viewport_scroll(saved_scroll);
                drop(doc);
                view.request_redraw();
                self.dom_cache.last_page_window = next_win;
            }
        }
    }

    pub(super) fn hit_block_and_offset(
        &self,
        window_id: WindowId,
        x: f32,
        y: f32,
    ) -> Option<(NodeId, usize)> {
        let view = self.inner.windows.get(&window_id)?;
        let doc = view.doc.inner();
        resolve_hit_block_and_offset(&doc, &self.editor, x, y)
    }

    pub(super) fn apply_drag_autoscroll_step(&mut self, window_id: WindowId) -> bool {
        let scrolled = if let Some(view) = self.inner.windows.get_mut(&window_id) {
            let scale = view.window.scale_factor().max(f64::EPSILON) as f32;
            let win_h = view.window.outer_size().height as f32 / scale;
            let delta_y = autoscroll_delta_y(self.cursor_pos.1, win_h);
            if delta_y == 0.0 {
                false
            } else {
                let mut doc = view.doc.inner_mut();
                let mut cur = doc.viewport_scroll();
                let max_y = max_viewport_scroll_y(&doc);
                if let Some(next_y) = advance_scroll_y(cur.y, delta_y, max_y) {
                    cur.y = next_y;
                    doc.set_viewport_scroll(cur);
                    drop(doc);
                    view.request_redraw();
                    true
                } else {
                    false
                }
            }
        } else {
            false
        };

        if scrolled {
            self.maybe_refresh_document_window(window_id);
        }
        if scrolled
            && let Some((odv_id, offset)) =
                self.hit_block_and_offset(window_id, self.cursor_pos.0, self.cursor_pos.1)
        {
            let unchanged = self
                .editor
                .cursor()
                .is_some_and(|c| c.block_id == odv_id && c.offset == offset);
            if !unchanged {
                self.dispatch_command(
                    window_id,
                    Command::SetCursorAt {
                        block_id: odv_id,
                        offset,
                        extend_selection: true,
                    },
                );
            }
        }
        scrolled
    }
}
