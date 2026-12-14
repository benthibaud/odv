pub mod afm;
pub mod hyphen;

use crate::ast::BlockNode;
use crate::layout::afm::{PdfFont, wrap_text_afm_for_lang};
use crate::projection::plain_inlines;

pub const MM_TO_PT: f32 = 72.0 / 25.4;
pub const PAGE_MARGIN_X_MM: f32 = 20.0;
pub const PAGE_MARGIN_X_PT: f32 = PAGE_MARGIN_X_MM * MM_TO_PT;
pub const PAGE_PADDING_TOP_MM: f32 = 12.0;
pub const PAGE_PADDING_BOTTOM_MM: f32 = 14.0;
pub const PAGE_SHEET_GAP_PT: f32 = 28.0;
pub const TOP_CONTENT_OFFSET_PT: f32 = PAGE_MARGIN_X_PT + 10.0;
pub const VERTICAL_CHROME_PT: f32 = 122.0;
pub const HEADER_Y_FROM_TOP_PT: f32 = 32.0;
pub const FOOTER_Y_FROM_BOTTOM_PT: f32 = 30.0;

pub const DL_WINDOW_MARGIN_LEFT_MM: f32 = 85.0;
pub const DL_WINDOW_X_PT: f32 = (PAGE_MARGIN_X_MM + DL_WINDOW_MARGIN_LEFT_MM) * MM_TO_PT;
pub const DL_WINDOW_Y_FROM_TOP_PT: f32 = 48.0 * MM_TO_PT;
pub const DL_WINDOW_CLEARANCE_PT: f32 = 170.0;
pub const DL_WINDOW_LINE_HEIGHT_PT: f32 = 15.0;

pub const HEADING_LINE_HEIGHT_RATIO: f32 = 1.3;
pub const H1_FONT_SIZE_PT: f32 = 20.0;
pub const H2_FONT_SIZE_PT: f32 = 16.0;
pub const H3_FONT_SIZE_PT: f32 = 13.5;
pub const H4_FONT_SIZE_PT: f32 = 12.0;
pub const BODY_FONT_SIZE_PT: f32 = 11.0;
pub const BODY_LINE_HEIGHT_PT: f32 = 15.0;
pub const BLOCK_SPACING_AFTER_PT: f32 = 6.0;
pub const BLOCKQUOTE_FONT_SIZE_PT: f32 = 10.5;
pub const BLOCKQUOTE_LINE_HEIGHT_PT: f32 = 14.5;
pub const BLOCKQUOTE_INDENT_PT: f32 = 16.0;
pub const ASIDE_FONT_SIZE_PT: f32 = 10.5;
pub const ASIDE_LINE_HEIGHT_PT: f32 = 14.5;
pub const ASIDE_TITLE_FONT_SIZE_PT: f32 = 11.0;
pub const ASIDE_TITLE_LINE_HEIGHT_PT: f32 = 15.0;
pub const ASIDE_PADDING_X_PT: f32 = 10.0;
pub const ASIDE_SPACING_AFTER_PT: f32 = 8.0;
pub const LIST_INDENT_PT: f32 = 12.0;
pub const HR_MARGIN_Y_PT: f32 = 7.0;
pub const CHROME_FONT_SIZE_PT: f32 = 9.0;
pub const CHROME_LINE_HEIGHT_PT: f32 = 12.0;
pub const MEDIA_HEIGHT_PT: f32 = 132.0;
pub const MEDIA_SPACING_AFTER_PT: f32 = 8.0;

pub const TABLE_MARGIN_BOTTOM_PT: f32 = 8.0;
pub const TABLE_TITLE_FONT_SIZE_PT: f32 = 11.0;
pub const TABLE_TITLE_LINE_HEIGHT_PT: f32 = 15.0;
pub const TABLE_TITLE_MARGIN_BOTTOM_PT: f32 = 4.0;
pub const TABLE_CELL_FONT_SIZE_PT: f32 = 10.0;
pub const TABLE_CELL_LINE_HEIGHT_PT: f32 = 13.5;
pub const TABLE_CELL_PADDING_Y_PT: f32 = 4.0;
pub const TABLE_CELL_PADDING_X_PT: f32 = 6.0;
pub const TABLE_BORDER_PT: f32 = 1.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaperFormat {
    A4,
    Letter,
}

impl PaperFormat {
    pub fn dimensions_pt(self) -> (f32, f32) {
        match self {
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
        }
    }

    pub fn content_width_pt(self) -> f32 {
        self.dimensions_pt().0 - 2.0 * PAGE_MARGIN_X_PT
    }

    pub fn printable_height_pt(self) -> f32 {
        self.dimensions_pt().1 - VERTICAL_CHROME_PT
    }

    pub fn css_class(self) -> &'static str {
        match self {
            Self::A4 => "paper-a4",
            Self::Letter => "paper-letter",
        }
    }
}

/// Generate `:root` CSS custom properties for Document view from `PaperFormat` and `layout` constants.
pub fn document_layout_css_vars() -> String {
    let (a4_w, a4_h) = PaperFormat::A4.dimensions_pt();
    let a4_body = PaperFormat::A4.printable_height_pt();
    let (letter_w, letter_h) = PaperFormat::Letter.dimensions_pt();
    let letter_body = PaperFormat::Letter.printable_height_pt();

    format!(
        ":root {{\n\
         \x20   --paper-a4-width: {a4_w:.2}pt;\n\
         \x20   --paper-a4-height: {a4_h:.2}pt;\n\
         \x20   --paper-a4-body-min-height: {a4_body:.2}pt;\n\
         \x20   --paper-letter-width: {letter_w:.2}pt;\n\
         \x20   --paper-letter-height: {letter_h:.2}pt;\n\
         \x20   --paper-letter-body-min-height: {letter_body:.2}pt;\n\
         \x20   --paper-margin-x: {PAGE_MARGIN_X_PT:.2}pt;\n\
         \x20   --paper-padding-top: {PAGE_PADDING_TOP_MM:.2}mm;\n\
         \x20   --paper-padding-bottom: {PAGE_PADDING_BOTTOM_MM:.2}mm;\n\
         \x20   --paper-sheet-gap: {PAGE_SHEET_GAP_PT:.2}pt;\n\
         \x20   --paper-dl-margin-left: {DL_WINDOW_MARGIN_LEFT_MM:.2}mm;\n\
         \x20   --doc-body-size: {BODY_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-body-line-height: {BODY_LINE_HEIGHT_PT:.2}pt;\n\
         \x20   --doc-block-gap: {BLOCK_SPACING_AFTER_PT:.2}pt;\n\
         \x20   --doc-list-indent: {LIST_INDENT_PT:.2}pt;\n\
         \x20   --doc-h1-size: {H1_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-h1-line-height: {:.2}pt;\n\
         \x20   --doc-h2-size: {H2_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-h2-line-height: {:.2}pt;\n\
         \x20   --doc-h3-size: {H3_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-h3-line-height: {:.2}pt;\n\
         \x20   --doc-h4-size: {H4_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-h4-line-height: {:.2}pt;\n\
         \x20   --doc-quote-size: {BLOCKQUOTE_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-quote-line-height: {BLOCKQUOTE_LINE_HEIGHT_PT:.2}pt;\n\
         \x20   --doc-quote-indent: {BLOCKQUOTE_INDENT_PT:.2}pt;\n\
         \x20   --doc-aside-size: {ASIDE_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-aside-line-height: {ASIDE_LINE_HEIGHT_PT:.2}pt;\n\
         \x20   --doc-aside-title-size: {ASIDE_TITLE_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-aside-title-line-height: {ASIDE_TITLE_LINE_HEIGHT_PT:.2}pt;\n\
         \x20   --doc-aside-pad-x: {ASIDE_PADDING_X_PT:.2}pt;\n\
         \x20   --doc-aside-gap: {ASIDE_SPACING_AFTER_PT:.2}pt;\n\
         \x20   --doc-chrome-size: {CHROME_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-chrome-line-height: {CHROME_LINE_HEIGHT_PT:.2}pt;\n\
         \x20   --doc-hr-margin-y: {HR_MARGIN_Y_PT:.2}pt;\n\
         \x20   --doc-table-margin-bottom: {TABLE_MARGIN_BOTTOM_PT:.2}pt;\n\
         \x20   --doc-table-title-size: {TABLE_TITLE_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-table-title-line-height: {TABLE_TITLE_LINE_HEIGHT_PT:.2}pt;\n\
         \x20   --doc-table-title-gap: {TABLE_TITLE_MARGIN_BOTTOM_PT:.2}pt;\n\
         \x20   --doc-table-cell-size: {TABLE_CELL_FONT_SIZE_PT:.2}pt;\n\
         \x20   --doc-table-cell-line-height: {TABLE_CELL_LINE_HEIGHT_PT:.2}pt;\n\
         \x20   --doc-table-cell-pad-y: {TABLE_CELL_PADDING_Y_PT:.2}pt;\n\
         \x20   --doc-table-cell-pad-x: {TABLE_CELL_PADDING_X_PT:.2}pt;\n\
         \x20   --doc-table-border: {TABLE_BORDER_PT:.2}pt;\n\
         }}\n",
        H1_FONT_SIZE_PT * HEADING_LINE_HEIGHT_RATIO,
        H2_FONT_SIZE_PT * HEADING_LINE_HEIGHT_RATIO,
        H3_FONT_SIZE_PT * HEADING_LINE_HEIGHT_RATIO,
        H4_FONT_SIZE_PT * HEADING_LINE_HEIGHT_RATIO,
    )
}

/// Prepend generated layout CSS variables to `base_css` (`styles/document.css`).
pub fn build_document_stylesheet(base_css: &str) -> String {
    format!("{}\n{base_css}", document_layout_css_vars())
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableCellLayout {
    pub x_pt: f32,
    pub width_pt: f32,
    pub lines: Vec<String>,
    pub font: PdfFont,
    pub font_size_pt: f32,
    pub align_right: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MeasuredLineKind {
    Text {
        font: PdfFont,
        font_size_pt: f32,
        color: (f32, f32, f32),
        text: String,
    },
    HorizontalRule {
        width_pt: f32,
        color: (f32, f32, f32),
    },
    Media {
        media_id: String,
        alt: String,
        paper_url: Option<String>,
        height_pt: f32,
    },
    TableRow {
        cells: Vec<TableCellLayout>,
        row_height_pt: f32,
        bg_color: Option<(f32, f32, f32)>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeasuredLine {
    pub x_pt: f32,
    pub advance_y_pt: f32,
    pub kind: MeasuredLineKind,
}

/// Single source of truth for block layout shared by screen pagination and PDF export.
pub fn layout_block(block: &BlockNode, paper: PaperFormat) -> Vec<MeasuredLine> {
    layout_block_for_lang(block, paper, None)
}

/// Language-aware block layout shared by screen pagination and PDF export (enables FR/EN hyphenation).
pub fn layout_block_for_lang(
    block: &BlockNode,
    paper: PaperFormat,
    language: Option<&str>,
) -> Vec<MeasuredLine> {
    let margin = PAGE_MARGIN_X_PT;
    let max_w = paper.content_width_pt();

    match block {
        BlockNode::Heading {
            level, children, ..
        } => {
            let size = match level {
                1 => H1_FONT_SIZE_PT,
                2 => H2_FONT_SIZE_PT,
                3 => H3_FONT_SIZE_PT,
                _ => H4_FONT_SIZE_PT,
            };
            push_wrapped_lines(
                &plain_inlines(children),
                WrapStyle {
                    max_width_pt: max_w,
                    font: PdfFont::HelveticaBold,
                    font_size_pt: size,
                    line_height_pt: size * HEADING_LINE_HEIGHT_RATIO,
                    spacing_after_pt: BLOCK_SPACING_AFTER_PT,
                    x_pt: margin,
                    color: (0.11, 0.30, 0.85),
                },
                language,
            )
        }
        BlockNode::Paragraph { children, .. } => push_wrapped_lines(
            &plain_inlines(children),
            WrapStyle {
                max_width_pt: max_w,
                font: PdfFont::Helvetica,
                font_size_pt: BODY_FONT_SIZE_PT,
                line_height_pt: BODY_LINE_HEIGHT_PT,
                spacing_after_pt: BLOCK_SPACING_AFTER_PT,
                x_pt: margin,
                color: (0.12, 0.14, 0.16),
            },
            language,
        ),
        BlockNode::Blockquote { children, .. } => push_wrapped_lines(
            &plain_inlines(children),
            WrapStyle {
                max_width_pt: (max_w - BLOCKQUOTE_INDENT_PT - 2.0).max(40.0),
                font: PdfFont::Helvetica,
                font_size_pt: BLOCKQUOTE_FONT_SIZE_PT,
                line_height_pt: BLOCKQUOTE_LINE_HEIGHT_PT,
                spacing_after_pt: BLOCK_SPACING_AFTER_PT,
                x_pt: margin + BLOCKQUOTE_INDENT_PT,
                color: (0.30, 0.34, 0.40),
            },
            language,
        ),
        BlockNode::Aside {
            title, children, ..
        } => {
            let inner_w = (max_w - 2.0 * ASIDE_PADDING_X_PT).max(40.0);
            let mut lines = push_wrapped_lines(
                title,
                WrapStyle {
                    max_width_pt: inner_w,
                    font: PdfFont::HelveticaBold,
                    font_size_pt: ASIDE_TITLE_FONT_SIZE_PT,
                    line_height_pt: ASIDE_TITLE_LINE_HEIGHT_PT,
                    spacing_after_pt: 0.0,
                    x_pt: margin + ASIDE_PADDING_X_PT,
                    color: (0.11, 0.30, 0.85),
                },
                language,
            );
            lines.extend(push_wrapped_lines(
                &plain_inlines(children),
                WrapStyle {
                    max_width_pt: inner_w,
                    font: PdfFont::Helvetica,
                    font_size_pt: ASIDE_FONT_SIZE_PT,
                    line_height_pt: ASIDE_LINE_HEIGHT_PT,
                    spacing_after_pt: ASIDE_SPACING_AFTER_PT,
                    x_pt: margin + ASIDE_PADDING_X_PT,
                    color: (0.12, 0.14, 0.16),
                },
                language,
            ));
            lines
        }
        BlockNode::List { ordered, items, .. } => {
            let mut lines = Vec::new();
            let inner_w = (max_w - LIST_INDENT_PT - 2.0).max(40.0);
            for (idx, item) in items.iter().enumerate() {
                let prefix = if *ordered {
                    format!("{}. ", idx + 1)
                } else {
                    "• ".to_string()
                };
                let line_text = format!("{prefix}{}", plain_inlines(item));
                lines.extend(push_wrapped_lines(
                    &line_text,
                    WrapStyle {
                        max_width_pt: inner_w,
                        font: PdfFont::Helvetica,
                        font_size_pt: BODY_FONT_SIZE_PT,
                        line_height_pt: BODY_LINE_HEIGHT_PT,
                        spacing_after_pt: 0.0,
                        x_pt: margin + LIST_INDENT_PT,
                        color: (0.12, 0.14, 0.16),
                    },
                    language,
                ));
            }
            if let Some(last) = lines.last_mut() {
                last.advance_y_pt += BLOCK_SPACING_AFTER_PT;
            }
            lines
        }
        BlockNode::ThematicBreak { .. } => vec![MeasuredLine {
            x_pt: margin,
            advance_y_pt: 2.0 * HR_MARGIN_Y_PT,
            kind: MeasuredLineKind::HorizontalRule {
                width_pt: max_w,
                color: (0.82, 0.84, 0.87),
            },
        }],
        BlockNode::Media {
            media_id,
            alt,
            paper_url,
            ..
        } => {
            vec![MeasuredLine {
                x_pt: margin,
                advance_y_pt: MEDIA_HEIGHT_PT + MEDIA_SPACING_AFTER_PT,
                kind: MeasuredLineKind::Media {
                    media_id: media_id.clone(),
                    alt: alt.clone(),
                    paper_url: paper_url.clone(),
                    height_pt: MEDIA_HEIGHT_PT,
                },
            }]
        }
        BlockNode::Calc { model, .. } => {
            let table = crate::model::calc::project_table(model, &model.default_view);
            let mut table_rows = Vec::new();
            if !table.row_header_labels.is_empty() || !table.col_headers.is_empty() {
                let mut hdr_cells = Vec::new();
                for rh in &table.row_header_labels {
                    hdr_cells.push((rh.clone(), true, false));
                }
                for ch in &table.col_headers {
                    hdr_cells.push((ch.clone(), true, false));
                }
                table_rows.push(TableRowInput {
                    cells: hdr_cells,
                    bg_color: Some((0.97, 0.98, 0.99)),
                    span_full_width: false,
                });
            }
            for row in &table.rows {
                let mut row_cells = Vec::new();
                for lbl in &row.labels {
                    row_cells.push((lbl.clone(), true, false));
                }
                for cell in &row.cells {
                    row_cells.push((cell.text.clone(), row.is_total, cell.numeric));
                }
                table_rows.push(TableRowInput {
                    cells: row_cells,
                    bg_color: if row.is_total {
                        Some((0.95, 0.96, 0.98))
                    } else {
                        None
                    },
                    span_full_width: false,
                });
            }
            let title = (!table.title.trim().is_empty()).then_some(table.title.as_str());
            layout_table_block(
                TableBlockInput {
                    title,
                    pre_note: table.unit_note.as_deref(),
                    rows: table_rows,
                    post_note: table.equation_latex.as_deref(),
                    fallback_title: &model.title,
                },
                margin,
                max_w,
                language,
            )
        }
        BlockNode::Table {
            title,
            headers,
            rows,
            ..
        } => {
            let mut table_rows = Vec::new();
            if !headers.is_empty() {
                table_rows.push(TableRowInput {
                    cells: headers.iter().map(|h| (h.clone(), true, false)).collect(),
                    bg_color: Some((0.97, 0.98, 0.99)),
                    span_full_width: false,
                });
            }
            for row in rows {
                table_rows.push(TableRowInput {
                    cells: row.iter().map(|c| (c.clone(), false, false)).collect(),
                    bg_color: None,
                    span_full_width: false,
                });
            }
            let clean_title = title.as_deref().map(str::trim).filter(|t| !t.is_empty());
            layout_table_block(
                TableBlockInput {
                    title: clean_title,
                    pre_note: None,
                    rows: table_rows,
                    post_note: None,
                    fallback_title: clean_title.unwrap_or("Table"),
                },
                margin,
                max_w,
                language,
            )
        }
        BlockNode::StructuredList { list, .. } => {
            let projected = crate::model::lists::project_list(list, None);
            let mut table_rows = Vec::new();
            if !projected.columns.is_empty() {
                table_rows.push(TableRowInput {
                    cells: projected
                        .columns
                        .iter()
                        .map(|c| (c.label.clone(), true, false))
                        .collect(),
                    bg_color: Some((0.97, 0.98, 0.99)),
                    span_full_width: false,
                });
            }
            for group in &projected.groups {
                if let Some(label) = &group.group_label {
                    table_rows.push(TableRowInput {
                        cells: vec![(label.clone(), true, false)],
                        bg_color: Some((0.93, 0.95, 0.97)),
                        span_full_width: true,
                    });
                }
                for row in &group.rows {
                    let row_cells = row
                        .cells
                        .iter()
                        .enumerate()
                        .map(|(idx, cell)| {
                            let align_right = projected.columns.get(idx).is_some_and(|c| {
                                matches!(
                                    c.col_type,
                                    crate::model::lists::ColumnType::Number
                                        | crate::model::lists::ColumnType::Currency
                                )
                            });
                            (cell.clone(), false, align_right)
                        })
                        .collect();
                    table_rows.push(TableRowInput {
                        cells: row_cells,
                        bg_color: None,
                        span_full_width: false,
                    });
                }
            }
            if projected.matched_records == 0 {
                table_rows.push(TableRowInput {
                    cells: vec![("—".to_string(), false, false)],
                    bg_color: None,
                    span_full_width: true,
                });
            }
            let clean_title =
                (!projected.title.trim().is_empty()).then_some(projected.title.as_str());
            layout_table_block(
                TableBlockInput {
                    title: clean_title,
                    pre_note: None,
                    rows: table_rows,
                    post_note: None,
                    fallback_title: &list.title,
                },
                margin,
                max_w,
                language,
            )
        }
        BlockNode::PageBreak { .. } => Vec::new(),
    }
}

/// Total vertical height in points consumed by `block` on `paper`.
pub fn block_height_pt(block: &BlockNode, paper: PaperFormat) -> f32 {
    block_height_pt_for_lang(block, paper, None)
}

/// Language-aware vertical height in points consumed by `block` on `paper`.
pub fn block_height_pt_for_lang(
    block: &BlockNode,
    paper: PaperFormat,
    language: Option<&str>,
) -> f32 {
    layout_block_for_lang(block, paper, language)
        .iter()
        .map(|l| l.advance_y_pt)
        .sum()
}

struct WrapStyle {
    max_width_pt: f32,
    font: PdfFont,
    font_size_pt: f32,
    line_height_pt: f32,
    spacing_after_pt: f32,
    x_pt: f32,
    color: (f32, f32, f32),
}

fn push_wrapped_lines(text: &str, style: WrapStyle, language: Option<&str>) -> Vec<MeasuredLine> {
    let wrapped = wrap_text_afm_for_lang(
        text,
        style.max_width_pt,
        style.font,
        style.font_size_pt,
        language,
    );
    let mut lines: Vec<MeasuredLine> = wrapped
        .into_iter()
        .map(|line_text| MeasuredLine {
            x_pt: style.x_pt,
            advance_y_pt: style.line_height_pt,
            kind: MeasuredLineKind::Text {
                font: style.font,
                font_size_pt: style.font_size_pt,
                color: style.color,
                text: line_text,
            },
        })
        .collect();
    if let Some(last) = lines.last_mut() {
        last.advance_y_pt += style.spacing_after_pt;
    }
    lines
}

struct TableRowInput {
    cells: Vec<(String, bool, bool)>,
    bg_color: Option<(f32, f32, f32)>,
    span_full_width: bool,
}

struct TableBlockInput<'a> {
    title: Option<&'a str>,
    pre_note: Option<&'a str>,
    rows: Vec<TableRowInput>,
    post_note: Option<&'a str>,
    fallback_title: &'a str,
}

fn layout_table_block(
    input: TableBlockInput<'_>,
    margin: f32,
    max_w: f32,
    language: Option<&str>,
) -> Vec<MeasuredLine> {
    let mut out = Vec::new();

    if let Some(title) = input.title {
        out.extend(push_wrapped_lines(
            title,
            WrapStyle {
                max_width_pt: max_w,
                font: PdfFont::HelveticaBold,
                font_size_pt: TABLE_TITLE_FONT_SIZE_PT,
                line_height_pt: TABLE_TITLE_LINE_HEIGHT_PT,
                spacing_after_pt: TABLE_TITLE_MARGIN_BOTTOM_PT,
                x_pt: margin,
                color: (0.08, 0.10, 0.14),
            },
            language,
        ));
    }

    if let Some(note) = input.pre_note.map(str::trim).filter(|s| !s.is_empty()) {
        out.extend(push_wrapped_lines(
            note,
            WrapStyle {
                max_width_pt: max_w,
                font: PdfFont::Helvetica,
                font_size_pt: TABLE_CELL_FONT_SIZE_PT,
                line_height_pt: TABLE_CELL_LINE_HEIGHT_PT,
                spacing_after_pt: TABLE_TITLE_MARGIN_BOTTOM_PT,
                x_pt: margin,
                color: (0.30, 0.34, 0.40),
            },
            language,
        ));
    }

    let num_cols = input
        .rows
        .iter()
        .filter(|r| !r.span_full_width)
        .map(|r| r.cells.len())
        .max()
        .unwrap_or(1)
        .max(1);
    let col_w = max_w / num_cols as f32;

    for row in input.rows {
        let mut cell_layouts = Vec::new();
        if row.span_full_width {
            let (text, bold, align_right) = row
                .cells
                .first()
                .cloned()
                .unwrap_or_else(|| (String::new(), false, false));
            let font = if bold {
                PdfFont::HelveticaBold
            } else {
                PdfFont::Helvetica
            };
            let inner_w = (max_w - 2.0 * TABLE_CELL_PADDING_X_PT).max(20.0);
            let lines =
                wrap_text_afm_for_lang(&text, inner_w, font, TABLE_CELL_FONT_SIZE_PT, language);
            cell_layouts.push(TableCellLayout {
                x_pt: margin,
                width_pt: max_w,
                lines,
                font,
                font_size_pt: TABLE_CELL_FONT_SIZE_PT,
                align_right,
            });
        } else {
            let inner_w = (col_w - 2.0 * TABLE_CELL_PADDING_X_PT).max(20.0);
            for col_idx in 0..num_cols {
                let (text, bold, align_right) = row
                    .cells
                    .get(col_idx)
                    .cloned()
                    .unwrap_or_else(|| (String::new(), false, false));
                let font = if bold {
                    PdfFont::HelveticaBold
                } else {
                    PdfFont::Helvetica
                };
                let lines =
                    wrap_text_afm_for_lang(&text, inner_w, font, TABLE_CELL_FONT_SIZE_PT, language);
                cell_layouts.push(TableCellLayout {
                    x_pt: margin + (col_idx as f32) * col_w,
                    width_pt: col_w,
                    lines,
                    font,
                    font_size_pt: TABLE_CELL_FONT_SIZE_PT,
                    align_right,
                });
            }
        }

        let max_lines = cell_layouts
            .iter()
            .map(|c| c.lines.len().max(1))
            .max()
            .unwrap_or(1);
        let row_height_pt = (max_lines as f32) * TABLE_CELL_LINE_HEIGHT_PT
            + 2.0 * TABLE_CELL_PADDING_Y_PT
            + TABLE_BORDER_PT;

        out.push(MeasuredLine {
            x_pt: margin,
            advance_y_pt: row_height_pt,
            kind: MeasuredLineKind::TableRow {
                cells: cell_layouts,
                row_height_pt,
                bg_color: row.bg_color,
            },
        });
    }

    if let Some(eq) = input.post_note.map(str::trim).filter(|s| !s.is_empty()) {
        out.extend(push_wrapped_lines(
            eq,
            WrapStyle {
                max_width_pt: max_w,
                font: PdfFont::Helvetica,
                font_size_pt: TABLE_CELL_FONT_SIZE_PT,
                line_height_pt: TABLE_CELL_LINE_HEIGHT_PT,
                spacing_after_pt: 0.0,
                x_pt: margin,
                color: (0.12, 0.14, 0.16),
            },
            language,
        ));
    }

    if let Some(last) = out.last_mut() {
        last.advance_y_pt += TABLE_MARGIN_BOTTOM_PT;
    } else {
        out.push(MeasuredLine {
            x_pt: margin,
            advance_y_pt: TABLE_TITLE_LINE_HEIGHT_PT + TABLE_MARGIN_BOTTOM_PT,
            kind: MeasuredLineKind::Text {
                text: input.fallback_title.to_string(),
                font: PdfFont::HelveticaBold,
                font_size_pt: TABLE_TITLE_FONT_SIZE_PT,
                color: (0.08, 0.10, 0.14),
            },
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{NodeId, Visibility};
    use crate::model::calc::{CalcModel, CalcScalar, Coord};
    use crate::model::lists::{
        ColumnType, ListViewSpec, StructuredList, TypedColumn, TypedRecord, TypedValue,
    };
    use std::collections::BTreeMap;

    #[test]
    fn contract_document_css_uses_generated_vars_without_duplicate_metrics() {
        let vars = document_layout_css_vars();
        assert!(vars.contains("--paper-a4-width: 595.28pt;"));
        assert!(vars.contains("--paper-a4-body-min-height: 719.89pt;"));
        assert!(vars.contains("--paper-letter-width: 612.00pt;"));
        assert!(vars.contains("--paper-letter-body-min-height: 670.00pt;"));
        assert!(vars.contains("--doc-body-size: 11.00pt;"));
        assert!(vars.contains("--doc-table-cell-size: 10.00pt;"));

        let base_css = include_str!("../../../../styles/document.css");
        for required_var in [
            "var(--paper-a4-width)",
            "var(--paper-a4-body-min-height)",
            "var(--paper-letter-width)",
            "var(--paper-letter-body-min-height)",
            "var(--doc-body-size)",
            "var(--doc-h1-size)",
            "var(--doc-table-cell-size)",
            "var(--doc-table-cell-pad-y)",
        ] {
            assert!(
                base_css.contains(required_var),
                "styles/document.css must reference `{required_var}`"
            );
        }
        for forbidden_literal in [
            "210mm", "297mm", "215.9mm", "279.4mm", "719.89pt", "670pt", "85mm",
        ] {
            assert!(
                !base_css.contains(forbidden_literal),
                "styles/document.css must not duplicate `{forbidden_literal}`"
            );
        }
    }

    #[test]
    fn contract_table_calc_and_structured_list_heights_reflect_wrapping_and_padding() {
        let short_table = BlockNode::Table {
            id: NodeId(1),
            title: Some("Budget".into()),
            headers: vec!["Poste".into(), "Montant".into()],
            rows: vec![vec!["A".into(), "10".into()], vec!["B".into(), "20".into()]],
            visibility: Visibility::All,
        };
        let long_table = BlockNode::Table {
            id: NodeId(2),
            title: Some("Budget".into()),
            headers: vec!["Poste".into(), "Montant".into()],
            rows: vec![
                vec![
                    "Description particulièrement détaillée qui dépasse la largeur d'une colonne et doit provoquer un retour à la ligne multiple dans la cellule".into(),
                    "10".into(),
                ],
                vec!["B".into(), "20".into()],
            ],
            visibility: Visibility::All,
        };

        let short_h = block_height_pt_for_lang(&short_table, PaperFormat::A4, Some("fr"));
        let long_h = block_height_pt_for_lang(&long_table, PaperFormat::A4, Some("fr"));
        assert!(
            long_h > short_h + 20.0,
            "wrapped table height ({long_h}) must significantly exceed single-line table ({short_h})"
        );
        // Header + 2 rows + title + padding must exceed raw 15pt * 4 summary lines
        assert!(
            short_h > 70.0,
            "table height ({short_h}) must include cell padding and borders"
        );

        let mut model = CalcModel::new("c1", "Synthèse");
        model.add_dimension("Trimestre", ["T1", "T2"]);
        model.add_input_metric("Ventes", ["Trimestre"], Some("#,##0"), Some("EUR"));
        model.set_input_value(
            "Ventes",
            Coord(BTreeMap::from([("Trimestre".into(), "T1".into())])),
            CalcScalar::number(100.0),
        );
        model.set_input_value(
            "Ventes",
            Coord(BTreeMap::from([("Trimestre".into(), "T2".into())])),
            CalcScalar::number(200.0),
        );
        let calc_block = BlockNode::Calc {
            id: NodeId(3),
            model,
            visibility: Visibility::All,
        };
        let calc_lines = layout_block_for_lang(&calc_block, PaperFormat::A4, Some("fr"));
        assert!(
            calc_lines
                .iter()
                .any(|l| matches!(l.kind, MeasuredLineKind::TableRow { .. })),
            "Calc block must emit structured TableRow lines"
        );

        let mut r1 = BTreeMap::new();
        r1.insert(
            "item".into(),
            TypedValue::Text(
                "Ordinateur portable avec garantie étendue sur site pendant trois années complètes"
                    .into(),
            ),
        );
        r1.insert("price".into(), TypedValue::number(1200.0));
        let list = StructuredList {
            id: "l1".into(),
            title: "Équipements".into(),
            columns: vec![
                TypedColumn::new("item", "Article", ColumnType::Text),
                TypedColumn::new("price", "Prix", ColumnType::Currency),
            ],
            records: vec![TypedRecord::new("r1", r1)],
            default_view: ListViewSpec::default(),
        };
        let list_block = BlockNode::StructuredList {
            id: NodeId(4),
            list,
            visibility: Visibility::All,
        };
        let list_lines = layout_block_for_lang(&list_block, PaperFormat::A4, Some("fr"));
        assert!(
            list_lines
                .iter()
                .any(|l| matches!(l.kind, MeasuredLineKind::TableRow { .. })),
            "StructuredList block must emit structured TableRow lines"
        );
    }
}
