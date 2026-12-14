use super::{is_block_visible_in_mode, plain_inlines};
use crate::ast::{BlockNode, DocumentAst, InlineNode, ViewMode};
use craft_epub::{Book, Layout, Metadata, Nav, NavItem, NavKind, Resource};
use std::borrow::Cow;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

pub const DEFAULT_EPUB_CSS: &str = include_str!("../../../../styles/epub.css");

#[derive(Debug, Error)]
pub enum EpubError {
    #[error("ePub packaging error: {0}")]
    Package(#[from] craft_epub::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubTocEntry {
    pub href: String,
    pub label: String,
    pub level: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpubChapter {
    pub id: String,
    pub file_name: String,
    pub title: String,
    pub body_xhtml: String,
    pub toc_entries: Vec<EpubTocEntry>,
}

struct ChapterBuilder {
    index: usize,
    title: String,
    has_explicit_title: bool,
    body: String,
    toc_entries: Vec<EpubTocEntry>,
}

impl ChapterBuilder {
    fn new(index: usize, fallback_title: &str) -> Self {
        Self {
            index,
            title: fallback_title.to_string(),
            has_explicit_title: false,
            body: String::new(),
            toc_entries: Vec::new(),
        }
    }

    fn file_name(&self) -> String {
        format!("chapter-{}.xhtml", self.index)
    }

    fn is_empty(&self) -> bool {
        self.body.is_empty() && self.toc_entries.is_empty() && !self.has_explicit_title
    }

    fn finish(self) -> EpubChapter {
        let file_name = self.file_name();
        EpubChapter {
            id: format!("chapter-{}", self.index),
            file_name,
            title: self.title,
            body_xhtml: self.body,
            toc_entries: self.toc_entries,
        }
    }
}

/// Project a `DocumentAst` into reflowable ePub 3 chapters (read-only, GDPR-purged).
///
/// - Physical purge: `OnlyPrint`, `OnlyWeb`, `OnlySlide`, `OnlyMindMap` and `PageBreak`
///   blocks are excluded.
/// - Editorial privacy: `Heading.note`, `presenter_notes`, `status` and `collapsed` are
///   never emitted.
/// - Chaptering: each visible `h1` starts a new chapter when the current chapter already
///   contains content.
pub fn build_epub_chapters(doc: &DocumentAst) -> Vec<EpubChapter> {
    let calc_ctx = crate::model::calc::CalcDocumentContext::from_doc(doc);
    let fallback_title = normalized_title(&doc.title);
    let mut chapters: Vec<EpubChapter> = Vec::new();
    let mut current = ChapterBuilder::new(1, fallback_title);

    for block in &doc.blocks {
        if !is_block_visible_in_mode(block, ViewMode::Epub) {
            continue;
        }

        match block {
            BlockNode::Heading {
                id,
                level,
                children,
                ..
            } => {
                let lvl = (*level).clamp(1, 5);
                let label = calc_ctx.resolve_inline_text(&plain_inlines(children));
                let display_label = if label.trim().is_empty() {
                    fallback_title.to_string()
                } else {
                    label
                };

                if lvl == 1 && !current.is_empty() {
                    let next_idx = current.index + 1;
                    chapters.push(current.finish());
                    current = ChapterBuilder::new(next_idx, &display_label);
                    current.has_explicit_title = true;
                } else if lvl == 1 && !current.has_explicit_title {
                    current.title = display_label.clone();
                    current.has_explicit_title = true;
                }

                let anchor = format!("h-{}", id.0);
                let href = format!("{}#{anchor}", current.file_name());
                current.toc_entries.push(EpubTocEntry {
                    href,
                    label: display_label,
                    level: lvl,
                });
                current.body.push_str(&format!(
                    "<h{lvl} id=\"{anchor}\">{}</h{lvl}>\n",
                    render_xhtml_inlines_with_calc(children, &calc_ctx)
                ));
            }
            BlockNode::Paragraph { children, .. } => {
                current.body.push_str(&format!(
                    "<p>{}</p>\n",
                    render_xhtml_inlines_with_calc(children, &calc_ctx)
                ));
            }
            BlockNode::Blockquote { children, .. } => {
                current.body.push_str(&format!(
                    "<blockquote><p>{}</p></blockquote>\n",
                    render_xhtml_inlines_with_calc(children, &calc_ctx)
                ));
            }
            BlockNode::List { ordered, items, .. } => {
                let tag = if *ordered { "ol" } else { "ul" };
                current.body.push_str(&format!("<{tag}>\n"));
                for item in items {
                    current.body.push_str(&format!(
                        "<li>{}</li>\n",
                        render_xhtml_inlines_with_calc(item, &calc_ctx)
                    ));
                }
                current.body.push_str(&format!("</{tag}>\n"));
            }
            BlockNode::Aside {
                kind,
                title,
                children,
                ..
            } => {
                let class_name = sanitize_css_class(kind);
                current.body.push_str(&format!(
                    "<aside class=\"{class_name}\"><h4>{}</h4><p>{}</p></aside>\n",
                    escape_xml(title),
                    render_xhtml_inlines_with_calc(children, &calc_ctx)
                ));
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
                    .map(|u| format!(" <a href=\"{0}\">{0}</a>", escape_xml(u)))
                    .unwrap_or_default();
                current.body.push_str(&format!(
                    "<figure><img src=\"medias/{}.avif\" alt=\"{}\"/><figcaption>{}{}</figcaption></figure>\n",
                    escape_xml(media_id),
                    escape_xml(alt),
                    escape_xml(alt),
                    link
                ));
            }
            BlockNode::Calc { model, .. } => {
                let table = crate::model::calc::project_table(model, &model.default_view);
                current
                    .body
                    .push_str(&crate::model::calc::render_calc_table_html(
                        &table, false, true,
                    ));
            }
            BlockNode::Table {
                title,
                headers,
                rows,
                ..
            } => {
                current
                    .body
                    .push_str(&crate::model::lists::render_semantic_table_html(
                        title.as_deref(),
                        headers,
                        rows,
                    ));
            }
            BlockNode::StructuredList { list, .. } => {
                let projected = crate::model::lists::project_list(list, None);
                current
                    .body
                    .push_str(&crate::model::lists::render_list_cards_html(&projected));
            }
            BlockNode::ThematicBreak { .. } => {
                current.body.push_str("<hr/>\n");
            }
            BlockNode::PageBreak { .. } => {}
        }
    }

    if current.is_empty() && chapters.is_empty() {
        current.body = format!("<h1>{}</h1>\n", escape_xml(fallback_title));
    }
    if !current.is_empty() {
        chapters.push(current.finish());
    }

    chapters
}

/// Render a read-only, GDPR-purged reflowable ePub reader HTML fragment for the UI preview.
pub fn render_epub_reader_html(doc: &DocumentAst) -> String {
    let chapters = build_epub_chapters(doc);
    let toc_entries: Vec<&EpubTocEntry> = chapters
        .iter()
        .flat_map(|ch| ch.toc_entries.iter())
        .collect();

    let mut out = String::from("<section class=\"epub-reader\">\n");
    if !toc_entries.is_empty() {
        out.push_str("<nav id=\"toc\" class=\"epub-toc\"><ol>\n");
        for entry in toc_entries {
            let anchor = entry
                .href
                .split_once('#')
                .map(|(_, a)| a)
                .unwrap_or(&entry.href);
            out.push_str(&format!(
                "<li class=\"epub-toc-lvl-{}\"><a href=\"#{}\">{}</a></li>\n",
                entry.level.clamp(1, 5),
                escape_xml(anchor),
                escape_xml(&entry.label)
            ));
        }
        out.push_str("</ol></nav>\n");
    }

    for (idx, ch) in chapters.iter().enumerate() {
        if idx > 0 {
            out.push_str("<hr class=\"epub-chapter-sep\"/>\n");
        }
        out.push_str(&format!(
            "<article class=\"epub-chapter\" data-chapter-id=\"{}\">\n{}</article>\n",
            escape_xml(&ch.id),
            ch.body_xhtml
        ));
    }
    out.push_str("</section>\n");
    out
}

pub fn export_epub_bytes(doc: &DocumentAst) -> Result<Vec<u8>, EpubError> {
    export_epub_bytes_with_css(doc, DEFAULT_EPUB_CSS)
}

pub fn export_epub_bytes_with_css(doc: &DocumentAst, css: &str) -> Result<Vec<u8>, EpubError> {
    let title = normalized_title(&doc.title);
    let language = normalize_bcp47_language(&doc.language);
    let identifier = craft_epub::urn_uuid(&format!("odv:{title}:{language}"));
    let creators = if doc.author.trim().is_empty() {
        Vec::new()
    } else {
        vec![doc.author.trim().to_string()]
    };

    let chapters = build_epub_chapters(doc);
    let mut resources = Vec::with_capacity(chapters.len() + 1);
    resources.push(Resource::new(
        "style-epub",
        "styles/epub.css",
        "text/css",
        Cow::Borrowed(css.as_bytes()),
    ));

    let head = "<link rel=\"stylesheet\" type=\"text/css\" href=\"styles/epub.css\"/>";
    let mut spine = Vec::with_capacity(chapters.len());
    let mut nav_items = Vec::new();

    for ch in chapters {
        let doc_xhtml = craft_epub::xhtml(&language, &ch.title, head, "", &ch.body_xhtml);
        spine.push(ch.id.clone());
        resources.push(Resource::new(
            ch.id,
            ch.file_name,
            "application/xhtml+xml",
            Cow::Owned(doc_xhtml.into_bytes()),
        ));
        for entry in ch.toc_entries {
            nav_items.push(NavItem {
                href: entry.href,
                label: entry.label,
                level: entry.level,
            });
        }
    }

    let book = Book {
        metadata: Metadata {
            identifier,
            title: title.to_string(),
            language: language.clone(),
            creators,
            subjects: Vec::new(),
            description: None,
            modified: current_utc_w3cdtf(),
            generator: Some(concat!("odv-core/", env!("CARGO_PKG_VERSION")).to_string()),
        },
        layout: Layout::Reflowable,
        resources,
        spine,
        nav: Nav {
            kind: NavKind::Toc,
            heading: craft_epub::contents_title(&language).to_string(),
            items: nav_items,
        },
        ncx: true,
    };

    Ok(craft_epub::write(&book)?)
}

fn normalized_title(title: &str) -> &str {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        "Untitled"
    } else {
        trimmed
    }
}

fn normalize_bcp47_language(raw: &str) -> String {
    let candidate = raw.trim().replace('_', "-");
    if craft_epub::valid_language_tag(&candidate) {
        candidate
    } else {
        "und".to_string()
    }
}

fn sanitize_css_class(raw: &str) -> String {
    let filtered: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if filtered.trim_matches('-').is_empty() {
        "callout".to_string()
    } else {
        filtered
    }
}

fn render_xhtml_inlines_with_calc(
    nodes: &[InlineNode],
    calc_ctx: &crate::model::calc::CalcDocumentContext,
) -> String {
    let mut out = String::new();
    for node in nodes {
        match node {
            InlineNode::Text { text } => {
                let resolved = calc_ctx.resolve_inline_text(text);
                out.push_str(&escape_xml(&resolved));
            }
            InlineNode::Strong { children } => {
                out.push_str("<strong>");
                out.push_str(&render_xhtml_inlines_with_calc(children, calc_ctx));
                out.push_str("</strong>");
            }
            InlineNode::Emphasis { children } => {
                out.push_str("<em>");
                out.push_str(&render_xhtml_inlines_with_calc(children, calc_ctx));
                out.push_str("</em>");
            }
            InlineNode::Code { text } => {
                out.push_str("<code>");
                out.push_str(&escape_xml(text));
                out.push_str("</code>");
            }
        }
    }
    out
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn current_utc_w3cdtf() -> String {
    let Ok(duration) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return "1970-01-01T00:00:00Z".to_string();
    };
    let secs = duration.as_secs();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Convert days since 1970-01-01 UTC to `(year, month, day)` in the proleptic Gregorian calendar.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BreakTarget, Visibility};
    use craft_epub::{Epub, is_epub};

    #[test]
    fn contract_epub_roundtrip_toc_gdpr_purge_and_no_inline_styles() {
        let mut doc = DocumentAst::new("Open Publishing Guide", "fr");
        doc.author = "Ada Lovelace".to_string();

        let h1_a = doc.push_heading(1, "Chapitre Un", Some("NOTE_BRANCHE_SECRETE".into()));
        doc.set_presenter_note(h1_a, Some("ANTISECHE_ORATEUR_CONFIDENTIELLE".into()));
        let p_rich = doc.alloc_id();
        doc.blocks.push(BlockNode::Paragraph {
            id: p_rich,
            children: vec![
                InlineNode::Text {
                    text: "Texte fluide avec ".into(),
                },
                InlineNode::Strong {
                    children: vec![InlineNode::Text {
                        text: "gras".into(),
                    }],
                },
                InlineNode::Text { text: ", ".into() },
                InlineNode::Emphasis {
                    children: vec![InlineNode::Text {
                        text: "italique".into(),
                    }],
                },
                InlineNode::Text {
                    text: " et ".into(),
                },
                InlineNode::Code {
                    text: "code()".into(),
                },
                InlineNode::Text { text: ".".into() },
            ],
            visibility: Visibility::All,
        });
        doc.push_heading(2, "Section 1.1", None);
        doc.push_heading(3, "Sous-section 1.1.1", None);
        doc.push_heading(4, "Point 1.1.1.1", None);
        doc.push_heading(5, "Détail 1.1.1.1.1", None);
        doc.push_list(
            true,
            vec!["Premier item".into(), "Second item".into()],
            Visibility::All,
        );
        let bq_id = doc.alloc_id();
        doc.blocks.push(BlockNode::Blockquote {
            id: bq_id,
            children: vec![InlineNode::Text {
                text: "Une citation sobre.".into(),
            }],
            visibility: Visibility::All,
        });
        let aside_id = doc.alloc_id();
        doc.blocks.push(BlockNode::Aside {
            id: aside_id,
            kind: "encadre-focus".into(),
            title: "À retenir".into(),
            children: vec![InlineNode::Text {
                text: "Encadré visible en ePub.".into(),
            }],
            visibility: Visibility::OnlyEpub,
        });
        doc.push_thematic_break();
        doc.push_paragraph("DONNEE_RGPD_ONLY_PRINT", Visibility::OnlyPrint);
        doc.push_heading_with_visibility(2, "TITRE_RGPD_ONLY_PRINT", None, Visibility::OnlyPrint);
        doc.push_paragraph("BLOC_WEB_UNIQUEMENT", Visibility::OnlyWeb);
        doc.push_paragraph("BLOC_SLIDE_UNIQUEMENT", Visibility::OnlySlide);
        doc.push_heading_with_visibility(2, "TITRE_MINDMAP_SEUL", None, Visibility::OnlyMindMap);
        doc.push_page_break(BreakTarget::Print);

        doc.push_heading(1, "Chapitre Deux", None);
        doc.push_paragraph("Suite du livre numérique.", Visibility::All);

        let snapshot = doc.clone();
        let bytes = export_epub_bytes(&doc).expect("ePub export must succeed");
        assert_eq!(doc, snapshot, "projection must never mutate the AST");
        assert!(is_epub(&bytes), "output must start with EPUB OCF header");

        let mut epub = Epub::open(&bytes).expect("craft-epub must read back generated ePub");
        assert_eq!(epub.package.version, "3.0");
        assert_eq!(epub.package.title, "Open Publishing Guide");
        assert_eq!(epub.package.creators, vec!["Ada Lovelace".to_string()]);
        assert_eq!(epub.package.language.as_deref(), Some("fr"));
        assert!(!epub.package.pre_paginated);
        assert!(epub.contains("OEBPS/styles/epub.css"));

        let spine_paths: Vec<String> = epub
            .package
            .spine_paths()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            spine_paths,
            vec![
                "OEBPS/chapter-1.xhtml".to_string(),
                "OEBPS/chapter-2.xhtml".to_string()
            ]
        );

        let toc = epub.toc().expect("ePub TOC must parse");
        let toc_labels: Vec<(&str, u8)> = toc.iter().map(|e| (e.label.as_str(), e.level)).collect();
        assert_eq!(
            toc_labels,
            vec![
                ("Chapitre Un", 1),
                ("Section 1.1", 2),
                ("Sous-section 1.1.1", 3),
                ("Point 1.1.1.1", 4),
                ("Détail 1.1.1.1.1", 5),
                ("Chapitre Deux", 1),
            ]
        );

        for path in &spine_paths {
            let raw = epub
                .read(path)
                .expect("reading spine item must succeed")
                .expect("spine item must exist");
            let xhtml = String::from_utf8(raw).expect("chapter XHTML must be UTF-8");
            assert!(!xhtml.contains("DONNEE_RGPD_ONLY_PRINT"));
            assert!(!xhtml.contains("TITRE_RGPD_ONLY_PRINT"));
            assert!(!xhtml.contains("NOTE_BRANCHE_SECRETE"));
            assert!(!xhtml.contains("ANTISECHE_ORATEUR_CONFIDENTIELLE"));
            assert!(!xhtml.contains("BLOC_WEB_UNIQUEMENT"));
            assert!(!xhtml.contains("BLOC_SLIDE_UNIQUEMENT"));
            assert!(!xhtml.contains("TITRE_MINDMAP_SEUL"));
            assert!(!xhtml.contains("style="), "no inline styles allowed");
            assert!(!xhtml.contains("<div"), "no arbitrary <div> allowed");
            assert!(!xhtml.contains("<span"), "no arbitrary <span> allowed");
        }

        let ch1 = String::from_utf8(epub.read("OEBPS/chapter-1.xhtml").unwrap().unwrap()).unwrap();
        assert!(ch1.contains("<strong>gras</strong>"));
        assert!(ch1.contains("<em>italique</em>"));
        assert!(ch1.contains("<code>code()</code>"));
        assert!(ch1.contains("Encadré visible en ePub."));
        assert!(ch1.contains("<hr/>"));

        let nav = String::from_utf8(epub.read("OEBPS/nav.xhtml").unwrap().unwrap()).unwrap();
        assert!(!nav.contains("TITRE_RGPD_ONLY_PRINT"));
        assert!(!nav.contains("TITRE_MINDMAP_SEUL"));

        let ncx = String::from_utf8(epub.read("OEBPS/toc.ncx").unwrap().unwrap()).unwrap();
        assert!(ncx.contains("Chapitre Un"));
        assert!(ncx.contains("Chapitre Deux"));
        assert!(!ncx.contains("TITRE_RGPD_ONLY_PRINT"));
    }

    #[test]
    fn contract_epub_only_print_document_produces_valid_empty_shell_without_leak() {
        let mut doc = DocumentAst::new("Confidential Letter", "fr");
        doc.push_heading_with_visibility(1, "CONFIDENTIAL_HEADING", None, Visibility::OnlyPrint);
        doc.push_paragraph("CONFIDENTIAL_BODY", Visibility::OnlyPrint);

        let bytes = export_epub_bytes(&doc).expect("ePub export must still produce a valid shell");
        let mut epub = Epub::open(&bytes).expect("craft-epub must open minimal shell");
        let spine_paths: Vec<String> = epub
            .package
            .spine_paths()
            .map(ToString::to_string)
            .collect();
        assert_eq!(spine_paths.len(), 1);
        let ch1 = String::from_utf8(epub.read(&spine_paths[0]).unwrap().unwrap()).unwrap();
        assert!(ch1.contains("Confidential Letter"));
        assert!(!ch1.contains("CONFIDENTIAL_HEADING"));
        assert!(!ch1.contains("CONFIDENTIAL_BODY"));
    }
}
