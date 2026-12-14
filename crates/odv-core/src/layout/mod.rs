pub mod afm;
pub mod hyphen;

use crate::ast::BlockNode;
use crate::layout::afm::{PdfFont, wrap_text_afm_for_lang};
use crate::projection::plain_inlines;

pub const MM_TO_PT: f32 = 72.0 / 25.4;
pub const PAGE_MARGIN_X_MM: f32 = 20.0;
pub const PAGE_MARGIN_X_PT: f32 = PAGE_MARGIN_X_MM * MM_TO_PT;
pub const TOP_CONTENT_OFFSET_PT: f32 = PAGE_MARGIN_X_PT + 10.0;
pub const VERTICAL_CHROME_PT: f32 = 122.0;
pub const HEADER_Y_FROM_TOP_PT: f32 = 32.0;
pub const FOOTER_Y_FROM_BOTTOM_PT: f32 = 30.0;

pub const DL_WINDOW_X_PT: f32 = 105.0 * MM_TO_PT;
pub const DL_WINDOW_Y_FROM_TOP_PT: f32 = 48.0 * MM_TO_PT;
pub const DL_WINDOW_CLEARANCE_PT: f32 = 170.0;
pub const DL_WINDOW_LINE_HEIGHT_PT: f32 = 15.0;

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
                1 => 20.0,
                2 => 16.0,
                3 => 13.5,
                _ => 12.0,
            };
            push_wrapped_lines(
                &plain_inlines(children),
                WrapStyle {
                    max_width_pt: max_w,
                    font: PdfFont::HelveticaBold,
                    font_size_pt: size,
                    line_height_pt: size * 1.3,
                    spacing_after_pt: 6.0,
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
                font_size_pt: 11.0,
                line_height_pt: 15.0,
                spacing_after_pt: 6.0,
                x_pt: margin,
                color: (0.12, 0.14, 0.16),
            },
            language,
        ),
        BlockNode::Blockquote { children, .. } => push_wrapped_lines(
            &plain_inlines(children),
            WrapStyle {
                max_width_pt: (max_w - 18.0).max(40.0),
                font: PdfFont::Helvetica,
                font_size_pt: 10.5,
                line_height_pt: 14.5,
                spacing_after_pt: 6.0,
                x_pt: margin + 16.0,
                color: (0.30, 0.34, 0.40),
            },
            language,
        ),
        BlockNode::Aside {
            title, children, ..
        } => {
            let inner_w = (max_w - 20.0).max(40.0);
            let mut lines = push_wrapped_lines(
                title,
                WrapStyle {
                    max_width_pt: inner_w,
                    font: PdfFont::HelveticaBold,
                    font_size_pt: 11.0,
                    line_height_pt: 15.0,
                    spacing_after_pt: 0.0,
                    x_pt: margin + 10.0,
                    color: (0.11, 0.30, 0.85),
                },
                language,
            );
            lines.extend(push_wrapped_lines(
                &plain_inlines(children),
                WrapStyle {
                    max_width_pt: inner_w,
                    font: PdfFont::Helvetica,
                    font_size_pt: 10.5,
                    line_height_pt: 14.5,
                    spacing_after_pt: 8.0,
                    x_pt: margin + 10.0,
                    color: (0.12, 0.14, 0.16),
                },
                language,
            ));
            lines
        }
        BlockNode::List { ordered, items, .. } => {
            let mut lines = Vec::new();
            let inner_w = (max_w - 14.0).max(40.0);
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
                        font_size_pt: 11.0,
                        line_height_pt: 15.0,
                        spacing_after_pt: 0.0,
                        x_pt: margin + 12.0,
                        color: (0.12, 0.14, 0.16),
                    },
                    language,
                ));
            }
            if let Some(last) = lines.last_mut() {
                last.advance_y_pt += 6.0;
            }
            lines
        }
        BlockNode::ThematicBreak { .. } => vec![MeasuredLine {
            x_pt: margin,
            advance_y_pt: 14.0,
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
            let media_height_pt = 132.0;
            vec![MeasuredLine {
                x_pt: margin,
                advance_y_pt: media_height_pt + 8.0,
                kind: MeasuredLineKind::Media {
                    media_id: media_id.clone(),
                    alt: alt.clone(),
                    paper_url: paper_url.clone(),
                    height_pt: media_height_pt,
                },
            }]
        }
        BlockNode::Calc { model, .. } => {
            let table = crate::model::calc::project_table(model, &model.default_view);
            let summary = crate::model::calc::render_calc_table_plain_summary(&table);
            measure_summary_lines(&summary, &model.title, margin)
        }
        BlockNode::Table {
            title,
            headers,
            rows,
            ..
        } => {
            let summary = crate::model::lists::render_semantic_table_plain_summary(
                title.as_deref(),
                headers,
                rows,
            );
            let fallback = title.as_deref().unwrap_or("Table");
            measure_summary_lines(&summary, fallback, margin)
        }
        BlockNode::StructuredList { list, .. } => {
            let summary = crate::model::lists::render_list_plain_summary(list);
            measure_summary_lines(&summary, &list.title, margin)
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

fn measure_summary_lines(summary: &str, fallback_title: &str, margin: f32) -> Vec<MeasuredLine> {
    let lines: Vec<&str> = summary.lines().collect();
    let mut out = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        let is_last = idx + 1 == lines.len();
        out.push(MeasuredLine {
            x_pt: margin,
            advance_y_pt: if is_last { 22.0 } else { 15.0 },
            kind: MeasuredLineKind::Text {
                text: (*line).to_string(),
                font: if idx == 0 {
                    PdfFont::HelveticaBold
                } else {
                    PdfFont::Helvetica
                },
                font_size_pt: if idx == 0 { 11.5 } else { 10.0 },
                color: (0.08, 0.10, 0.14),
            },
        });
    }
    if out.is_empty() {
        out.push(MeasuredLine {
            x_pt: margin,
            advance_y_pt: 20.0,
            kind: MeasuredLineKind::Text {
                text: fallback_title.to_string(),
                font: PdfFont::HelveticaBold,
                font_size_pt: 11.0,
                color: (0.08, 0.10, 0.14),
            },
        });
    }
    out
}
