use crate::ast::DocumentAst;
use crate::document_view::{PaperFormat, paginate_document};
use crate::format::OdvPackage;
use crate::layout::afm::{PdfFont, encode_winansi, text_width_pt, wrap_text_afm};
use crate::layout::{
    CHROME_FONT_SIZE_PT, DL_WINDOW_CLEARANCE_PT, DL_WINDOW_LINE_HEIGHT_PT, DL_WINDOW_X_PT,
    DL_WINDOW_Y_FROM_TOP_PT, FOOTER_Y_FROM_BOTTOM_PT, HEADER_Y_FROM_TOP_PT, MeasuredLineKind,
    PAGE_MARGIN_X_PT, TABLE_CELL_LINE_HEIGHT_PT, TABLE_CELL_PADDING_X_PT, TABLE_CELL_PADDING_Y_PT,
    TOP_CONTENT_OFFSET_PT, layout_block_for_lang,
};
use crate::media::{
    avif_entry_name, build_qr_matrix, decode_avif_to_png, decode_png_to_rgb8, is_valid_png,
    png_fallback_entry_name, validate_media_id,
};
use crate::presentation::{ScreenRatio, SlideBlock, build_slides};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfFormat {
    Screen16x9,
    ScreenMobile,
    A4,
    Letter,
}

impl PdfFormat {
    pub fn dimensions_pt(self) -> (f32, f32) {
        match self {
            Self::Screen16x9 => (960.0, 540.0),
            Self::ScreenMobile => (390.0, 693.0),
            Self::A4 => (595.28, 841.89),
            Self::Letter => (612.0, 792.0),
        }
    }
}

impl From<ScreenRatio> for PdfFormat {
    fn from(ratio: ScreenRatio) -> Self {
        match ratio {
            ScreenRatio::Desktop16x9 => Self::Screen16x9,
            ScreenRatio::MobilePortrait => Self::ScreenMobile,
        }
    }
}

/// Export a full-bleed screen PDF (`16:9` desktop or `9:16` smartphone portrait),
/// applying the same GDPR physical purge as `export_standalone_html`.
pub fn export_presentation_pdf(doc: &DocumentAst, ratio: ScreenRatio) -> Vec<u8> {
    let format: PdfFormat = ratio.into();
    let (page_w, page_h) = format.dimensions_pt();
    let slides = build_slides(doc);

    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let page_tree_id = Ref::new(2);
    let font_regular_id = Ref::new(3);
    let font_bold_id = Ref::new(4);

    pdf.catalog(catalog_id).pages(page_tree_id);

    // Standard Type1 Helvetica & Helvetica-Bold with WinAnsiEncoding (supports French accents + œ + « »)
    pdf.type1_font(font_regular_id)
        .base_font(Name(b"Helvetica"))
        .encoding_predefined(Name(b"WinAnsiEncoding"));
    pdf.type1_font(font_bold_id)
        .base_font(Name(b"Helvetica-Bold"))
        .encoding_predefined(Name(b"WinAnsiEncoding"));

    let mut next_id = 5_i32;
    let mut page_ids = Vec::with_capacity(slides.len());

    let margin = match ratio {
        ScreenRatio::Desktop16x9 => 36.0_f32,
        ScreenRatio::MobilePortrait => 20.0_f32,
    };
    let card_w = page_w - 2.0 * margin;
    let card_h = page_h - 2.0 * margin;
    let inner_pad = match ratio {
        ScreenRatio::Desktop16x9 => 32.0_f32,
        ScreenRatio::MobilePortrait => 18.0_f32,
    };
    let max_text_w = card_w - 2.0 * inner_pad;

    for (idx, slide) in slides.iter().enumerate() {
        let page_id = Ref::new(next_id);
        let content_id = Ref::new(next_id + 1);
        next_id += 2;
        page_ids.push(page_id);

        let mut page = pdf.page(page_id);
        page.media_box(Rect::new(0.0, 0.0, page_w, page_h));
        page.parent(page_tree_id);
        page.contents(content_id);
        {
            let mut resources = page.resources();
            let mut fonts = resources.fonts();
            fonts.pair(Name(b"F1"), font_regular_id);
            fonts.pair(Name(b"F2"), font_bold_id);
        }
        page.finish();

        let mut content = Content::new();

        // Full-bleed dark screen background (#0f172a)
        content.save_state();
        content.set_fill_rgb(0.059, 0.090, 0.165);
        content.rect(0.0, 0.0, page_w, page_h);
        content.fill_nonzero();
        content.restore_state();

        // Slide card surface (#1e293b) with accent border (#38bdf8)
        content.save_state();
        content.set_fill_rgb(0.118, 0.161, 0.231);
        content.rect(margin, margin, card_w, card_h);
        content.fill_nonzero();
        content.set_stroke_rgb(0.220, 0.741, 0.973);
        content.set_line_width(2.0);
        content.rect(margin, margin, card_w, card_h);
        content.stroke();
        content.restore_state();

        let text_x = margin + inner_pad;
        let mut cursor_y = page_h - margin - inner_pad - 12.0;

        // Slide counter
        let counter = format!("{} / {}", idx + 1, slides.len());
        draw_text_line(
            &mut content,
            Name(b"F1"),
            11.0,
            text_x,
            cursor_y,
            (0.58, 0.64, 0.72),
            &counter,
        );
        cursor_y -= 28.0;

        // Slide title
        let title_size = match ratio {
            ScreenRatio::Desktop16x9 => 28.0,
            ScreenRatio::MobilePortrait => 22.0,
        };
        for line in wrap_text_afm(&slide.title, max_text_w, PdfFont::HelveticaBold, title_size) {
            if cursor_y < margin + inner_pad {
                break;
            }
            draw_text_line(
                &mut content,
                Name(b"F2"),
                title_size,
                text_x,
                cursor_y,
                (0.220, 0.741, 0.973),
                &line,
            );
            cursor_y -= title_size * 1.25;
        }
        cursor_y -= 10.0;

        // Keypoints / MindMap annotations
        let kp_size = match ratio {
            ScreenRatio::Desktop16x9 => 17.0,
            ScreenRatio::MobilePortrait => 14.5,
        };
        for kp in &slide.keypoints {
            for line in wrap_text_afm(kp, max_text_w, PdfFont::Helvetica, kp_size) {
                if cursor_y < margin + inner_pad {
                    break;
                }
                draw_text_line(
                    &mut content,
                    Name(b"F1"),
                    kp_size,
                    text_x,
                    cursor_y,
                    (0.97, 0.98, 0.99),
                    &line,
                );
                cursor_y -= kp_size * 1.35;
            }
            cursor_y -= 6.0;
        }

        // Sub-items (differentiated indentation & font size for levels 3, 4, 5)
        let base_item_size = match ratio {
            ScreenRatio::Desktop16x9 => 15.5,
            ScreenRatio::MobilePortrait => 13.5,
        };
        for item in &slide.sub_items {
            let lvl = &item.level;
            let text = &item.text;
            let note = &item.note;
            let depth = lvl.saturating_sub(3) as f32;
            let indent = 8.0 + depth * 18.0;
            let item_size = (base_item_size - depth * 1.5).max(10.5);
            let marker = match lvl {
                3 => "•",
                4 => "-",
                _ => "›",
            };
            let bullet = match note {
                Some(n) => format!("{marker} {text} ({n})"),
                None => format!("{marker} {text}"),
            };
            let (font_name, afm_font) = if *lvl <= 3 {
                (Name(b"F2"), PdfFont::HelveticaBold)
            } else {
                (Name(b"F1"), PdfFont::Helvetica)
            };
            for line in wrap_text_afm(
                &bullet,
                (max_text_w - indent).max(80.0),
                afm_font,
                item_size,
            ) {
                if cursor_y < margin + inner_pad {
                    break;
                }
                draw_text_line(
                    &mut content,
                    font_name,
                    item_size,
                    text_x + indent,
                    cursor_y,
                    (0.89, 0.91, 0.94),
                    &line,
                );
                cursor_y -= item_size * 1.35;
            }
            cursor_y -= (3.0 - depth).max(1.0);
        }

        // Lists (bulleted or numbered)
        for list in &slide.lists {
            cursor_y -= 4.0;
            for (item_idx, item) in list.items.iter().enumerate() {
                let marker = if list.ordered {
                    format!("{}.", item_idx + 1)
                } else {
                    "•".to_string()
                };
                let text = format!("{marker} {item}");
                let indent = 8.0_f32;
                for line in wrap_text_afm(
                    &text,
                    (max_text_w - indent).max(80.0),
                    PdfFont::Helvetica,
                    base_item_size,
                ) {
                    if cursor_y < margin + inner_pad {
                        break;
                    }
                    draw_text_line(
                        &mut content,
                        Name(b"F1"),
                        base_item_size,
                        text_x + indent,
                        cursor_y,
                        (0.93, 0.95, 0.97),
                        &line,
                    );
                    cursor_y -= base_item_size * 1.35;
                }
            }
        }

        // Slide blocks (Blockquote, OnlySlide Paragraph / Aside)
        for blk in &slide.slide_blocks {
            cursor_y -= 6.0;
            match blk {
                SlideBlock::Paragraph { text, .. } => {
                    for line in wrap_text_afm(text, max_text_w, PdfFont::Helvetica, kp_size) {
                        if cursor_y < margin + inner_pad {
                            break;
                        }
                        draw_text_line(
                            &mut content,
                            Name(b"F1"),
                            kp_size,
                            text_x,
                            cursor_y,
                            (0.95, 0.97, 0.99),
                            &line,
                        );
                        cursor_y -= kp_size * 1.35;
                    }
                }
                SlideBlock::Blockquote { text, .. } => {
                    let indent = 14.0_f32;
                    let lines = wrap_text_afm(
                        text,
                        (max_text_w - indent).max(80.0),
                        PdfFont::Helvetica,
                        kp_size,
                    );
                    let quote_top = cursor_y + kp_size * 0.85;
                    let mut drawn = 0_usize;
                    for line in &lines {
                        if cursor_y < margin + inner_pad {
                            break;
                        }
                        draw_text_line(
                            &mut content,
                            Name(b"F1"),
                            kp_size,
                            text_x + indent,
                            cursor_y,
                            (0.85, 0.92, 0.98),
                            line,
                        );
                        cursor_y -= kp_size * 1.35;
                        drawn += 1;
                    }
                    if drawn > 0 {
                        let quote_bottom = cursor_y + kp_size * 0.4;
                        content.save_state();
                        content.set_stroke_rgb(0.220, 0.741, 0.973);
                        content.set_line_width(3.0);
                        content.move_to(text_x + 4.0, quote_top);
                        content.line_to(text_x + 4.0, quote_bottom);
                        content.stroke();
                        content.restore_state();
                    }
                }
                SlideBlock::Aside { title, body, .. } => {
                    if !title.is_empty() && cursor_y >= margin + inner_pad {
                        for line in
                            wrap_text_afm(title, max_text_w, PdfFont::HelveticaBold, base_item_size)
                        {
                            if cursor_y < margin + inner_pad {
                                break;
                            }
                            draw_text_line(
                                &mut content,
                                Name(b"F2"),
                                base_item_size,
                                text_x,
                                cursor_y,
                                (0.220, 0.741, 0.973),
                                &line,
                            );
                            cursor_y -= base_item_size * 1.3;
                        }
                    }
                    for line in wrap_text_afm(body, max_text_w, PdfFont::Helvetica, base_item_size)
                    {
                        if cursor_y < margin + inner_pad {
                            break;
                        }
                        draw_text_line(
                            &mut content,
                            Name(b"F1"),
                            base_item_size,
                            text_x,
                            cursor_y,
                            (0.93, 0.95, 0.97),
                            &line,
                        );
                        cursor_y -= base_item_size * 1.3;
                    }
                }
                SlideBlock::Media {
                    alt,
                    paper_url,
                    media_id,
                    ..
                } => {
                    let label = if alt.trim().is_empty() {
                        media_id.as_str()
                    } else {
                        alt.as_str()
                    };
                    let full = match paper_url.as_deref().filter(|u| !u.trim().is_empty()) {
                        Some(url) => format!("[Media] {label} ({url})"),
                        None => format!("[Media] {label}"),
                    };
                    for line in wrap_text_afm(&full, max_text_w, PdfFont::Helvetica, base_item_size)
                    {
                        if cursor_y < margin + inner_pad {
                            break;
                        }
                        draw_text_line(
                            &mut content,
                            Name(b"F1"),
                            base_item_size,
                            text_x,
                            cursor_y,
                            (0.93, 0.95, 0.97),
                            &line,
                        );
                        cursor_y -= base_item_size * 1.3;
                    }
                }
                SlideBlock::CalcTable {
                    title,
                    plain_summary,
                    ..
                }
                | SlideBlock::SemanticTable {
                    title,
                    plain_summary,
                    ..
                }
                | SlideBlock::StructuredList {
                    title,
                    plain_summary,
                    ..
                } => {
                    let body = if plain_summary.trim().is_empty() {
                        title.as_str()
                    } else {
                        plain_summary.as_str()
                    };
                    for raw_line in body.lines() {
                        for line in
                            wrap_text_afm(raw_line, max_text_w, PdfFont::Helvetica, base_item_size)
                        {
                            if cursor_y < margin + inner_pad {
                                break;
                            }
                            draw_text_line(
                                &mut content,
                                Name(b"F1"),
                                base_item_size,
                                text_x,
                                cursor_y,
                                (0.93, 0.95, 0.97),
                                &line,
                            );
                            cursor_y -= base_item_size * 1.3;
                        }
                    }
                }
            }
        }

        pdf.stream(content_id, &content.finish());
    }

    pdf.pages(page_tree_id)
        .kids(page_ids)
        .count(slides.len() as i32);

    pdf.finish()
}

/// Export a paginated printable PDF (`A4` or `Letter`), including headers, footers (`Page X / N`),
/// `OnlyPrint` blocks, and DL envelope window positioning on page 1.
pub fn export_document_pdf(doc: &DocumentAst, paper: PaperFormat) -> Vec<u8> {
    export_document_pdf_with_medias(doc, paper, &BTreeMap::new())
}

/// Export an `OdvPackage` (document AST + `medias/` AVIF/PNG assets) as a printable PDF.
pub fn export_odv_package_to_pdf(pkg: &OdvPackage, paper: PaperFormat) -> Vec<u8> {
    export_document_pdf_with_medias(&pkg.document, paper, &pkg.medias)
}

/// Export a paginated printable PDF (`A4` or `Letter`) with static PNG fallback embedding and
/// QR code / paper link rendering for `BlockNode::Media`.
pub fn export_document_pdf_with_medias(
    doc: &DocumentAst,
    paper: PaperFormat,
    medias: &BTreeMap<String, Vec<u8>>,
) -> Vec<u8> {
    let (page_w, page_h) = paper.dimensions_pt();
    let pages = paginate_document(doc, paper);
    let total = pages.len();

    let mut pdf = Pdf::new();
    let catalog_id = Ref::new(1);
    let page_tree_id = Ref::new(2);
    let font_regular_id = Ref::new(3);
    let font_bold_id = Ref::new(4);

    pdf.catalog(catalog_id).pages(page_tree_id);
    pdf.type1_font(font_regular_id)
        .base_font(Name(b"Helvetica"))
        .encoding_predefined(Name(b"WinAnsiEncoding"));
    pdf.type1_font(font_bold_id)
        .base_font(Name(b"Helvetica-Bold"))
        .encoding_predefined(Name(b"WinAnsiEncoding"));

    let mut next_id = 5_i32;
    let mut page_ids = Vec::with_capacity(total);
    let margin = PAGE_MARGIN_X_PT;
    let content_top_y = page_h - TOP_CONTENT_OFFSET_PT;

    for printed in &pages {
        let page_id = Ref::new(next_id);
        let content_id = Ref::new(next_id + 1);
        next_id += 2;
        page_ids.push(page_id);

        let mut content = Content::new();
        let mut page_xobjects: Vec<(String, Ref)> = Vec::new();

        // Running header
        draw_text_line(
            &mut content,
            Name(b"F1"),
            CHROME_FONT_SIZE_PT,
            margin,
            page_h - HEADER_Y_FROM_TOP_PT,
            (0.42, 0.45, 0.50),
            &doc.title,
        );

        let mut cursor_y = content_top_y;

        // DL window envelope address block (105 mm from left, 48 mm from top) on page 1
        if let Some(addr) = &printed.dl_window_address {
            let mut win_y = page_h - DL_WINDOW_Y_FROM_TOP_PT;
            for line in addr.lines() {
                draw_text_line(
                    &mut content,
                    Name(b"F1"),
                    11.0,
                    DL_WINDOW_X_PT,
                    win_y,
                    (0.12, 0.14, 0.16),
                    line,
                );
                win_y -= DL_WINDOW_LINE_HEIGHT_PT;
            }
            cursor_y = cursor_y.min(content_top_y - DL_WINDOW_CLEARANCE_PT);
        }

        for block in &printed.blocks {
            for line in layout_block_for_lang(block, paper, Some(&doc.language)) {
                match line.kind {
                    MeasuredLineKind::Text {
                        font,
                        font_size_pt,
                        color,
                        text,
                    } => {
                        if !text.is_empty() {
                            draw_text_line(
                                &mut content,
                                Name(font.pdf_name()),
                                font_size_pt,
                                line.x_pt,
                                cursor_y,
                                color,
                                &text,
                            );
                        }
                    }
                    MeasuredLineKind::HorizontalRule { width_pt, color } => {
                        content.save_state();
                        content.set_stroke_rgb(color.0, color.1, color.2);
                        content.set_line_width(1.0);
                        content.move_to(line.x_pt, cursor_y + 4.0);
                        content.line_to(line.x_pt + width_pt, cursor_y + 4.0);
                        content.stroke();
                        content.restore_state();
                    }
                    MeasuredLineKind::Media {
                        media_id,
                        alt,
                        paper_url,
                        height_pt,
                    } => {
                        let box_h = (height_pt - 24.0).max(48.0);
                        let max_img_w = 180.0_f32;
                        let box_bottom = cursor_y - box_h + 10.0;

                        if let Some((rgb, px_w, px_h)) = resolve_media_rgb8(&media_id, medias) {
                            let img_id = Ref::new(next_id);
                            next_id += 1;
                            let xobj_name = format!("Im{}", page_xobjects.len() + 1);
                            let mut image = pdf.image_xobject(img_id, &rgb);
                            image.width(px_w as i32);
                            image.height(px_h as i32);
                            image.color_space().device_rgb();
                            image.bits_per_component(8);
                            image.finish();
                            page_xobjects.push((xobj_name.clone(), img_id));

                            let scale = (max_img_w / px_w as f32).min(box_h / px_h as f32);
                            let draw_w = (px_w as f32 * scale).max(16.0);
                            let draw_h = (px_h as f32 * scale).max(16.0);
                            content.save_state();
                            content.transform([draw_w, 0.0, 0.0, draw_h, line.x_pt, box_bottom]);
                            content.x_object(Name(xobj_name.as_bytes()));
                            content.restore_state();
                        } else {
                            content.save_state();
                            content.set_stroke_rgb(0.75, 0.78, 0.82);
                            content.set_line_width(0.75);
                            content.rect(line.x_pt, box_bottom, max_img_w, box_h);
                            content.stroke();
                            content.restore_state();
                            let label = if alt.is_empty() {
                                media_id.as_str()
                            } else {
                                alt.as_str()
                            };
                            draw_text_line(
                                &mut content,
                                Name(b"F1"),
                                9.0,
                                line.x_pt + 8.0,
                                box_bottom + box_h * 0.5,
                                (0.35, 0.40, 0.46),
                                label,
                            );
                        }

                        if !alt.trim().is_empty() {
                            draw_text_line(
                                &mut content,
                                Name(b"F1"),
                                9.0,
                                line.x_pt,
                                box_bottom - 12.0,
                                (0.28, 0.32, 0.38),
                                &alt,
                            );
                        }

                        if let Some(url) = paper_url.as_deref().filter(|u| !u.trim().is_empty()) {
                            let qr_x = line.x_pt + max_img_w + 18.0;
                            if let Ok(qr) = build_qr_matrix(url) {
                                let qr_side = 64.0_f32.min(box_h);
                                let mod_sz = qr_side / (qr.size as f32);
                                content.save_state();
                                content.set_fill_rgb(0.08, 0.10, 0.14);
                                for row in 0..qr.size {
                                    for col in 0..qr.size {
                                        if qr.modules[row * qr.size + col] {
                                            let mx = qr_x + (col as f32) * mod_sz;
                                            let my =
                                                box_bottom + qr_side - ((row + 1) as f32) * mod_sz;
                                            content.rect(mx, my, mod_sz, mod_sz);
                                        }
                                    }
                                }
                                content.fill_nonzero();
                                content.restore_state();
                            }
                            draw_text_line(
                                &mut content,
                                Name(b"F1"),
                                8.5,
                                qr_x,
                                box_bottom - 12.0,
                                (0.11, 0.30, 0.85),
                                url,
                            );
                        }
                    }
                    MeasuredLineKind::TableRow {
                        cells,
                        row_height_pt,
                        bg_color,
                    } => {
                        let row_top = cursor_y + 9.0;
                        let row_bottom = row_top - row_height_pt;
                        for cell in &cells {
                            if let Some((r, g, b)) = bg_color {
                                content.save_state();
                                content.set_fill_rgb(r, g, b);
                                content.rect(cell.x_pt, row_bottom, cell.width_pt, row_height_pt);
                                content.fill_nonzero();
                                content.restore_state();
                            }
                            content.save_state();
                            content.set_stroke_rgb(0.82, 0.84, 0.87);
                            content.set_line_width(0.5);
                            content.rect(cell.x_pt, row_bottom, cell.width_pt, row_height_pt);
                            content.stroke();
                            content.restore_state();

                            for (line_idx, text) in cell.lines.iter().enumerate() {
                                if text.is_empty() {
                                    continue;
                                }
                                let text_y = row_top
                                    - TABLE_CELL_PADDING_Y_PT
                                    - cell.font_size_pt
                                    - (line_idx as f32) * TABLE_CELL_LINE_HEIGHT_PT;
                                let text_x = if cell.align_right {
                                    let text_w = text_width_pt(cell.font, text, cell.font_size_pt);
                                    (cell.x_pt + cell.width_pt - TABLE_CELL_PADDING_X_PT - text_w)
                                        .max(cell.x_pt + TABLE_CELL_PADDING_X_PT)
                                } else {
                                    cell.x_pt + TABLE_CELL_PADDING_X_PT
                                };
                                draw_text_line(
                                    &mut content,
                                    Name(cell.font.pdf_name()),
                                    cell.font_size_pt,
                                    text_x,
                                    text_y,
                                    (0.12, 0.14, 0.16),
                                    text,
                                );
                            }
                        }
                    }
                }
                cursor_y -= line.advance_y_pt;
            }
        }

        // Running footer
        let footer = format!("Page {} / {}", printed.page_number, total);
        draw_text_line(
            &mut content,
            Name(b"F1"),
            CHROME_FONT_SIZE_PT,
            page_w - margin - 60.0,
            FOOTER_Y_FROM_BOTTOM_PT,
            (0.42, 0.45, 0.50),
            &footer,
        );

        let mut page = pdf.page(page_id);
        page.media_box(Rect::new(0.0, 0.0, page_w, page_h));
        page.parent(page_tree_id);
        page.contents(content_id);
        {
            let mut resources = page.resources();
            {
                let mut fonts = resources.fonts();
                fonts.pair(Name(b"F1"), font_regular_id);
                fonts.pair(Name(b"F2"), font_bold_id);
            }
            if !page_xobjects.is_empty() {
                let mut xobjs = resources.x_objects();
                for (name, id) in &page_xobjects {
                    xobjs.pair(Name(name.as_bytes()), *id);
                }
            }
        }
        page.finish();

        pdf.stream(content_id, &content.finish());
    }

    pdf.pages(page_tree_id).kids(page_ids).count(total as i32);
    pdf.finish()
}

fn resolve_media_rgb8(
    media_id: &str,
    medias: &BTreeMap<String, Vec<u8>>,
) -> Option<(Vec<u8>, u32, u32)> {
    validate_media_id(media_id).ok()?;
    let png_name = png_fallback_entry_name(media_id);
    if let Some(png_bytes) = medias.get(&png_name)
        && is_valid_png(png_bytes)
        && let Ok(decoded) = decode_png_to_rgb8(png_bytes)
    {
        return Some(decoded);
    }
    let avif_name = avif_entry_name(media_id);
    let avif_bytes = medias.get(&avif_name)?;
    let (png_bytes, _, _) = decode_avif_to_png(avif_bytes).ok()?;
    decode_png_to_rgb8(&png_bytes).ok()
}

fn draw_text_line(
    content: &mut Content,
    font: Name<'_>,
    size: f32,
    x: f32,
    y: f32,
    rgb: (f32, f32, f32),
    text: &str,
) {
    let encoded = encode_winansi(text);
    content.begin_text();
    content.set_font(font, size);
    content.set_fill_rgb(rgb.0, rgb.1, rgb.2);
    content.next_line(x, y);
    content.show(pdf_writer::Str(&encoded));
    content.end_text();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BlockNode, Visibility};

    #[test]
    fn contract_presentation_pdf_16x9_and_mobile_dimensions_and_gdpr() {
        let mut doc = DocumentAst::new("PDF Pitch", "fr");
        let h1 = doc.push_heading(
            1,
            "Écran d'ouverture",
            Some("Point clé : œuvre & cœur".into()),
        );
        doc.set_presenter_note(h1, Some("PRIVATE_SPEAKER_CUE_PDF".into()));
        doc.push_paragraph("PRIVATE_PROSE_SCRIPT_PDF", Visibility::All);
        doc.push_list(false, vec!["Puce PDF 1".into()], Visibility::All);
        let bq_id = doc.alloc_id();
        doc.blocks.push(BlockNode::Blockquote {
            id: bq_id,
            children: vec![crate::ast::InlineNode::Text {
                text: "Citation PDF".into(),
            }],
            visibility: Visibility::All,
        });
        doc.push_paragraph("SECRET_POSTAL_ONLY_PRINT", Visibility::OnlyPrint);
        doc.push_paragraph("SECRET_WEB_ONLY_PDF", Visibility::OnlyWeb);
        doc.push_paragraph("SECRET_EPUB_ONLY_PDF", Visibility::OnlyEpub);
        doc.push_heading_with_visibility(2, "BROUILLON_MINDMAP", None, Visibility::OnlyMindMap);
        doc.push_heading(2, "Deuxième écran", None);

        for (ratio, expected_dims) in [
            (ScreenRatio::Desktop16x9, "960 540"),
            (ScreenRatio::MobilePortrait, "390 693"),
        ] {
            let pdf_bytes = export_presentation_pdf(&doc, ratio);
            assert!(pdf_bytes.starts_with(b"%PDF-"));
            let raw = String::from_utf8_lossy(&pdf_bytes);
            assert!(raw.contains(expected_dims));
            assert!(raw.contains("/Count 2"));

            let streams = extract_pdf_page_streams(&pdf_bytes);
            assert_eq!(streams.len(), 2);
            let decoded_all: String = streams
                .iter()
                .flat_map(|s| parse_pdf_text_ops(s))
                .map(|(_, _, t)| t)
                .collect::<Vec<_>>()
                .join("\n");

            assert!(decoded_all.contains("Puce PDF 1"));
            assert!(decoded_all.contains("Citation PDF"));
            assert!(!decoded_all.contains("PRIVATE_SPEAKER_CUE_PDF"));
            assert!(!decoded_all.contains("PRIVATE_PROSE_SCRIPT_PDF"));
            assert!(!decoded_all.contains("SECRET_POSTAL_ONLY_PRINT"));
            assert!(!decoded_all.contains("SECRET_WEB_ONLY_PDF"));
            assert!(!decoded_all.contains("SECRET_EPUB_ONLY_PDF"));
            assert!(!decoded_all.contains("BROUILLON_MINDMAP"));
            assert!(!raw.contains("PRIVATE_SPEAKER_CUE_PDF"));
            assert!(!raw.contains("PRIVATE_PROSE_SCRIPT_PDF"));
            assert!(!raw.contains("SECRET_POSTAL_ONLY_PRINT"));
            assert!(!raw.contains("SECRET_WEB_ONLY_PDF"));
            assert!(!raw.contains("SECRET_EPUB_ONLY_PDF"));
            assert!(!raw.contains("BROUILLON_MINDMAP"));
        }
    }

    #[test]
    fn contract_document_pdf_a4_letter_multipage_and_dl_window() {
        let mut doc = DocumentAst::new("Courrier", "fr");
        let aside_id = doc.alloc_id();
        doc.blocks.push(BlockNode::Aside {
            id: aside_id,
            kind: "destinataire-fenetre".into(),
            title: "Destinataire".into(),
            children: vec![crate::ast::InlineNode::Text {
                text: "Mme Martin\n75001 PARIS".into(),
            }],
            visibility: Visibility::OnlyPrint,
        });
        doc.push_paragraph("Page une.", Visibility::All);
        doc.push_page_break(crate::ast::BreakTarget::Print);
        doc.push_paragraph("Page deux.", Visibility::All);
        doc.push_paragraph("WEB_ONLY_HIDDEN", Visibility::OnlyWeb);

        let a4 = export_document_pdf(&doc, PaperFormat::A4);
        let raw_a4 = String::from_utf8_lossy(&a4);
        assert!(raw_a4.contains("595.28 841.89"));
        assert!(raw_a4.contains("/Count 2"));
        assert!(raw_a4.contains("75001 PARIS"));
        assert!(!raw_a4.contains("WEB_ONLY_HIDDEN"));

        let letter = export_document_pdf(&doc, PaperFormat::Letter);
        let raw_letter = String::from_utf8_lossy(&letter);
        assert!(raw_letter.contains("612 792"));
        assert!(raw_letter.contains("/Count 2"));
    }

    fn decode_winansi_byte(b: u8) -> char {
        match b {
            0x20..=0x7E | 0xA0..=0xFF => b as char,
            0x80 => '€',
            0x82 => '‚',
            0x83 => 'ƒ',
            0x84 => '„',
            0x85 => '…',
            0x86 => '†',
            0x87 => '‡',
            0x88 => 'ˆ',
            0x89 => '‰',
            0x8A => 'Š',
            0x8B => '‹',
            0x8C => 'Œ',
            0x8E => 'Ž',
            0x91 => '‘',
            0x92 => '’',
            0x93 => '“',
            0x94 => '”',
            0x95 => '•',
            0x96 => '–',
            0x97 => '—',
            0x98 => '˜',
            0x99 => '™',
            0x9A => 'š',
            0x9B => '›',
            0x9C => 'œ',
            0x9E => 'ž',
            0x9F => 'Ÿ',
            _ => '?',
        }
    }

    fn extract_pdf_page_streams(pdf_bytes: &[u8]) -> Vec<String> {
        let mut streams = Vec::new();
        let start_marker = b"stream\n";
        let end_marker = b"\nendstream";
        let mut pos = 0usize;
        while let Some(rel_start) = pdf_bytes[pos..]
            .windows(start_marker.len())
            .position(|w| w == start_marker)
        {
            let content_start = pos + rel_start + start_marker.len();
            let Some(rel_end) = pdf_bytes[content_start..]
                .windows(end_marker.len())
                .position(|w| w == end_marker)
            else {
                break;
            };
            let content_end = content_start + rel_end;
            streams
                .push(String::from_utf8_lossy(&pdf_bytes[content_start..content_end]).into_owned());
            pos = content_end + end_marker.len();
        }
        streams
    }

    fn parse_pdf_text_ops(stream: &str) -> Vec<(f32, f32, String)> {
        let mut ops = Vec::new();
        let mut current_pos: Option<(f32, f32)> = None;
        for line in stream.lines() {
            let trimmed = line.trim();
            if let Some(coords) = trimmed.strip_suffix(" Td") {
                let parts: Vec<&str> = coords.split_whitespace().collect();
                if parts.len() == 2
                    && let (Ok(x), Ok(y)) = (parts[0].parse::<f32>(), parts[1].parse::<f32>())
                {
                    current_pos = Some((x, y));
                }
            } else if let Some(payload) = trimmed.strip_suffix(" Tj") {
                let decoded = if let Some(inner) =
                    payload.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
                {
                    let bytes = inner.as_bytes();
                    let mut out = Vec::new();
                    let mut i = 0;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 1;
                            match bytes[i] {
                                b'n' => {
                                    out.push(b'\n');
                                    i += 1;
                                }
                                b'r' => {
                                    out.push(b'\r');
                                    i += 1;
                                }
                                b't' => {
                                    out.push(b'\t');
                                    i += 1;
                                }
                                b'b' => {
                                    out.push(0x08);
                                    i += 1;
                                }
                                b'f' => {
                                    out.push(0x0C);
                                    i += 1;
                                }
                                b'(' | b')' | b'\\' => {
                                    out.push(bytes[i]);
                                    i += 1;
                                }
                                b'0'..=b'7' => {
                                    let mut val = (bytes[i] - b'0') as u16;
                                    i += 1;
                                    for _ in 0..2 {
                                        if i < bytes.len() && (b'0'..=b'7').contains(&bytes[i]) {
                                            val = val * 8 + (bytes[i] - b'0') as u16;
                                            i += 1;
                                        } else {
                                            break;
                                        }
                                    }
                                    out.push((val & 0xFF) as u8);
                                }
                                other => {
                                    out.push(other);
                                    i += 1;
                                }
                            }
                        } else {
                            out.push(bytes[i]);
                            i += 1;
                        }
                    }
                    out.into_iter().map(decode_winansi_byte).collect::<String>()
                } else if let Some(hex) =
                    payload.strip_prefix('<').and_then(|s| s.strip_suffix('>'))
                {
                    let clean: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
                    let mut out = String::new();
                    let (pairs, _) = clean.as_bytes().as_chunks::<2>();
                    for pair in pairs {
                        if let Ok(s) = std::str::from_utf8(pair)
                            && let Ok(b) = u8::from_str_radix(s, 16)
                        {
                            out.push(decode_winansi_byte(b));
                        }
                    }
                    out
                } else {
                    String::new()
                };
                if let Some((x, y)) = current_pos {
                    ops.push((x, y, decoded));
                }
            }
        }
        ops
    }

    #[test]
    fn contract_test_odt_screen_pagination_matches_pdf_pages_and_first_blocks() {
        let odt_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/Test.odt");
        let bytes = std::fs::read(odt_path).expect("Test.odt should exist in tests/fixtures/");
        let doc = crate::odt::import_odt_bytes(&bytes, "fr").expect("Test.odt should parse");

        for paper in [PaperFormat::A4, PaperFormat::Letter] {
            let screen_pages = paginate_document(&doc, paper);
            assert!(
                screen_pages.len() >= 2,
                "Test.odt ({paper:?}) should span at least 2 pages, got {}",
                screen_pages.len()
            );

            let pdf_bytes = export_document_pdf(&doc, paper);
            let raw_pdf = String::from_utf8_lossy(&pdf_bytes);
            let expected_count = format!("/Count {}", screen_pages.len());
            assert!(
                raw_pdf.contains(&expected_count),
                "PDF ({paper:?}) must contain `{expected_count}`"
            );

            let streams = extract_pdf_page_streams(&pdf_bytes);
            assert_eq!(
                streams.len(),
                screen_pages.len(),
                "PDF stream count must match screen page count for {paper:?}"
            );

            for (idx, (screen_page, stream)) in screen_pages.iter().zip(streams.iter()).enumerate()
            {
                let text_ops = parse_pdf_text_ops(stream);
                assert!(
                    text_ops.len() >= 3,
                    "PDF page {} ({paper:?}) must contain header, body, and footer",
                    idx + 1
                );

                // First op is running header, last op is running footer (`Page X / N`)
                let body_ops = &text_ops[1..text_ops.len() - 1];
                assert!(
                    !body_ops.is_empty(),
                    "PDF page {} ({paper:?}) must contain body text",
                    idx + 1
                );

                for &(_, y, _) in body_ops {
                    assert!(
                        y > FOOTER_Y_FROM_BOTTOM_PT + 10.0,
                        "PDF page {} ({paper:?}) body y={y} overflows into footer",
                        idx + 1
                    );
                }

                let first_screen_text = screen_page
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        crate::ast::BlockNode::Heading { children, .. }
                        | crate::ast::BlockNode::Paragraph { children, .. }
                        | crate::ast::BlockNode::Blockquote { children, .. } => {
                            let t = crate::projection::plain_inlines(children);
                            let trimmed = t.trim().to_string();
                            if trimmed.is_empty() {
                                None
                            } else {
                                Some(trimmed)
                            }
                        }
                        crate::ast::BlockNode::Aside { title, .. } => Some(title.clone()),
                        crate::ast::BlockNode::List { items, .. } => {
                            items.first().map(|it| crate::projection::plain_inlines(it))
                        }
                        _ => None,
                    })
                    .next()
                    .expect("screen page must have at least one non-empty text block");

                let expected_winansi: String = encode_winansi(&first_screen_text)
                    .into_iter()
                    .map(decode_winansi_byte)
                    .map(|c| if c == '\u{00A0}' { ' ' } else { c })
                    .collect();
                let normalized_expected = expected_winansi
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let first_pdf_body_line = &body_ops[0].2;
                let matches_prefix = if normalized_expected.starts_with(first_pdf_body_line) {
                    true
                } else if let Some(prefix) = first_pdf_body_line.strip_suffix('-') {
                    let prefix_ok = normalized_expected.starts_with(prefix);
                    let continuation_ok = body_ops
                        .get(1)
                        .and_then(|next_line| next_line.2.split_whitespace().next())
                        .is_none_or(|next_word| {
                            normalized_expected.starts_with(&format!("{prefix}{next_word}"))
                        });
                    prefix_ok && continuation_ok
                } else {
                    false
                };
                assert!(
                    matches_prefix,
                    "Page {} ({paper:?}) mismatch: PDF starts with `{first_pdf_body_line}`, screen starts with `{normalized_expected}`",
                    idx + 1
                );
            }
        }
    }

    #[test]
    fn contract_mixed_document_screen_pagination_matches_pdf_a4_and_letter() {
        use crate::ast::BlockNode;
        use crate::model::calc::{CalcModel, CalcScalar, Coord};
        use crate::model::lists::{
            ColumnType, ListViewSpec, StructuredList, TypedColumn, TypedRecord, TypedValue,
        };
        use std::collections::BTreeMap;

        let mut doc = DocumentAst::new("Rapport Mixte Multi-Blocs", "fr");
        doc.push_heading(1, "1. Synthèse générale et cadrage", None);
        doc.push_paragraph(
            "Ce document rassemble l'ensemble des blocs sémantiques afin de vérifier que la pagination écran et l'export PDF produisent exactement les mêmes découpages de pages.",
            Visibility::All,
        );
        let quote_id = doc.alloc_id();
        doc.blocks.push(BlockNode::Blockquote {
            id: quote_id,
            children: vec![crate::ast::InlineNode::Text {
                text: "Note de référence : la source unique de mise en page garantit que chaque bloc occupe la même hauteur sur écran et dans le PDF imprimable.".into(),
            }],
            visibility: Visibility::All,
        });
        doc.push_list(
            false,
            vec![
                "Premier point de contrôle sur les marges horizontales".into(),
                "Deuxième point de contrôle sur les interlignes".into(),
                "Troisième point de contrôle sur la césure automatique".into(),
            ],
            Visibility::All,
        );
        doc.push_thematic_break();
        doc.push_media(
            "diagramme-architecture",
            "Schéma d'architecture du système de mise en page",
            Some("https://example.org/schema".into()),
            Visibility::All,
        );

        doc.push_heading(2, "2. Tableau analytique avec retour à la ligne", None);
        doc.push_table(
            Some("Tableau des lots de livraison".into()),
            vec!["Lot".into(), "Description détaillée".into(), "Statut".into()],
            vec![
                vec![
                    "Lot A".into(),
                    "Refonte complète de la feuille de style CSS et génération des variables depuis le moteur Rust.".into(),
                    "Validé".into(),
                ],
                vec![
                    "Lot B".into(),
                    "Alignement géométrique des cellules de tableaux entre le rendu écran et l'export PDF vectoriel.".into(),
                    "Validé".into(),
                ],
                vec![
                    "Lot C".into(),
                    "Vérification croisée sur un document mixte comportant titres, citations, listes, filets et images.".into(),
                    "En cours".into(),
                ],
            ],
            Visibility::All,
        );

        let mut calc = CalcModel::new("calc-budget", "Prévision budgétaire");
        calc.add_dimension("Trimestre", ["T1", "T2", "T3", "T4"]);
        calc.add_input_metric("Recettes", ["Trimestre"], Some("#,##0"), Some("EUR"));
        calc.add_input_metric("Charges", ["Trimestre"], Some("#,##0"), Some("EUR"));
        for (t, r, c) in [
            ("T1", 12000.0, 8000.0),
            ("T2", 15000.0, 9500.0),
            ("T3", 18000.0, 11000.0),
            ("T4", 21000.0, 12500.0),
        ] {
            calc.set_input_value(
                "Recettes",
                Coord(BTreeMap::from([("Trimestre".into(), t.into())])),
                CalcScalar::number(r),
            );
            calc.set_input_value(
                "Charges",
                Coord(BTreeMap::from([("Trimestre".into(), t.into())])),
                CalcScalar::number(c),
            );
        }
        doc.push_calc(calc, Visibility::All);

        let mut records = Vec::new();
        for i in 1..=8 {
            let mut rec = BTreeMap::new();
            rec.insert("item".into(), TypedValue::Text(format!("Élément structuré numéro {i} avec libellé descriptif assez long pour solliciter le retour à la ligne")));
            rec.insert(
                "group".into(),
                TypedValue::Choice(if i <= 4 {
                    "Groupe Alpha".into()
                } else {
                    "Groupe Beta".into()
                }),
            );
            rec.insert("cost".into(), TypedValue::number((i as f64) * 250.0));
            records.push(TypedRecord::new(format!("rec-{i}"), rec));
        }
        let list = StructuredList {
            id: "sl-1".into(),
            title: "Inventaire structuré".into(),
            columns: vec![
                TypedColumn::new("item", "Désignation", ColumnType::Text),
                TypedColumn::new("cost", "Coût", ColumnType::Currency),
            ],
            records,
            default_view: ListViewSpec {
                group_by: Some("group".into()),
                ..ListViewSpec::default()
            },
        };
        doc.push_structured_list(list, Visibility::All);

        doc.push_heading(3, "3. Développements complémentaires", None);
        for i in 1..=14 {
            doc.push_paragraph(
                format!("Paragraphe complémentaire {i} : ce texte permet d'atteindre plusieurs pages afin de tester les sauts automatiques entre A4 et Letter sur un contenu mixte réaliste."),
                Visibility::All,
            );
        }

        let a4_pages = paginate_document(&doc, PaperFormat::A4);
        let letter_pages = paginate_document(&doc, PaperFormat::Letter);
        assert!(
            a4_pages.len() >= 3,
            "A4 should span at least 3 pages, got {}",
            a4_pages.len()
        );
        assert!(
            letter_pages.len() >= 3,
            "Letter should span at least 3 pages, got {}",
            letter_pages.len()
        );
        let format_differs = a4_pages.len() != letter_pages.len()
            || a4_pages.iter().zip(letter_pages.iter()).any(|(a, b)| {
                a.blocks.first().map(|blk| blk.id()) != b.blocks.first().map(|blk| blk.id())
            });
        assert!(
            format_differs,
            "A4 and Letter must diverge on page count or page breaks for the test to be non-tautological"
        );

        for paper in [PaperFormat::A4, PaperFormat::Letter] {
            let screen_pages = paginate_document(&doc, paper);
            let pdf_bytes = export_document_pdf(&doc, paper);
            let raw_pdf = String::from_utf8_lossy(&pdf_bytes);
            let expected_count = format!("/Count {}", screen_pages.len());
            assert!(
                raw_pdf.contains(&expected_count),
                "PDF ({paper:?}) must contain `{expected_count}`"
            );

            let streams = extract_pdf_page_streams(&pdf_bytes);
            assert_eq!(
                streams.len(),
                screen_pages.len(),
                "PDF stream count must match screen page count for {paper:?}"
            );

            for (idx, (screen_page, stream)) in screen_pages.iter().zip(streams.iter()).enumerate()
            {
                let text_ops = parse_pdf_text_ops(stream);
                assert!(
                    text_ops.len() >= 3,
                    "PDF page {} ({paper:?}) must contain header, body, and footer",
                    idx + 1
                );

                let body_ops = &text_ops[1..text_ops.len() - 1];
                assert!(
                    !body_ops.is_empty(),
                    "PDF page {} ({paper:?}) must contain body text",
                    idx + 1
                );

                for &(_, y, _) in body_ops {
                    assert!(
                        y > FOOTER_Y_FROM_BOTTOM_PT + 10.0,
                        "PDF page {} ({paper:?}) body y={y} overflows into footer",
                        idx + 1
                    );
                }

                let first_screen_text = screen_page
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        BlockNode::Heading { children, .. }
                        | BlockNode::Paragraph { children, .. }
                        | BlockNode::Blockquote { children, .. } => {
                            let t = crate::projection::plain_inlines(children);
                            let trimmed = t.trim().to_string();
                            (!trimmed.is_empty()).then_some(trimmed)
                        }
                        BlockNode::Aside { title, .. } => Some(title.clone()),
                        BlockNode::List { items, .. } => {
                            items.first().map(|it| crate::projection::plain_inlines(it))
                        }
                        BlockNode::Table { title, headers, .. } => title
                            .clone()
                            .filter(|t| !t.trim().is_empty())
                            .or_else(|| headers.first().cloned()),
                        BlockNode::Calc { model, .. } => Some(model.title.clone()),
                        BlockNode::StructuredList { list, .. } => Some(list.title.clone()),
                        BlockNode::Media { alt, media_id, .. } => Some(if alt.trim().is_empty() {
                            media_id.clone()
                        } else {
                            alt.clone()
                        }),
                        BlockNode::ThematicBreak { .. } | BlockNode::PageBreak { .. } => None,
                    })
                    .next()
                    .expect("screen page must have at least one visible block");

                let expected_winansi: String = encode_winansi(&first_screen_text)
                    .into_iter()
                    .map(decode_winansi_byte)
                    .map(|c| if c == '\u{00A0}' { ' ' } else { c })
                    .collect();
                let normalized_expected = expected_winansi
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let first_pdf_body_line = &body_ops[0].2;
                let matches_prefix = if normalized_expected.starts_with(first_pdf_body_line) {
                    true
                } else if let Some(prefix) = first_pdf_body_line.strip_suffix('-') {
                    let prefix_ok = normalized_expected.starts_with(prefix);
                    let continuation_ok = body_ops
                        .get(1)
                        .and_then(|next_line| next_line.2.split_whitespace().next())
                        .is_none_or(|next_word| {
                            normalized_expected.starts_with(&format!("{prefix}{next_word}"))
                        });
                    prefix_ok && continuation_ok
                } else {
                    false
                };
                assert!(
                    matches_prefix,
                    "Page {} ({paper:?}) mismatch: PDF starts with `{first_pdf_body_line}`, screen starts with `{normalized_expected}`",
                    idx + 1
                );
            }
        }
    }
}
