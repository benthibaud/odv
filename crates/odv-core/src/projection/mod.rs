pub mod document;
pub mod epub;
pub mod mindmap;
pub mod presentation;
pub mod presenter_notes;

use crate::ast::{BlockNode, BreakTarget, DocumentAst, InlineNode, NodeId, ViewMode, Visibility};

pub(crate) fn plain_inlines(nodes: &[InlineNode]) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            InlineNode::Text { text } | InlineNode::Code { text } => out.push_str(text),
            InlineNode::Strong { children } | InlineNode::Emphasis { children } => {
                out.push_str(&plain_inlines(children));
            }
        }
    }
    out
}

pub fn is_visibility_allowed_in_mode(vis: Visibility, mode: ViewMode) -> bool {
    match (vis, mode) {
        (Visibility::All, _) => true,
        (Visibility::OnlyPrint, ViewMode::Document) => true,
        (Visibility::OnlyPrint, _) => false,
        (Visibility::OnlyWeb, ViewMode::Web) => true,
        (Visibility::OnlyWeb, _) => false,
        (Visibility::OnlyEpub, ViewMode::Epub) => true,
        (Visibility::OnlyEpub, _) => false,
        (Visibility::OnlySlide, ViewMode::Presentation) => true,
        (Visibility::OnlySlide, _) => false,
        (Visibility::OnlyMindMap, ViewMode::MindMap) => true,
        (Visibility::OnlyMindMap, _) => false,
    }
}

pub fn is_block_visible_in_mode(block: &BlockNode, mode: ViewMode) -> bool {
    if !is_visibility_allowed_in_mode(block.visibility(), mode) {
        return false;
    }
    match mode {
        ViewMode::MindMap => matches!(block, BlockNode::Heading { .. }),
        ViewMode::Presentation => {
            matches!(
                block,
                BlockNode::Heading { .. }
                    | BlockNode::List { .. }
                    | BlockNode::Blockquote { .. }
                    | BlockNode::Calc { .. }
                    | BlockNode::Table { .. }
                    | BlockNode::StructuredList { .. }
                    | BlockNode::PageBreak {
                        target: BreakTarget::Screen,
                        ..
                    }
            ) || block.visibility() == Visibility::OnlySlide
        }
        ViewMode::PresenterNotes | ViewMode::Epub | ViewMode::Web => {
            !matches!(block, BlockNode::PageBreak { .. })
        }
        ViewMode::Document => !matches!(
            block,
            BlockNode::PageBreak {
                target: BreakTarget::Screen,
                ..
            }
        ),
    }
}

pub fn visible_editable_block_ids(doc: &DocumentAst, mode: ViewMode) -> Vec<NodeId> {
    doc.blocks
        .iter()
        .filter(|b| {
            is_block_visible_in_mode(b, mode)
                && matches!(
                    b,
                    BlockNode::Heading { .. }
                        | BlockNode::Paragraph { .. }
                        | BlockNode::Blockquote { .. }
                        | BlockNode::List { .. }
                        | BlockNode::Aside { .. }
                        | BlockNode::Media { .. }
                        | BlockNode::Calc { .. }
                        | BlockNode::Table { .. }
                        | BlockNode::StructuredList { .. }
                        | BlockNode::ThematicBreak { .. }
                )
        })
        .map(|b| b.id())
        .collect()
}

/// Project a single `BlockNode::Calc` with an arbitrary read-only `PivotSpec` for the requested view.
/// Returns `None` if `calc_id` does not refer to a `Calc` block or if GDPR visibility excludes it.
pub fn project_calc_with_pivot(
    doc: &DocumentAst,
    calc_id: NodeId,
    pivot: &crate::model::calc::PivotSpec,
    mode: ViewMode,
) -> Option<String> {
    let block = doc.blocks.iter().find(|b| b.id() == calc_id)?;
    let BlockNode::Calc {
        model, visibility, ..
    } = block
    else {
        return None;
    };
    if !is_visibility_allowed_in_mode(*visibility, mode) {
        return None;
    }
    if mode == ViewMode::MindMap {
        return Some("<span class=\"mm-badge mm-calc\">fx</span>".to_string());
    }
    let table = crate::model::calc::project_table(model, pivot);
    let compact = matches!(mode, ViewMode::Presentation);
    let xhtml = matches!(mode, ViewMode::Epub);
    Some(crate::model::calc::render_calc_table_html(
        &table, compact, xhtml,
    ))
}

#[cfg(test)]
mod tests {
    use crate::ast::{BreakTarget, DocumentAst, Visibility};
    use crate::projection::document::{PaperFormat, render_paginated_document_html};
    use crate::projection::epub::export_epub_bytes;
    use crate::projection::mindmap::{MindMapStructure, project_mindmap_html};
    use crate::projection::presentation::{ScreenRatio, export_standalone_html};
    use crate::projection::presenter_notes::{
        project_presenter_notes, render_presenter_notes_view_html,
    };

    #[test]
    fn contract_projections_are_readonly_and_isolated_from_ast() {
        let mut doc = DocumentAst::new("Isolation Contract", "fr");
        doc.push_heading(1, "Vision", Some("Point clé diapo".into()));
        doc.push_paragraph("Discours détaillé orateur", Visibility::All);
        doc.push_list(
            false,
            vec!["Puce un".into(), "Puce deux".into()],
            Visibility::All,
        );
        doc.push_thematic_break();
        doc.push_paragraph("ADRESSE_CONFIDENTIELLE_RGPD", Visibility::OnlyPrint);
        doc.push_heading_with_visibility(2, "IDEE_CARTE_MENTALE", None, Visibility::OnlyMindMap);
        doc.push_paragraph("TEXTE_WEB_SEUL", Visibility::OnlyWeb);
        doc.push_page_break(BreakTarget::Print);

        let snapshot = doc.clone();

        let mm_html = project_mindmap_html(&doc, None, None, MindMapStructure::Balanced);
        assert!(mm_html.contains("Vision"));
        assert!(mm_html.contains("IDEE_CARTE_MENTALE"));
        assert!(!mm_html.contains("Discours détaillé"));
        assert!(!mm_html.contains("ADRESSE_CONFIDENTIELLE_RGPD"));

        let doc_html = render_paginated_document_html(&doc, PaperFormat::A4);
        assert!(doc_html.contains("ADRESSE_CONFIDENTIELLE_RGPD"));
        assert!(doc_html.contains("<ul>"));
        assert!(doc_html.contains("<hr />"));
        assert!(!doc_html.contains("IDEE_CARTE_MENTALE"));
        assert!(!doc_html.contains("TEXTE_WEB_SEUL"));

        let slide_html = export_standalone_html(&doc, ScreenRatio::Desktop16x9);
        assert!(slide_html.contains("Vision"));
        assert!(slide_html.contains("Point clé diapo"));
        assert!(!slide_html.contains("ADRESSE_CONFIDENTIELLE_RGPD"));
        assert!(!slide_html.contains("IDEE_CARTE_MENTALE"));

        let notes = project_presenter_notes(&doc);
        assert_eq!(notes.len(), 1);
        assert!(
            notes[0]
                .notes
                .iter()
                .any(|n| n.contains("Discours détaillé"))
        );
        assert!(notes[0].notes.iter().any(|n| n.contains("Puce un")));
        let notes_html = render_presenter_notes_view_html(&doc);
        assert!(notes_html.contains("Discours détaillé"));
        assert!(!notes_html.contains("ADRESSE_CONFIDENTIELLE_RGPD"));

        let epub_bytes = export_epub_bytes(&doc).expect("ePub export must succeed");
        assert!(craft_epub::is_epub(&epub_bytes));

        assert_eq!(doc, snapshot);
    }
}
