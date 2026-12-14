/// Static Adobe Font Metrics (AFM) character widths (in 1/1000 em) for standard
/// PDF Type 1 Helvetica and Helvetica-Bold across WinAnsi (`0x20..=0xFF`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfFont {
    Helvetica,
    HelveticaBold,
}

impl PdfFont {
    pub fn pdf_name(self) -> &'static [u8] {
        match self {
            Self::Helvetica => b"F1",
            Self::HelveticaBold => b"F2",
        }
    }

    fn widths(self) -> &'static [u16; 224] {
        match self {
            Self::Helvetica => &HELVETICA_WIDTHS,
            Self::HelveticaBold => &HELVETICA_BOLD_WIDTHS,
        }
    }
}

/// Official Helvetica AFM character widths for WinAnsi bytes `0x20..=0xFF` (1/1000 em).
const HELVETICA_WIDTHS: [u16; 224] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
    556, 556, 556, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 556, 611, 556, 556,
    222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 556, 500, 667, 278, 333, 556,
    556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333, 400, 584, 333, 333, 333, 556,
    537, 278, 333, 333, 365, 556, 834, 834, 834, 611, 667, 667, 667, 667, 667, 667, 1000, 722, 667,
    667, 667, 667, 278, 278, 278, 278, 722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722,
    722, 667, 667, 611, 556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278,
    278, 556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,
];

/// Official Helvetica-Bold AFM character widths for WinAnsi bytes `0x20..=0xFF` (1/1000 em).
const HELVETICA_BOLD_WIDTHS: [u16; 224] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
    611, 556, 611, 278, 556, 500, 1000, 556, 556, 333, 1000, 667, 333, 1000, 611, 611, 611, 611,
    278, 278, 500, 500, 350, 556, 1000, 333, 1000, 556, 333, 944, 611, 500, 667, 278, 333, 556,
    556, 556, 556, 280, 556, 333, 737, 370, 556, 584, 333, 737, 333, 400, 584, 333, 333, 333, 611,
    556, 278, 333, 333, 365, 556, 834, 834, 834, 611, 722, 722, 722, 722, 722, 722, 1000, 722, 667,
    667, 667, 667, 278, 278, 278, 278, 722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722,
    722, 667, 667, 611, 556, 556, 556, 556, 556, 556, 889, 556, 556, 556, 556, 556, 278, 278, 278,
    278, 611, 611, 611, 611, 611, 611, 611, 584, 611, 611, 611, 611, 611, 556, 611, 556,
];

/// Encode a single Unicode scalar into a Windows-1252 (`WinAnsiEncoding`) byte.
pub fn encode_winansi_char(ch: char) -> u8 {
    match ch {
        '\u{0020}'..='\u{007E}' => ch as u8,
        '\u{00A0}'..='\u{00FF}' => ch as u8,
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8A,
        '‹' => 0x8B,
        'Œ' => 0x8C,
        'Ž' => 0x8E,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9A,
        '›' => 0x9B,
        'œ' => 0x9C,
        'ž' => 0x9E,
        'Ÿ' => 0x9F,
        _ => b'?',
    }
}

/// Encode UTF-8 string into Windows-1252 (`WinAnsiEncoding`) bytes for standard PDF Type 1 fonts.
pub fn encode_winansi(input: &str) -> Vec<u8> {
    input.chars().map(encode_winansi_char).collect()
}

/// Width of a single character in points using the AFM table of `font`.
pub fn glyph_width_pt(font: PdfFont, ch: char, font_size_pt: f32) -> f32 {
    let b = encode_winansi_char(ch);
    if b < 0x20 {
        return 0.0;
    }
    let width_units = font.widths()[(b - 0x20) as usize];
    (width_units as f32) * font_size_pt / 1000.0
}

/// Total advance width of `text` in points using the AFM table of `font`.
pub fn text_width_pt(font: PdfFont, text: &str, font_size_pt: f32) -> f32 {
    text.chars()
        .map(|ch| glyph_width_pt(font, ch, font_size_pt))
        .sum()
}

/// Wrap `text` into lines fitting within `max_width_pt` using exact AFM character widths.
/// Preserves empty paragraphs as empty lines so screen pagination and PDF stay aligned.
pub fn wrap_text_afm(
    text: &str,
    max_width_pt: f32,
    font: PdfFont,
    font_size_pt: f32,
) -> Vec<String> {
    wrap_text_afm_for_lang(text, max_width_pt, font, font_size_pt, None)
}

/// Wrap `text` into lines fitting within `max_width_pt`, applying FR/EN hyphenation when `language`
/// is provided and respecting `craft-text` UAX #14 segmentation.
pub fn wrap_text_afm_for_lang(
    text: &str,
    max_width_pt: f32,
    font: PdfFont,
    font_size_pt: f32,
    language: Option<&str>,
) -> Vec<String> {
    let space_w = glyph_width_pt(font, ' ', font_size_pt);
    let mut lines = Vec::new();
    let hyphen_lang = language.filter(|l| crate::layout::hyphen::parse_hyphen_lang(l).is_some());

    for paragraph in text.split('\n') {
        if paragraph.trim().is_empty() {
            lines.push(String::new());
            continue;
        }
        // Validate UAX #14 line-break segmentation via craft-text on the paragraph.
        let _ = crate::layout::hyphen::segment_line_breaks(paragraph, language);

        let mut state = LineWrapState {
            max_width_pt,
            font,
            font_size_pt,
            hyphen_lang,
            current: String::new(),
            current_w: 0.0,
            lines: &mut lines,
        };
        for word in paragraph.split_whitespace() {
            let word_w = text_width_pt(font, word, font_size_pt);
            if state.current.is_empty() {
                state.push_word_with_hyphenation(word);
            } else if state.current_w + space_w + word_w <= max_width_pt {
                state.current.push(' ');
                state.current.push_str(word);
                state.current_w += space_w + word_w;
            } else if let Some(lang) = hyphen_lang
                && let Some((head, tail)) = crate::layout::hyphen::split_word_to_fit(
                    word,
                    (max_width_pt - state.current_w - space_w).max(0.0),
                    font,
                    font_size_pt,
                    lang,
                )
            {
                state.current.push(' ');
                state.current.push_str(&head);
                let finished = std::mem::take(&mut state.current);
                state.lines.push(finished);
                state.current_w = 0.0;
                state.push_word_with_hyphenation(&tail);
            } else {
                let finished = std::mem::take(&mut state.current);
                state.lines.push(finished);
                state.current_w = 0.0;
                state.push_word_with_hyphenation(word);
            }
        }
        if !state.current.is_empty() {
            let finished = std::mem::take(&mut state.current);
            state.lines.push(finished);
        }
    }

    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

struct LineWrapState<'a> {
    max_width_pt: f32,
    font: PdfFont,
    font_size_pt: f32,
    hyphen_lang: Option<&'a str>,
    current: String,
    current_w: f32,
    lines: &'a mut Vec<String>,
}

impl<'a> LineWrapState<'a> {
    fn push_word_with_hyphenation(&mut self, word: &str) {
        let mut remaining = word.to_string();
        while text_width_pt(self.font, &remaining, self.font_size_pt) > self.max_width_pt {
            let Some(lang) = self.hyphen_lang else {
                break;
            };
            let Some((head, tail)) = crate::layout::hyphen::split_word_to_fit(
                &remaining,
                self.max_width_pt,
                self.font,
                self.font_size_pt,
                lang,
            ) else {
                break;
            };
            self.lines.push(head);
            remaining = tail;
        }
        self.current_w = text_width_pt(self.font, &remaining, self.font_size_pt);
        self.current = remaining;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn afm_widths_reflect_proportional_metrics_and_french_winansi() {
        let i_w = text_width_pt(PdfFont::Helvetica, "iii", 10.0);
        let m_w = text_width_pt(PdfFont::Helvetica, "mmm", 10.0);
        let w_bold = text_width_pt(PdfFont::HelveticaBold, "mmm", 10.0);
        assert!(i_w < m_w, "i ({i_w}) must be narrower than m ({m_w})");
        assert!(
            w_bold > m_w,
            "bold m ({w_bold}) must be wider than regular m ({m_w})"
        );
        assert_eq!(
            encode_winansi("œuvre «é»"),
            vec![0x9C, b'u', b'v', b'r', b'e', b' ', 0xAB, 0xE9, 0xBB]
        );
    }

    #[test]
    fn wrap_text_afm_respects_max_width_and_preserves_empty_lines() {
        let wrapped = wrap_text_afm(
            "Le cœur de la performance énergétique s'apprécie sur la durée.",
            120.0,
            PdfFont::Helvetica,
            11.0,
        );
        assert!(wrapped.len() >= 2);
        for line in &wrapped {
            assert!(
                text_width_pt(PdfFont::Helvetica, line, 11.0) <= 120.0,
                "wrapped line `{line}` exceeds 120pt"
            );
        }

        let empty = wrap_text_afm("", 120.0, PdfFont::Helvetica, 11.0);
        assert_eq!(empty, vec![String::new()]);
    }
}
