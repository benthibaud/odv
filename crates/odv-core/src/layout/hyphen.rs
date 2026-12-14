use crate::layout::afm::{PdfFont, text_width_pt};

/// Map a BCP 47 language tag (`fr`, `fr-FR`, `en`, `en-US`, ...) to a `hypher::Lang`.
pub fn parse_hyphen_lang(tag: &str) -> Option<hypher::Lang> {
    let primary = tag.trim().split(['-', '_']).next().unwrap_or("");
    if primary.eq_ignore_ascii_case("fr") {
        Some(hypher::Lang::French)
    } else if primary.eq_ignore_ascii_case("en") {
        Some(hypher::Lang::English)
    } else {
        None
    }
}

/// Split `word` into hyphenation syllables for `language` (`fr` or `en`),
/// enforcing at least 5 alphabetic characters and >= 2 characters before/after any break.
pub fn hyphenate_word(word: &str, language: &str) -> Vec<String> {
    let Some(lang) = parse_hyphen_lang(language) else {
        return vec![word.to_string()];
    };
    let alpha_count = word.chars().filter(|c| c.is_alphabetic()).count();
    if alpha_count < 5 {
        return vec![word.to_string()];
    }

    let mut syllables: Vec<String> = hypher::hyphenate(word, lang).map(str::to_string).collect();
    if syllables.len() <= 1 {
        return vec![word.to_string()];
    }

    // Enforce >= 2 chars before the first hyphen
    while syllables.len() > 1 && syllables[0].chars().count() < 2 {
        let next = syllables.remove(1);
        syllables[0].push_str(&next);
    }

    // Enforce >= 2 chars after the last hyphen
    while syllables.len() > 1 && syllables[syllables.len() - 1].chars().count() < 2 {
        if let Some(last) = syllables.pop()
            && let Some(prev) = syllables.last_mut()
        {
            prev.push_str(&last);
        }
    }

    if syllables.is_empty() {
        vec![word.to_string()]
    } else {
        syllables
    }
}

/// Find the longest hyphenated prefix of `word` (with trailing `-`) that fits within `max_width_pt`.
pub fn split_word_to_fit(
    word: &str,
    max_width_pt: f32,
    font: PdfFont,
    font_size_pt: f32,
    language: &str,
) -> Option<(String, String)> {
    let syllables = hyphenate_word(word, language);
    if syllables.len() < 2 {
        return None;
    }

    for split_idx in (1..syllables.len()).rev() {
        let prefix = syllables[..split_idx].concat();
        let with_hyphen = format!("{prefix}-");
        if text_width_pt(font, &with_hyphen, font_size_pt) <= max_width_pt {
            let suffix = syllables[split_idx..].concat();
            return Some((with_hyphen, suffix));
        }
    }
    None
}

/// Compute Unicode UAX #14 line-break byte offsets using `craft-text`.
pub fn segment_line_breaks(text: &str, language: Option<&str>) -> Vec<usize> {
    let opts = craft_text::segment::Options::for_language(language);
    craft_text::segment::line_breaks(text, &opts)
        .into_iter()
        .map(|brk| brk.offset)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyphenates_french_and_english_words() {
        let fr = hyphenate_word("anticonstitutionnellement", "fr-FR");
        assert!(fr.len() >= 4, "expected multiple French syllables: {fr:?}");
        assert_eq!(fr.concat(), "anticonstitutionnellement");
        assert!(fr[0].chars().count() >= 2);
        assert!(fr.last().unwrap().chars().count() >= 2);

        let en = hyphenate_word("internationalization", "en-US");
        assert!(en.len() >= 4, "expected multiple English syllables: {en:?}");
        assert_eq!(en.concat(), "internationalization");
        assert!(en[0].chars().count() >= 2);
        assert!(en.last().unwrap().chars().count() >= 2);

        // Short words are not hyphenated
        assert_eq!(hyphenate_word("chat", "fr"), vec!["chat"]);
    }

    #[test]
    fn segment_line_breaks_uses_craft_text_uax14() {
        let breaks = segment_line_breaks("Bonjour le monde", Some("fr"));
        assert!(!breaks.is_empty());
        assert_eq!(breaks.last().copied(), Some("Bonjour le monde".len()));
    }
}
