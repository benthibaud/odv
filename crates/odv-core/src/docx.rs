use craft_docx::DocxError;
use craft_opc::{LazyPackage, Limits as OpcLimits};
use craft_wordmodel::para::{
    COLUMN_BREAK, LINE_BREAK, NB_HYPHEN, NBSP, OBJ, PAGE_BREAK, SOFT_HYPHEN,
};
use craft_wordmodel::props::{CharProps, ParaProps};
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::{
    Block, Document as WordDocument, Paragraph as WordParagraph, Table as WordTable,
};
use thiserror::Error;

use crate::ast::{BlockNode, BreakTarget, DocumentAst, InlineNode, Visibility};
use crate::document_view::plain_inlines;

#[derive(Debug, Error)]
pub enum DocxImportError {
    #[error("OPC container error: {0}")]
    Opc(#[from] craft_opc::Error),
    #[error("DOCX parse error: {0}")]
    Docx(#[from] DocxError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocxImportReport {
    pub document: DocumentAst,
    pub stripped_local_styles: usize,
    pub stripped_unsupported_blocks: usize,
}

/// Unidirectional decontamination airlock for `.docx` files.
///
/// Validates the OPC container via `craft-opc`, parses OOXML into `craft-wordmodel`,
/// and strips all local formatting (fonts, sizes, colors, borders, spacing, alignment,
/// highlights, text effects) before injecting semantic nodes into `DocumentAst`.
pub fn import_docx_with_report(
    bytes: &[u8],
    default_language: &str,
) -> Result<DocxImportReport, DocxImportError> {
    let opc_limits = OpcLimits::new(20_000, 256 << 20, 2 << 30);
    let _pkg = LazyPackage::open(bytes, &opc_limits)?;
    let word_doc = craft_docx::read(bytes)?;

    let mut title = word_doc.core.title.trim().to_string();
    let mut doc = DocumentAst::new(
        if title.is_empty() {
            "Document DOCX"
        } else {
            &title
        },
        default_language,
    );
    doc.author = word_doc.core.creator.trim().to_string();

    let mut stripped_local_styles = 0usize;
    let mut stripped_unsupported_blocks = 0usize;
    let mut pending_list: Option<(bool, Vec<Vec<InlineNode>>)> = None;

    for block in &word_doc.body {
        match block.as_ref() {
            Block::Para(para) => {
                stripped_local_styles += count_para_local_overrides(&para.props);
                for run in &para.runs {
                    stripped_local_styles += count_char_local_overrides(&run.props);
                }

                let resolved_para = word_doc.styles.resolve_para(&para.props);
                if resolved_para.page_break_before && !doc.blocks.is_empty() {
                    flush_pending_list(&mut pending_list, &mut doc);
                    let id = doc.alloc_id();
                    doc.blocks.push(BlockNode::PageBreak {
                        id,
                        target: BreakTarget::Print,
                    });
                }

                let has_explicit_page_break = para.text.contains(PAGE_BREAK);
                let heading_level = detect_heading_level(
                    resolved_para.outline_level,
                    para.props.style.as_deref(),
                    &resolved_para.style,
                );
                let is_heading = heading_level.is_some();
                let inlines = extract_clean_inlines(&word_doc, para, is_heading);
                let plain = plain_inlines(&inlines);

                if plain.trim().is_empty() {
                    if has_explicit_page_break {
                        flush_pending_list(&mut pending_list, &mut doc);
                        let id = doc.alloc_id();
                        doc.blocks.push(BlockNode::PageBreak {
                            id,
                            target: BreakTarget::Print,
                        });
                    }
                    continue;
                }

                if let Some(level) = heading_level {
                    flush_pending_list(&mut pending_list, &mut doc);
                    if title.is_empty() && level == 1 {
                        title = plain.clone();
                        doc.title = plain;
                    }
                    let id = doc.alloc_id();
                    doc.blocks.push(BlockNode::Heading {
                        id,
                        level,
                        children: inlines,
                        note: None,
                        collapsed: false,
                        status: None,
                        visibility: Visibility::All,
                    });
                } else if let Some(num_ref) = resolved_para.numbering {
                    let ordered = is_ordered_list(&word_doc, num_ref.num, num_ref.level);
                    match &mut pending_list {
                        Some((current_ordered, items)) if *current_ordered == ordered => {
                            items.push(inlines);
                        }
                        Some(_) => {
                            flush_pending_list(&mut pending_list, &mut doc);
                            pending_list = Some((ordered, vec![inlines]));
                        }
                        None => {
                            pending_list = Some((ordered, vec![inlines]));
                        }
                    }
                } else {
                    flush_pending_list(&mut pending_list, &mut doc);
                    let id = doc.alloc_id();
                    if is_blockquote_style(para.props.style.as_deref(), &resolved_para.style) {
                        doc.blocks.push(BlockNode::Blockquote {
                            id,
                            children: inlines,
                            visibility: Visibility::All,
                        });
                    } else {
                        doc.blocks.push(BlockNode::Paragraph {
                            id,
                            children: inlines,
                            visibility: Visibility::All,
                        });
                    }
                }

                if has_explicit_page_break {
                    flush_pending_list(&mut pending_list, &mut doc);
                    let id = doc.alloc_id();
                    doc.blocks.push(BlockNode::PageBreak {
                        id,
                        target: BreakTarget::Print,
                    });
                }
            }
            Block::Table(table) => {
                flush_pending_list(&mut pending_list, &mut doc);
                stripped_unsupported_blocks += 1;
                extract_table_fallback_text(&word_doc, table, &mut doc, &mut stripped_local_styles);
            }
        }
    }

    flush_pending_list(&mut pending_list, &mut doc);

    if doc.blocks.is_empty() {
        doc.push_paragraph("", Visibility::All);
    }

    Ok(DocxImportReport {
        document: doc,
        stripped_local_styles,
        stripped_unsupported_blocks,
    })
}

/// Import a `.docx` file into a cleaned semantic `DocumentAst`.
pub fn import_docx_bytes(
    bytes: &[u8],
    default_language: &str,
) -> Result<DocumentAst, DocxImportError> {
    import_docx_with_report(bytes, default_language).map(|report| report.document)
}

fn flush_pending_list(pending: &mut Option<(bool, Vec<Vec<InlineNode>>)>, doc: &mut DocumentAst) {
    if let Some((ordered, items)) = pending.take()
        && !items.is_empty()
    {
        let id = doc.alloc_id();
        doc.blocks.push(BlockNode::List {
            id,
            ordered,
            items,
            visibility: Visibility::All,
        });
    }
}

fn extract_table_fallback_text(
    word_doc: &WordDocument,
    table: &WordTable,
    doc: &mut DocumentAst,
    stripped_local_styles: &mut usize,
) {
    for row in &table.rows {
        let mut row_inlines = Vec::new();
        for cell in &row.cells {
            for cell_block in &cell.blocks {
                if let Block::Para(para) = cell_block.as_ref() {
                    *stripped_local_styles += count_para_local_overrides(&para.props);
                    for run in &para.runs {
                        *stripped_local_styles += count_char_local_overrides(&run.props);
                    }
                    let inlines = extract_clean_inlines(word_doc, para, false);
                    if !plain_inlines(&inlines).trim().is_empty() {
                        if !row_inlines.is_empty() {
                            row_inlines.push(InlineNode::Text {
                                text: " — ".to_string(),
                            });
                        }
                        row_inlines.extend(inlines);
                    }
                }
            }
        }
        if !row_inlines.is_empty() {
            let id = doc.alloc_id();
            doc.blocks.push(BlockNode::Paragraph {
                id,
                children: row_inlines,
                visibility: Visibility::All,
            });
        }
    }
}

fn detect_heading_level(
    outline_level: Option<u8>,
    raw_style: Option<&str>,
    resolved_style: &str,
) -> Option<u8> {
    if let Some(lvl) = outline_level {
        return Some((lvl.saturating_add(1)).clamp(1, 5));
    }
    for candidate in [raw_style, Some(resolved_style)].into_iter().flatten() {
        let lower = candidate.trim().to_ascii_lowercase();
        if lower == "title" || lower == "titre" {
            return Some(1);
        }
        for prefix in ["heading ", "heading", "titre ", "titre"] {
            if let Some(rest) = lower.strip_prefix(prefix)
                && let Ok(n) = rest.trim().parse::<u8>()
            {
                return Some(n.clamp(1, 5));
            }
        }
    }
    None
}

fn is_ordered_list(word_doc: &WordDocument, num_id: u32, level: u8) -> bool {
    match word_doc.numbering.level(num_id, level) {
        Some(lvl) => lvl.format != NumFormat::Bullet,
        None => false,
    }
}

fn is_blockquote_style(raw_style: Option<&str>, resolved_style: &str) -> bool {
    [raw_style, Some(resolved_style)]
        .into_iter()
        .flatten()
        .any(|s| {
            let lower = s.to_ascii_lowercase();
            lower.contains("quote") || lower.contains("citation")
        })
}

fn extract_clean_inlines(
    word_doc: &WordDocument,
    para: &WordParagraph,
    is_heading: bool,
) -> Vec<InlineNode> {
    let base_char = word_doc
        .styles
        .resolve_char(para.props.style.as_deref(), &CharProps::default());
    let mut out = Vec::new();

    for (range, run_props) in para.run_ranges() {
        if run_props.del.is_some() {
            continue;
        }
        let Some(slice) = para.text.get(range) else {
            continue;
        };
        let cleaned = clean_word_text(slice);
        if cleaned.is_empty() {
            continue;
        }

        let resolved = word_doc
            .styles
            .resolve_char(para.props.style.as_deref(), run_props);

        let is_code = is_code_run(run_props, &resolved.font);
        let is_bold = if is_heading {
            run_props.bold == Some(true) && !base_char.bold
        } else {
            resolved.bold
        };
        let is_italic = if is_heading {
            run_props.italic == Some(true) && !base_char.italic
        } else {
            resolved.italic
        };

        push_clean_inline(&mut out, cleaned, is_bold, is_italic, is_code);
    }

    if out.is_empty() {
        out.push(InlineNode::Text {
            text: String::new(),
        });
    }
    out
}

fn clean_word_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            OBJ | PAGE_BREAK | COLUMN_BREAK | SOFT_HYPHEN => {}
            LINE_BREAK => out.push('\n'),
            NBSP => out.push(' '),
            NB_HYPHEN => out.push('-'),
            '\t' => out.push(' '),
            c if c.is_control() && c != '\n' => {}
            c => out.push(c),
        }
    }
    out
}

fn is_code_run(run_props: &CharProps, resolved_font: &str) -> bool {
    if let Some(style) = &run_props.style {
        let lower = style.to_ascii_lowercase();
        if lower.contains("code") || lower.contains("verbatim") || lower.contains("mono") {
            return true;
        }
    }
    let font_lower = resolved_font.to_ascii_lowercase();
    font_lower.contains("mono")
        || font_lower.contains("consolas")
        || font_lower.contains("courier")
        || font_lower.contains("fira code")
        || font_lower.contains("jetbrains")
        || font_lower.contains("menlo")
}

fn push_clean_inline(
    out: &mut Vec<InlineNode>,
    text: String,
    bold: bool,
    italic: bool,
    code: bool,
) {
    if code {
        if let Some(InlineNode::Code { text: prev }) = out.last_mut() {
            prev.push_str(&text);
        } else {
            out.push(InlineNode::Code { text });
        }
        return;
    }

    let leaf = InlineNode::Text { text };
    let node = match (bold, italic) {
        (true, true) => InlineNode::Strong {
            children: vec![InlineNode::Emphasis {
                children: vec![leaf],
            }],
        },
        (true, false) => InlineNode::Strong {
            children: vec![leaf],
        },
        (false, true) => InlineNode::Emphasis {
            children: vec![leaf],
        },
        (false, false) => leaf,
    };
    out.push(node);
}

fn count_para_local_overrides(p: &ParaProps) -> usize {
    let mut count = 0usize;
    if p.align.is_some() {
        count += 1;
    }
    if p.shading.is_some() {
        count += 1;
    }
    if p.borders.is_some() {
        count += 1;
    }
    if p.indent_left.is_some() || p.indent_right.is_some() || p.indent_first.is_some() {
        count += 1;
    }
    if p.space_before.is_some() || p.space_after.is_some() {
        count += 1;
    }
    if p.line_spacing.is_some() {
        count += 1;
    }
    if p.drop_cap.is_some() {
        count += 1;
    }
    if p.frame.is_some() {
        count += 1;
    }
    count
}

fn count_char_local_overrides(c: &CharProps) -> usize {
    let mut count = 0usize;
    if c.font.is_some() {
        count += 1;
    }
    if c.size.is_some() {
        count += 1;
    }
    if c.color.is_some() {
        count += 1;
    }
    if c.highlight.is_some() {
        count += 1;
    }
    if c.shading.is_some() {
        count += 1;
    }
    if c.underline.is_some() {
        count += 1;
    }
    if c.strike.is_some() || c.double_strike.is_some() {
        count += 1;
    }
    if c.border.is_some() {
        count += 1;
    }
    if c.text_effects.is_some() {
        count += 1;
    }
    if c.caps.is_some() || c.small_caps.is_some() {
        count += 1;
    }
    count
}
