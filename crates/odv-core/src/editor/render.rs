use crate::ast::{BlockNode, BreakTarget, InlineNode, NodeId, ViewMode, escape_html};
use crate::model::selection::{clamp_char_boundary, list_item_ranges};
use crate::projection::document::{PaperFormat, paginate_document};
use crate::projection::is_block_visible_in_mode;
use crate::projection::mindmap::{MindMapStructure, render_mindmap_tree_html};
use crate::projection::presentation::{ScreenRatio, SlideBlock, build_slides};
use crate::projection::presenter_notes::render_presenter_notes_panel_html;

use super::runs::*;
use super::{BlockDomPatch, EditorState, InlineStyle, PageWindow, paper_page_step_pt};

impl EditorState {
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
        if mode == ViewMode::Epub {
            out.push_str(&crate::projection::epub::render_epub_reader_html(doc));
            return out;
        }
        if mode == ViewMode::Presentation {
            return self.render_presentation_inner_html(
                0,
                ScreenRatio::Desktop16x9,
                true,
                title_label,
                hint_label,
            );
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
        self.render_document_inner_html_windowed(paper, title_label, hint_label, None)
            .0
    }

    /// Render a contiguous page window `[start..end)` of the paginated Document view,
    /// inserting top/bottom `.paper-spacer` placeholders for virtualized pages.
    pub fn render_document_inner_html_windowed(
        &self,
        paper: PaperFormat,
        title_label: &str,
        hint_label: &str,
        window: Option<(usize, usize)>,
    ) -> (String, PageWindow) {
        let doc = self.history.current();
        let pages = paginate_document(doc, paper);
        let total = pages.len().max(1);
        let (start, end) = match window {
            Some((s, e)) => {
                let s = s.min(pages.len().saturating_sub(1));
                let e = e.clamp(s + 1, pages.len());
                (s, e)
            }
            None => (0, pages.len()),
        };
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
        let step_pt = paper_page_step_pt(paper);
        if start > 0 {
            let top_h = start as f32 * step_pt;
            out.push_str(&format!(
                "<div class=\"paper-spacer\" data-spacer=\"top\" style=\"height: {top_h:.2}pt;\"></div>\n"
            ));
        }
        for page in &pages[start..end] {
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
        if end < pages.len() {
            let bottom_h = (pages.len() - end) as f32 * step_pt;
            out.push_str(&format!(
                "<div class=\"paper-spacer\" data-spacer=\"bottom\" style=\"height: {bottom_h:.2}pt;\"></div>\n"
            ));
        }
        (
            out,
            PageWindow {
                start_page: start,
                end_page: end,
                total_pages: pages.len(),
            },
        )
    }

    /// Build a targeted DOM patch (`class` attribute + `innerHTML`) for an editable `#odv-{id}` block.
    /// Returns `None` for non-inline/structural blocks so callers can fall back cleanly.
    pub fn render_block_dom_patch(
        &self,
        mode: ViewMode,
        block_id: NodeId,
    ) -> Option<BlockDomPatch> {
        let block = self
            .history
            .current()
            .blocks
            .iter()
            .find(|b| b.id() == block_id)?;
        if !is_block_visible_in_mode(block, mode) {
            return None;
        }
        let (caret_offset, sel, active_cls) = self.block_interactive_state(block_id);
        match (mode, block) {
            (ViewMode::MindMap | ViewMode::Presentation | ViewMode::Epub, _) => None,
            (
                _,
                BlockNode::Heading { children, .. }
                | BlockNode::Paragraph { children, .. }
                | BlockNode::Blockquote { children, .. },
            ) => {
                let misspelled = self.spell_ranges_for(children);
                let inner_html =
                    render_inlines_interactive(children, caret_offset, sel, &misspelled);
                Some(BlockDomPatch {
                    class_attr: format!("odv-block{active_cls}"),
                    inner_html,
                })
            }
            (_, BlockNode::List { items, .. }) => Some(BlockDomPatch {
                class_attr: format!("odv-block{active_cls}"),
                inner_html: self.render_list_items_html(items, caret_offset, sel),
            }),
            (
                _,
                BlockNode::Aside {
                    kind,
                    title,
                    children,
                    ..
                },
            ) => {
                let misspelled = self.spell_ranges_for(children);
                let content = render_inlines_interactive(children, caret_offset, sel, &misspelled);
                Some(BlockDomPatch {
                    class_attr: format!("{kind} odv-block{active_cls}"),
                    inner_html: format!("<h4>{}</h4><p>{content}</p>", escape_html(title)),
                })
            }
            _ => None,
        }
    }

    fn block_interactive_state(
        &self,
        block_id: NodeId,
    ) -> (Option<usize>, Option<(usize, usize)>, &'static str) {
        let is_active = self.cursor().is_some_and(|c| c.block_id == block_id);
        let caret_offset = if is_active {
            self.cursor().map(|c| c.offset)
        } else {
            None
        };
        let sel = self.selection_block_range(block_id);
        let active_cls = if is_active { " odv-active-block" } else { "" };
        (caret_offset, sel, active_cls)
    }

    fn render_list_items_html(
        &self,
        items: &[Vec<InlineNode>],
        caret_offset: Option<usize>,
        sel: Option<(usize, usize)>,
    ) -> String {
        self.render_list_items_html_with_class(items, caret_offset, sel, None)
    }

    fn render_list_items_html_with_class(
        &self,
        items: &[Vec<InlineNode>],
        caret_offset: Option<usize>,
        sel: Option<(usize, usize)>,
        item_class: Option<&str>,
    ) -> String {
        let ranges = list_item_ranges(items);
        let class_attr = item_class
            .map(|c| format!(" class=\"{}\"", escape_html(c)))
            .unwrap_or_default();
        let mut out = String::new();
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
            let content = render_inlines_interactive(item, local_caret, local_sel, &misspelled);
            out.push_str(&format!(
                "<li{class_attr} data-item-offset=\"{item_start}\">{content}</li>\n"
            ));
        }
        out
    }

    fn render_interactive_block(&self, out: &mut String, mode: ViewMode, block: &BlockNode) {
        if !is_block_visible_in_mode(block, mode) {
            return;
        }
        let (caret_offset, sel, active_cls) = self.block_interactive_state(block.id());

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
                let items_html = self.render_list_items_html(items, caret_offset, sel);
                out.push_str(&format!(
                    "<{tag} id=\"odv-{}\" class=\"odv-block{active_cls}\">\n{items_html}</{tag}>\n",
                    id.0
                ));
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
        let total = slides.len().max(1);
        let idx = slide_index.min(total - 1);
        let slide = &slides[idx];

        let (deck_ratio_cls, ratio_cls) = match ratio {
            ScreenRatio::Desktop16x9 => ("slide-deck-16x9", "slide-16x9"),
            ScreenRatio::MobilePortrait => ("slide-deck-portrait", "slide-portrait"),
        };
        let transition_cls = doc.presentation.transition.css_class();
        let reveal_cls = doc.presentation.list_reveal.css_class();

        let mut out = format!(
            "<header class=\"odv-toolbar\">{} — {}</header>\n\
<section class=\"slide-deck {deck_ratio_cls}\">\n\
<article class=\"slide-card {ratio_cls} {transition_cls}\">\n\
<p class=\"slide-counter\">{} / {}</p>\n",
            escape_html(title_label),
            escape_html(hint_label),
            idx + 1,
            total
        );

        let find_block = |id: NodeId| doc.blocks.iter().find(|b| b.id() == id);

        if let Some(hid) = slide.heading_id {
            let lvl = slide.level.clamp(1, 5);
            let (caret_offset, sel, active_cls) = self.block_interactive_state(hid);
            let inner = if let Some(BlockNode::Heading { children, .. }) = find_block(hid) {
                let misspelled = self.spell_ranges_for(children);
                render_inlines_interactive(children, caret_offset, sel, &misspelled)
            } else {
                escape_html(&slide.title)
            };
            out.push_str(&format!(
                "<h{lvl} id=\"odv-{}\" class=\"odv-block{active_cls}\">{inner}</h{lvl}>\n",
                hid.0
            ));
        } else if !slide.title.is_empty() {
            let lvl = slide.level.clamp(1, 5);
            out.push_str(&format!("<h{lvl}>{}</h{lvl}>\n", escape_html(&slide.title)));
        }

        for kp in &slide.keypoints {
            out.push_str(&format!(
                "<p class=\"slide-keypoint\">{}</p>\n",
                escape_html(kp)
            ));
        }

        if !slide.sub_items.is_empty() {
            out.push_str(&format!("<ul class=\"slide-subitems {reveal_cls}\">\n"));
            for item in &slide.sub_items {
                let clamped = item.level.clamp(3, 5);
                let (caret_offset, sel, active_cls) = self.block_interactive_state(item.id);
                let inner = if let Some(BlockNode::Heading { children, .. }) = find_block(item.id) {
                    let misspelled = self.spell_ranges_for(children);
                    render_inlines_interactive(children, caret_offset, sel, &misspelled)
                } else {
                    escape_html(&item.text)
                };
                out.push_str(&format!(
                    "<li id=\"odv-{}\" class=\"slide-sub-lvl-{clamped} slide-reveal-item odv-block{active_cls}\">{inner}",
                    item.id.0
                ));
                if let Some(n) = &item.note {
                    out.push_str(&format!(" — <em>{}</em>", escape_html(n)));
                }
                out.push_str("</li>\n");
            }
            out.push_str("</ul>\n");
        }

        for list in &slide.lists {
            let tag = if list.ordered { "ol" } else { "ul" };
            let (caret_offset, sel, active_cls) = self.block_interactive_state(list.id);
            let items_html = if let Some(BlockNode::List { items, .. }) = find_block(list.id) {
                self.render_list_items_html_with_class(
                    items,
                    caret_offset,
                    sel,
                    Some("slide-reveal-item"),
                )
            } else {
                list.items
                    .iter()
                    .map(|it| format!("<li class=\"slide-reveal-item\">{}</li>\n", escape_html(it)))
                    .collect()
            };
            out.push_str(&format!(
                "<{tag} id=\"odv-{}\" class=\"slide-list {reveal_cls} odv-block{active_cls}\">\n{items_html}</{tag}>\n",
                list.id.0
            ));
        }

        for blk in &slide.slide_blocks {
            let bid = blk.id();
            let (caret_offset, sel, active_cls) = self.block_interactive_state(bid);
            match blk {
                SlideBlock::Paragraph { text, .. } => {
                    let inner = if let Some(BlockNode::Paragraph { children, .. }) = find_block(bid)
                    {
                        let misspelled = self.spell_ranges_for(children);
                        render_inlines_interactive(children, caret_offset, sel, &misspelled)
                    } else {
                        escape_html(text)
                    };
                    out.push_str(&format!(
                        "<p id=\"odv-{}\" class=\"odv-block{active_cls}\">{inner}</p>\n",
                        bid.0
                    ));
                }
                SlideBlock::Blockquote { text, .. } => {
                    let inner =
                        if let Some(BlockNode::Blockquote { children, .. }) = find_block(bid) {
                            let misspelled = self.spell_ranges_for(children);
                            render_inlines_interactive(children, caret_offset, sel, &misspelled)
                        } else {
                            escape_html(text)
                        };
                    out.push_str(&format!(
                        "<blockquote id=\"odv-{}\" class=\"odv-block{active_cls}\">{inner}</blockquote>\n",
                        bid.0
                    ));
                }
                SlideBlock::Aside { title, body, .. } => {
                    let inner = if let Some(BlockNode::Aside { children, .. }) = find_block(bid) {
                        let misspelled = self.spell_ranges_for(children);
                        render_inlines_interactive(children, caret_offset, sel, &misspelled)
                    } else {
                        escape_html(body)
                    };
                    out.push_str(&format!(
                        "<aside id=\"odv-{}\" class=\"slide-aside odv-block{active_cls}\"><h4>{}</h4><p>{inner}</p></aside>\n",
                        bid.0,
                        escape_html(title)
                    ));
                }
                SlideBlock::CalcTable { html, .. } | SlideBlock::SemanticTable { html, .. } => {
                    out.push_str(&format!(
                        "<div id=\"odv-{}\" class=\"odv-block{active_cls}\">{html}</div>\n",
                        bid.0
                    ));
                }
                SlideBlock::Media {
                    media_id,
                    alt,
                    paper_url,
                    ..
                } => {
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
                        bid.0,
                        escape_html(media_id),
                        escape_html(alt),
                        escape_html(alt),
                        link
                    ));
                }
                SlideBlock::StructuredList {
                    table_html,
                    cards_html,
                    ..
                } => {
                    let inner = if ratio == ScreenRatio::MobilePortrait {
                        cards_html
                    } else {
                        table_html
                    };
                    out.push_str(&format!(
                        "<div id=\"odv-{}\" class=\"odv-block{active_cls}\">{inner}</div>\n",
                        bid.0
                    ));
                }
            }
        }

        out.push_str("</article>\n");
        if show_presenter_notes {
            out.push_str(&render_presenter_notes_panel_html(
                &slide.speaker_cues,
                &slide.script_notes,
            ));
        }
        out.push_str("</section>\n");
        out
    }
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
        return "<span class=\"odv-caret\"></span>".to_string();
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
                out.push_str("<span class=\"odv-caret\"></span>");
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
            out.push_str("<span class=\"odv-caret\"></span>");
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
