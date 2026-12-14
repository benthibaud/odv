use super::plain_inlines;
use crate::ast::{BlockNode, BreakTarget, DocumentAst, Visibility, escape_html};
pub use crate::layout::PaperFormat;
use crate::layout::{DL_WINDOW_CLEARANCE_PT, block_height_pt_for_lang};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintedPage {
    pub page_number: usize,
    pub blocks: Vec<BlockNode>,
    pub dl_window_address: Option<String>,
}

/// Paginate `DocumentAst` for Print/ODT (`A4` or `Letter`), keeping `OnlyPrint` blocks
/// (such as DL envelope window addresses) and stripping MindMap/Web/Epub-only blocks.
pub fn paginate_document(doc: &DocumentAst, paper: PaperFormat) -> Vec<PrintedPage> {
    let printable_height = paper.printable_height_pt();
    let mut pages: Vec<PrintedPage> = vec![PrintedPage {
        page_number: 1,
        blocks: Vec::new(),
        dl_window_address: None,
    }];
    let mut used_h: f32 = 0.0;

    for block in &doc.blocks {
        let vis = block.visibility();
        if !matches!(vis, Visibility::All | Visibility::OnlyPrint) {
            continue;
        }

        if let BlockNode::PageBreak {
            target: BreakTarget::Print,
            ..
        } = block
        {
            if pages
                .last()
                .is_some_and(|p| !p.blocks.is_empty() || p.dl_window_address.is_some())
            {
                pages.push(PrintedPage {
                    page_number: pages.len() + 1,
                    blocks: Vec::new(),
                    dl_window_address: None,
                });
                used_h = 0.0;
            }
            continue;
        }

        if let BlockNode::PageBreak {
            target: BreakTarget::Screen,
            ..
        } = block
        {
            continue;
        }

        if let BlockNode::Aside { kind, children, .. } = block
            && kind == "destinataire-fenetre"
            && pages.len() == 1
            && pages[0].dl_window_address.is_none()
        {
            pages[0].dl_window_address = Some(plain_inlines(children));
            used_h = used_h.max(DL_WINDOW_CLEARANCE_PT);
            continue;
        }

        let est_h = block_height_pt_for_lang(block, paper, Some(&doc.language));
        if used_h > 0.0 && used_h + est_h > printable_height {
            pages.push(PrintedPage {
                page_number: pages.len() + 1,
                blocks: Vec::new(),
                dl_window_address: None,
            });
            used_h = 0.0;
        }

        if let Some(last_page) = pages.last_mut() {
            last_page.blocks.push(block.clone());
        }
        used_h += est_h;
    }

    pages
}

/// Render paginated HTML sheets for `ViewMode::Document`.
pub fn render_paginated_document_html(doc: &DocumentAst, paper: PaperFormat) -> String {
    let calc_ctx = crate::model::calc::CalcDocumentContext::from_doc(doc);
    let pages = paginate_document(doc, paper);
    let total = pages.len();
    let paper_cls = paper.css_class();
    let mut out = String::new();

    for page in pages {
        out.push_str(&format!("<section class=\"paper-sheet {paper_cls}\">\n"));
        out.push_str(&format!(
            "<header class=\"paper-header\">{}</header>\n",
            escape_html(&doc.title)
        ));
        if let Some(addr) = &page.dl_window_address {
            let formatted =
                escape_html(&calc_ctx.resolve_inline_text(addr)).replace('\n', "<br />");
            out.push_str(&format!(
                "<address class=\"destinataire-fenetre only-print\">{formatted}</address>\n"
            ));
        }
        for block in &page.blocks {
            out.push_str(&render_print_block_html(block, &calc_ctx));
        }
        out.push_str(&format!(
            "<footer class=\"paper-footer\">Page {} / {}</footer>\n",
            page.page_number, total
        ));
        out.push_str("</section>\n");
    }
    out
}

fn render_print_block_html(
    block: &BlockNode,
    calc_ctx: &crate::model::calc::CalcDocumentContext,
) -> String {
    let resolve = |s: String| escape_html(&calc_ctx.resolve_inline_text(&s));
    match block {
        BlockNode::Heading {
            level, children, ..
        } => {
            let lvl = (*level).clamp(1, 5);
            format!("<h{lvl}>{}</h{lvl}>\n", resolve(plain_inlines(children)))
        }
        BlockNode::Paragraph { children, .. } => {
            format!("<p>{}</p>\n", resolve(plain_inlines(children)))
        }
        BlockNode::Blockquote { children, .. } => {
            format!(
                "<blockquote>{}</blockquote>\n",
                resolve(plain_inlines(children))
            )
        }
        BlockNode::List { ordered, items, .. } => {
            let tag = if *ordered { "ol" } else { "ul" };
            let mut s = format!("<{tag}>\n");
            for item in items {
                s.push_str(&format!("<li>{}</li>\n", resolve(plain_inlines(item))));
            }
            s.push_str(&format!("</{tag}>\n"));
            s
        }
        BlockNode::Aside {
            kind,
            title,
            children,
            ..
        } => {
            format!(
                "<aside class=\"{}\"><h4>{}</h4><p>{}</p></aside>\n",
                escape_html(kind),
                escape_html(title),
                resolve(plain_inlines(children))
            )
        }
        BlockNode::Media {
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
            format!(
                "<figure class=\"odv-media\"><img src=\"medias/{}.avif\" alt=\"{}\" /><figcaption>{}{}</figcaption></figure>\n",
                escape_html(media_id),
                escape_html(alt),
                escape_html(alt),
                link
            )
        }
        BlockNode::Calc { model, .. } => {
            let table = crate::model::calc::project_table(model, &model.default_view);
            crate::model::calc::render_calc_table_html(&table, false, false)
        }
        BlockNode::Table {
            title,
            headers,
            rows,
            ..
        } => crate::model::lists::render_semantic_table_html(title.as_deref(), headers, rows),
        BlockNode::StructuredList { list, .. } => {
            let projected = crate::model::lists::project_list(list, None);
            crate::model::lists::render_list_table_html(&projected, false)
        }
        BlockNode::ThematicBreak { .. } => "<hr />\n".to_string(),
        BlockNode::PageBreak { .. } => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::InlineNode;

    #[test]
    fn contract_document_pagination_print_breaks_and_dl_window() {
        let mut doc = DocumentAst::new("Courrier Officiel", "fr");
        let aside_id = doc.alloc_id();
        doc.blocks.push(BlockNode::Aside {
            id: aside_id,
            kind: "destinataire-fenetre".into(),
            title: "Destinataire".into(),
            children: vec![InlineNode::Text {
                text: "M. Dupont\n10 rue de la Paix\n75002 PARIS".into(),
            }],
            visibility: Visibility::OnlyPrint,
        });
        doc.push_heading(1, "Objet : Résiliation", Some("NOTE_MINDMAP_PRIVEE".into()));
        doc.push_paragraph("Corps page 1.", Visibility::All);
        doc.push_heading_with_visibility(2, "BROUILLON_FLOTTANT", None, Visibility::OnlyMindMap);
        doc.push_paragraph("CONTENU_WEB_UNIQUEMENT", Visibility::OnlyWeb);
        doc.push_page_break(BreakTarget::Print);
        doc.push_paragraph("Corps page 2.", Visibility::All);

        let pages = paginate_document(&doc, PaperFormat::A4);
        assert_eq!(pages.len(), 2);
        assert!(
            pages[0]
                .dl_window_address
                .as_deref()
                .unwrap()
                .contains("75002 PARIS")
        );

        let html = render_paginated_document_html(&doc, PaperFormat::A4);
        assert!(html.contains("Page 1 / 2"));
        assert!(html.contains("Page 2 / 2"));
        assert!(html.contains("destinataire-fenetre"));
        assert!(!html.contains("NOTE_MINDMAP_PRIVEE"));
        assert!(!html.contains("BROUILLON_FLOTTANT"));
        assert!(!html.contains("CONTENU_WEB_UNIQUEMENT"));
    }
}
