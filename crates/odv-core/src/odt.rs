use std::collections::{BTreeMap, HashMap};

use craft_odf::{Limits, Package, PackageWriter, mime};
use roxmltree::Node;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ast::{
    BlockNode, BreakTarget, CURRENT_SCHEMA_VERSION, DocumentAst, InlineNode, PresentationConfig,
    TopicStatus, ViewMode, Visibility,
};
use crate::document_view::plain_inlines;
use crate::format::OdvPackage;
use crate::media::{
    avif_entry_name, decode_avif_to_png, is_valid_png, png_fallback_entry_name, validate_media_id,
};
use crate::projection::is_block_visible_in_mode;

pub const SOURCE_META_PATH: &str = "odv/source-meta.json";

const FALLBACK_TOKENS_CSS: &str = include_str!("../../../styles/tokens.css");
const FALLBACK_DOCUMENT_CSS: &str = include_str!("../../../styles/document.css");

#[derive(Debug, Error)]
pub enum OdtError {
    #[error("ODF package error: {0}")]
    Package(#[from] craft_odf::Error),
    #[error("Missing required ODT entry: {0}")]
    MissingEntry(&'static str),
    #[error("Invalid UTF-8 in ODT XML: {0}")]
    Utf8(#[from] std::str::Utf8Error),
    #[error("XML parse error in ODT: {0}")]
    Xml(#[from] roxmltree::Error),
    #[error("JSON error in ODV capsule: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Missing <office:text> in ODT content.xml")]
    MissingOfficeText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OdtBlockMeta {
    pub kind: String,
    #[serde(default)]
    pub visibility: Visibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<TopicStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aside_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aside_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presenter_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_alt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_paper_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OdtSourceCapsule {
    pub schema_version: u32,
    pub title: String,
    #[serde(default)]
    pub author: String,
    pub language: String,
    #[serde(default)]
    pub styles: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub presenter_notes: BTreeMap<u64, String>,
    #[serde(default, skip_serializing_if = "PresentationConfig::is_default")]
    pub presentation: PresentationConfig,
    #[serde(default)]
    pub block_meta: Vec<OdtBlockMeta>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OdtImportResult {
    pub document: DocumentAst,
    pub styles: BTreeMap<String, String>,
    pub capsule_restored: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct OdtStyleProps {
    bold: bool,
    italic: bool,
    code: bool,
    break_before_page: bool,
}

struct CssTheme {
    font_sans: String,
    font_serif: String,
    font_mono: String,
    ink_hex: String,
    accent_hex: String,
    base_pt: f32,
    scale: f32,
}

impl Default for CssTheme {
    fn default() -> Self {
        Self {
            font_sans: "Liberation Sans".to_string(),
            font_serif: "Liberation Serif".to_string(),
            font_mono: "Liberation Mono".to_string(),
            ink_hex: "#1f2328".to_string(),
            accent_hex: "#1d4ed8".to_string(),
            base_pt: 11.0,
            scale: 1.25,
        }
    }
}

/// Export a semantic `DocumentAst` and its CSS stylesheets into an ODF `.odt` archive
/// using `craft-odf`, embedding an `odv/source-meta.json` round-trip capsule.
pub fn export_odt_bytes(
    doc: &DocumentAst,
    styles: &BTreeMap<String, String>,
) -> Result<Vec<u8>, OdtError> {
    export_odt_bytes_with_medias(doc, styles, &BTreeMap::new())
}

/// Export a semantic `DocumentAst`, CSS stylesheets and static PNG media fallbacks into `.odt`.
pub fn export_odt_bytes_with_medias(
    doc: &DocumentAst,
    styles: &BTreeMap<String, String>,
    medias: &BTreeMap<String, Vec<u8>>,
) -> Result<Vec<u8>, OdtError> {
    let effective_styles = effective_styles_map(styles);
    let theme = extract_css_theme(&effective_styles);

    let meta_xml = build_meta_xml(doc);
    let styles_xml = build_styles_xml(&theme);
    let (content_xml, block_meta, embedded_pngs) = build_content_xml(doc, medias);

    let capsule = OdtSourceCapsule {
        schema_version: CURRENT_SCHEMA_VERSION,
        title: doc.title.clone(),
        author: doc.author.clone(),
        language: doc.language.clone(),
        styles: effective_styles,
        presenter_notes: doc.presenter_notes.clone(),
        presentation: doc.presentation,
        block_meta,
    };
    let capsule_json = serde_json::to_vec_pretty(&capsule)?;

    let mut writer = PackageWriter::new(mime::TEXT);
    writer.file("meta.xml", "text/xml", meta_xml.as_bytes());
    writer.file("styles.xml", "text/xml", styles_xml.as_bytes());
    writer.file("content.xml", "text/xml", content_xml.as_bytes());
    for (entry_path, png_bytes) in &embedded_pngs {
        writer.file(entry_path, "image/png", png_bytes);
    }
    writer.file(SOURCE_META_PATH, "application/json", &capsule_json);

    Ok(writer.finish()?)
}

/// Export a full `OdvPackage` to `.odt` bytes, embedding static PNG fallbacks for media blocks.
pub fn export_odv_package_to_odt(pkg: &OdvPackage) -> Result<Vec<u8>, OdtError> {
    export_odt_bytes_with_medias(&pkg.document, &pkg.styles, &pkg.medias)
}

/// Import an OpenDocument Text (`.odt`) archive into a cleaned semantic `DocumentAst`
/// plus optional restored ODV capsule data.
pub fn import_odt_package(
    bytes: &[u8],
    default_language: &str,
) -> Result<OdtImportResult, OdtError> {
    let mut pkg = Package::open(bytes, &Limits::DEFAULT)?;

    let mut title = String::new();
    let mut author = String::new();
    let mut language = default_language.to_string();

    if let Some(meta_bytes) = pkg.read("meta.xml")?
        && let Ok(meta_xml) = std::str::from_utf8(&meta_bytes)
        && let Ok(meta_doc) = roxmltree::Document::parse(meta_xml)
    {
        for node in meta_doc.descendants() {
            match node.tag_name().name() {
                "title" => {
                    if let Some(t) = node.text()
                        && !t.trim().is_empty()
                    {
                        title = t.trim().to_string();
                    }
                }
                "creator" => {
                    if let Some(c) = node.text()
                        && !c.trim().is_empty()
                    {
                        author = c.trim().to_string();
                    }
                }
                "language" => {
                    if let Some(l) = node.text()
                        && !l.trim().is_empty()
                    {
                        language = l.trim().to_string();
                    }
                }
                _ => {}
            }
        }
    }

    let mut styles = HashMap::new();
    let mut list_styles_ordered = HashMap::new();
    if let Some(styles_bytes) = pkg.read("styles.xml")?
        && let Ok(styles_xml) = std::str::from_utf8(&styles_bytes)
        && let Ok(styles_doc) = roxmltree::Document::parse(styles_xml)
    {
        collect_styles_from_doc(&styles_doc, &mut styles, &mut list_styles_ordered);
    }

    let content_bytes = pkg
        .read("content.xml")?
        .ok_or(OdtError::MissingEntry("content.xml"))?;
    let content_xml = std::str::from_utf8(&content_bytes)?;
    let xml = roxmltree::Document::parse(content_xml)?;

    collect_styles_from_doc(&xml, &mut styles, &mut list_styles_ordered);

    let mut doc = DocumentAst::new(
        if title.is_empty() {
            "Document ODT"
        } else {
            &title
        },
        language,
    );
    doc.author = author;

    let Some(office_text) = xml
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "text")
    else {
        return Err(OdtError::MissingOfficeText);
    };

    for child in office_text.children().filter(|n| n.is_element()) {
        let style_name = attr_local(child, "style-name");
        if let Some(props) = style_name.and_then(|s| styles.get(s))
            && props.break_before_page
            && !doc.blocks.is_empty()
        {
            let pb_id = doc.alloc_id();
            doc.blocks.push(BlockNode::PageBreak {
                id: pb_id,
                target: BreakTarget::Print,
            });
        }

        match child.tag_name().name() {
            "h" => {
                let level = attr_local(child, "outline-level")
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(1)
                    .clamp(1, 5);
                let inlines = collect_inlines(child, &styles, OdtStyleProps::default());
                if title.is_empty() && level == 1 {
                    let heading_plain = plain_inlines(&inlines);
                    if !heading_plain.is_empty() {
                        title = heading_plain.clone();
                        doc.title = heading_plain;
                    }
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
            }
            "p" => {
                if style_name == Some("OdvThematicBreak") {
                    let id = doc.alloc_id();
                    doc.blocks.push(BlockNode::ThematicBreak { id });
                    continue;
                }
                if style_name == Some("OdvPageBreak") {
                    let id = doc.alloc_id();
                    doc.blocks.push(BlockNode::PageBreak {
                        id,
                        target: BreakTarget::Print,
                    });
                    continue;
                }
                let inlines = collect_inlines(child, &styles, OdtStyleProps::default());
                if !plain_inlines(&inlines).trim().is_empty() {
                    let id = doc.alloc_id();
                    if is_blockquote_style(style_name) {
                        doc.blocks.push(BlockNode::Blockquote {
                            id,
                            children: inlines,
                            visibility: Visibility::All,
                        });
                    } else if style_name == Some("OdvAside") {
                        doc.blocks.push(BlockNode::Aside {
                            id,
                            kind: "callout".to_string(),
                            title: String::new(),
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
            }
            "list" => {
                let ordered = style_name
                    .and_then(|s| list_styles_ordered.get(s).copied())
                    .unwrap_or_else(|| style_name == Some("OdvOrderedList"));
                let mut items = Vec::new();
                for li in child
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "list-item")
                {
                    let mut item_inlines = Vec::new();
                    for p in li
                        .children()
                        .filter(|n| n.is_element() && n.tag_name().name() == "p")
                    {
                        if !item_inlines.is_empty() {
                            item_inlines.push(InlineNode::Text { text: " ".into() });
                        }
                        item_inlines.extend(collect_inlines(p, &styles, OdtStyleProps::default()));
                    }
                    if !plain_inlines(&item_inlines).trim().is_empty() {
                        items.push(item_inlines);
                    }
                }
                if !items.is_empty() {
                    let id = doc.alloc_id();
                    doc.blocks.push(BlockNode::List {
                        id,
                        ordered,
                        items,
                        visibility: Visibility::All,
                    });
                }
            }
            _ => {}
        }
    }

    if doc.blocks.is_empty() {
        doc.push_paragraph("", Visibility::All);
    }

    let mut restored_styles = BTreeMap::new();
    let mut capsule_restored = false;

    if let Some(capsule_bytes) = pkg.read(SOURCE_META_PATH)?
        && let Ok(capsule) = serde_json::from_slice::<OdtSourceCapsule>(&capsule_bytes)
        && capsule.schema_version <= CURRENT_SCHEMA_VERSION
    {
        apply_source_capsule(&mut doc, &capsule);
        restored_styles = capsule.styles;
        capsule_restored = true;
    }

    Ok(OdtImportResult {
        document: doc,
        styles: restored_styles,
        capsule_restored,
    })
}

/// Import an OpenDocument Text (`.odt`) archive into a semantic `DocumentAst`.
pub fn import_odt_bytes(bytes: &[u8], default_language: &str) -> Result<DocumentAst, String> {
    import_odt_package(bytes, default_language)
        .map(|res| res.document)
        .map_err(|err| err.to_string())
}

fn effective_styles_map(styles: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = styles.clone();
    out.entry("tokens.css".to_string())
        .or_insert_with(|| FALLBACK_TOKENS_CSS.to_string());
    out.entry("document.css".to_string())
        .or_insert_with(|| FALLBACK_DOCUMENT_CSS.to_string());
    out
}

fn extract_css_theme(styles: &BTreeMap<String, String>) -> CssTheme {
    let mut theme = CssTheme::default();
    let mut vars = HashMap::new();
    for css in styles.values() {
        collect_css_vars(css, &mut vars);
    }
    if let Some(sans) = vars.get("--font-sans").and_then(|v| first_font_name(v)) {
        theme.font_sans = sans;
    }
    if let Some(serif) = vars.get("--font-serif").and_then(|v| first_font_name(v)) {
        theme.font_serif = serif;
    }
    if let Some(mono) = vars.get("--font-mono").and_then(|v| first_font_name(v)) {
        theme.font_mono = mono;
    }
    if let Some(ink) = vars
        .get("--ink")
        .or_else(|| vars.get("--chrome-ink"))
        .and_then(|v| sanitize_hex_color(v))
    {
        theme.ink_hex = ink;
    }
    if let Some(accent) = vars
        .get("--accent")
        .or_else(|| vars.get("--chrome-accent"))
        .and_then(|v| sanitize_hex_color(v))
    {
        theme.accent_hex = accent;
    }
    if let Some(scale) = vars
        .get("--type-scale")
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|s| s.is_finite() && *s >= 1.05 && *s <= 2.0)
    {
        theme.scale = scale;
    }
    theme
}

fn collect_css_vars(css: &str, out: &mut HashMap<String, String>) {
    for raw_decl in css.split([';', '{', '}']) {
        let Some((name, val)) = raw_decl.split_once(':') else {
            continue;
        };
        let var_name = name.trim();
        if var_name.starts_with("--") {
            let var_val = val.trim();
            if !var_val.is_empty() {
                out.insert(var_name.to_string(), var_val.to_string());
            }
        }
    }
}

fn first_font_name(raw: &str) -> Option<String> {
    let first = raw.split(',').next()?.trim();
    let unquoted = first.trim_matches(|c| c == '"' || c == '\'').trim();
    if unquoted.is_empty() {
        return None;
    }
    match unquoted.to_ascii_lowercase().as_str() {
        "sans-serif" | "system-ui" => Some("Liberation Sans".to_string()),
        "serif" => Some("Liberation Serif".to_string()),
        "monospace" => Some("Liberation Mono".to_string()),
        _ => Some(unquoted.to_string()),
    }
}

fn sanitize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('#')
        && (trimmed.len() == 7 || trimmed.len() == 4)
        && trimmed[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn build_meta_xml(doc: &DocumentAst) -> String {
    let title = escape_xml(&doc.title);
    let author = escape_xml(&doc.author);
    let lang = escape_xml(if doc.language.trim().is_empty() {
        "en"
    } else {
        doc.language.trim()
    });
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" office:version="1.3">
  <office:meta>
    <meta:generator>odv-core/{version}</meta:generator>
    <dc:title>{title}</dc:title>
    <dc:creator>{author}</dc:creator>
    <dc:language>{lang}</dc:language>
  </office:meta>
</office:document-meta>
"#,
        version = env!("CARGO_PKG_VERSION"),
    )
}

fn build_styles_xml(theme: &CssTheme) -> String {
    let font_sans = escape_xml(&theme.font_sans);
    let font_serif = escape_xml(&theme.font_serif);
    let font_mono = escape_xml(&theme.font_mono);
    let ink = escape_xml(&theme.ink_hex);
    let accent = escape_xml(&theme.accent_hex);

    let h5_pt = theme.base_pt;
    let h4_pt = theme.base_pt * 1.1;
    let h3_pt = theme.base_pt * theme.scale;
    let h2_pt = h3_pt * theme.scale;
    let h1_pt = h2_pt * theme.scale;

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-styles xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" office:version="1.3">
  <office:font-face-decls>
    <style:font-face style:name="OdvSans" svg:font-family="'{font_sans}'"/>
    <style:font-face style:name="OdvSerif" svg:font-family="'{font_serif}'"/>
    <style:font-face style:name="OdvMono" svg:font-family="'{font_mono}'" style:font-pitch="fixed"/>
  </office:font-face-decls>
  <office:styles>
    <style:default-style style:family="paragraph">
      <style:paragraph-properties fo:line-height="155%"/>
      <style:text-properties style:font-name="OdvSans" fo:font-size="{base:.1}pt" fo:color="{ink}"/>
    </style:default-style>
    <style:style style:name="Standard" style:family="paragraph" style:class="text">
      <style:paragraph-properties fo:margin-top="0mm" fo:margin-bottom="3mm"/>
    </style:style>
    <style:style style:name="Heading_20_1" style:display-name="Heading 1" style:family="paragraph" style:parent-style-name="Standard" style:next-style-name="Standard" style:default-outline-level="1">
      <style:paragraph-properties fo:margin-top="6mm" fo:margin-bottom="3mm" fo:keep-with-next="always"/>
      <style:text-properties fo:font-size="{h1:.1}pt" fo:font-weight="bold" fo:color="{accent}"/>
    </style:style>
    <style:style style:name="Heading_20_2" style:display-name="Heading 2" style:family="paragraph" style:parent-style-name="Standard" style:next-style-name="Standard" style:default-outline-level="2">
      <style:paragraph-properties fo:margin-top="5mm" fo:margin-bottom="2.5mm" fo:keep-with-next="always"/>
      <style:text-properties fo:font-size="{h2:.1}pt" fo:font-weight="bold" fo:color="{accent}"/>
    </style:style>
    <style:style style:name="Heading_20_3" style:display-name="Heading 3" style:family="paragraph" style:parent-style-name="Standard" style:next-style-name="Standard" style:default-outline-level="3">
      <style:paragraph-properties fo:margin-top="4mm" fo:margin-bottom="2mm" fo:keep-with-next="always"/>
      <style:text-properties fo:font-size="{h3:.1}pt" fo:font-weight="bold" fo:color="{accent}"/>
    </style:style>
    <style:style style:name="Heading_20_4" style:display-name="Heading 4" style:family="paragraph" style:parent-style-name="Standard" style:next-style-name="Standard" style:default-outline-level="4">
      <style:paragraph-properties fo:margin-top="3.5mm" fo:margin-bottom="1.5mm" fo:keep-with-next="always"/>
      <style:text-properties fo:font-size="{h4:.1}pt" fo:font-weight="bold"/>
    </style:style>
    <style:style style:name="Heading_20_5" style:display-name="Heading 5" style:family="paragraph" style:parent-style-name="Standard" style:next-style-name="Standard" style:default-outline-level="5">
      <style:paragraph-properties fo:margin-top="3mm" fo:margin-bottom="1.5mm" fo:keep-with-next="always"/>
      <style:text-properties fo:font-size="{h5:.1}pt" fo:font-weight="bold"/>
    </style:style>
    <style:style style:name="Quotations" style:family="paragraph" style:parent-style-name="Standard">
      <style:paragraph-properties fo:margin-left="10mm" fo:padding-left="3mm" fo:border-left="1.5pt solid {accent}"/>
      <style:text-properties style:font-name="OdvSerif" fo:font-style="italic"/>
    </style:style>
    <style:style style:name="OdvAside" style:family="paragraph" style:parent-style-name="Standard">
      <style:paragraph-properties fo:margin-left="4mm" fo:padding="3mm" fo:border="0.75pt solid {accent}"/>
    </style:style>
    <style:style style:name="OdvThematicBreak" style:family="paragraph" style:parent-style-name="Standard">
      <style:paragraph-properties fo:margin-top="4mm" fo:margin-bottom="4mm" fo:border-bottom="0.75pt solid #cbd5e1"/>
    </style:style>
    <style:style style:name="OdvPageBreak" style:family="paragraph" style:parent-style-name="Standard">
      <style:paragraph-properties fo:break-before="page"/>
    </style:style>
    <style:style style:name="OdvStrong" style:family="text">
      <style:text-properties fo:font-weight="bold"/>
    </style:style>
    <style:style style:name="OdvEmphasis" style:family="text">
      <style:text-properties fo:font-style="italic"/>
    </style:style>
    <style:style style:name="OdvCode" style:family="text">
      <style:text-properties style:font-name="OdvMono"/>
    </style:style>
    <text:list-style style:name="OdvBulletList">
      <text:list-level-style-bullet text:level="1" text:bullet-char="•"/>
    </text:list-style>
    <text:list-style style:name="OdvOrderedList">
      <text:list-level-style-number text:level="1" style:num-format="1" style:num-suffix="."/>
    </text:list-style>
  </office:styles>
  <office:automatic-styles>
    <style:page-layout style:name="Mpm1">
      <style:page-layout-properties fo:page-width="210mm" fo:page-height="297mm" fo:margin-top="20mm" fo:margin-bottom="20mm" fo:margin-left="20mm" fo:margin-right="20mm"/>
    </style:page-layout>
  </office:automatic-styles>
  <office:master-styles>
    <style:master-page style:name="Standard" style:page-layout-name="Mpm1"/>
  </office:master-styles>
</office:document-styles>
"#,
        base = theme.base_pt,
        h1 = h1_pt,
        h2 = h2_pt,
        h3 = h3_pt,
        h4 = h4_pt,
        h5 = h5_pt,
    )
}

fn build_content_xml(
    doc: &DocumentAst,
    medias: &BTreeMap<String, Vec<u8>>,
) -> (String, Vec<OdtBlockMeta>, BTreeMap<String, Vec<u8>>) {
    let mut body = String::new();
    let mut auto_styles = String::new();
    let mut block_meta = Vec::new();
    let mut embedded_pngs: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut pending_break = false;
    let mut auto_idx = 0usize;

    for block in &doc.blocks {
        if !is_block_visible_in_mode(block, ViewMode::Document) {
            continue;
        }
        if let BlockNode::PageBreak {
            target: BreakTarget::Print,
            ..
        } = block
        {
            if pending_break {
                body.push_str(r#"      <text:p text:style-name="OdvPageBreak"/>"#);
                body.push('\n');
            }
            pending_break = true;
            continue;
        }

        let mut next_auto_style = |parent: &str| -> String {
            auto_idx += 1;
            let name = format!("OdvAutoBreak{auto_idx}");
            auto_styles.push_str(&format!(
                r#"    <style:style style:name="{name}" style:family="paragraph" style:parent-style-name="{parent}"><style:paragraph-properties fo:break-before="page"/></style:style>"#
            ));
            auto_styles.push('\n');
            name
        };

        match block {
            BlockNode::Heading {
                id,
                level,
                children,
                note,
                collapsed,
                status,
                visibility,
            } => {
                let lvl = (*level).clamp(1, 5);
                let parent = format!("Heading_20_{lvl}");
                let style_name = if pending_break {
                    pending_break = false;
                    next_auto_style(&parent)
                } else {
                    parent
                };
                body.push_str(&format!(
                    r#"      <text:h text:style-name="{style_name}" text:outline-level="{lvl}">"#,
                ));
                write_inlines_xml(children, &mut body);
                body.push_str("</text:h>\n");
                block_meta.push(OdtBlockMeta {
                    kind: "heading".to_string(),
                    visibility: *visibility,
                    note: note.clone(),
                    collapsed: *collapsed,
                    status: *status,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::Paragraph {
                id,
                children,
                visibility,
            } => {
                let style_name = if pending_break {
                    pending_break = false;
                    next_auto_style("Standard")
                } else {
                    "Standard".to_string()
                };
                body.push_str(&format!(r#"      <text:p text:style-name="{style_name}">"#));
                write_inlines_xml(children, &mut body);
                body.push_str("</text:p>\n");
                block_meta.push(OdtBlockMeta {
                    kind: "paragraph".to_string(),
                    visibility: *visibility,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::Blockquote {
                id,
                children,
                visibility,
            } => {
                let style_name = if pending_break {
                    pending_break = false;
                    next_auto_style("Quotations")
                } else {
                    "Quotations".to_string()
                };
                body.push_str(&format!(r#"      <text:p text:style-name="{style_name}">"#));
                write_inlines_xml(children, &mut body);
                body.push_str("</text:p>\n");
                block_meta.push(OdtBlockMeta {
                    kind: "blockquote".to_string(),
                    visibility: *visibility,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::Aside {
                id,
                kind,
                title,
                children,
                visibility,
            } => {
                let style_name = if pending_break {
                    pending_break = false;
                    next_auto_style("OdvAside")
                } else {
                    "OdvAside".to_string()
                };
                body.push_str(&format!(r#"      <text:p text:style-name="{style_name}">"#));
                write_inlines_xml(children, &mut body);
                body.push_str("</text:p>\n");
                block_meta.push(OdtBlockMeta {
                    kind: "aside".to_string(),
                    visibility: *visibility,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: Some(kind.clone()),
                    aside_title: Some(title.clone()),
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::List {
                id,
                ordered,
                items,
                visibility,
            } => {
                if pending_break {
                    pending_break = false;
                    body.push_str(r#"      <text:p text:style-name="OdvPageBreak"/>"#);
                    body.push('\n');
                }
                let list_style = if *ordered {
                    "OdvOrderedList"
                } else {
                    "OdvBulletList"
                };
                body.push_str(&format!(
                    r#"      <text:list text:style-name="{list_style}">"#
                ));
                body.push('\n');
                for item in items {
                    body.push_str(r#"        <text:list-item><text:p text:style-name="Standard">"#);
                    write_inlines_xml(item, &mut body);
                    body.push_str("</text:p></text:list-item>\n");
                }
                body.push_str("      </text:list>\n");
                block_meta.push(OdtBlockMeta {
                    kind: "list".to_string(),
                    visibility: *visibility,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::ThematicBreak { id } => {
                let style_name = if pending_break {
                    pending_break = false;
                    next_auto_style("OdvThematicBreak")
                } else {
                    "OdvThematicBreak".to_string()
                };
                body.push_str(&format!(
                    r#"      <text:p text:style-name="{style_name}"/>"#
                ));
                body.push('\n');
                block_meta.push(OdtBlockMeta {
                    kind: "thematic_break".to_string(),
                    visibility: Visibility::All,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::Media {
                id,
                media_id,
                alt,
                paper_url,
                visibility,
            } => {
                let style_name = if pending_break {
                    pending_break = false;
                    next_auto_style("Standard")
                } else {
                    "Standard".to_string()
                };
                body.push_str(&format!(r#"      <text:p text:style-name="{style_name}">"#));
                if let Some(png_bytes) = resolve_odt_png_fallback(media_id, medias) {
                    let pic_path = format!("Pictures/{media_id}.png");
                    embedded_pngs.insert(pic_path.clone(), png_bytes);
                    body.push_str(&format!(
                        r#"<draw:frame draw:name="{}" svg:width="100mm" svg:height="60mm" text:anchor-type="as-char"><draw:image xlink:href="{}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/></draw:frame>"#,
                        escape_xml(media_id),
                        escape_xml(&pic_path),
                    ));
                }
                if !alt.trim().is_empty() {
                    if embedded_pngs.contains_key(&format!("Pictures/{media_id}.png")) {
                        body.push(' ');
                    }
                    body.push_str(&escape_xml(alt));
                }
                if let Some(url) = paper_url.as_deref().filter(|u| !u.trim().is_empty()) {
                    body.push_str(&format!(
                        r#" (<text:a xlink:type="simple" xlink:href="{0}">{0}</text:a>)"#,
                        escape_xml(url)
                    ));
                }
                body.push_str("</text:p>\n");
                block_meta.push(OdtBlockMeta {
                    kind: "media".to_string(),
                    visibility: *visibility,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: Some(media_id.clone()),
                    media_alt: Some(alt.clone()),
                    media_paper_url: paper_url.clone(),
                });
            }
            BlockNode::Calc {
                id,
                model,
                visibility,
            } => {
                let style_name = if pending_break {
                    pending_break = false;
                    next_auto_style("Standard")
                } else {
                    "Standard".to_string()
                };
                let table = crate::model::calc::project_table(model, &model.default_view);
                let summary = crate::model::calc::render_calc_table_plain_summary(&table);
                for line in summary.lines() {
                    body.push_str(&format!(
                        r#"      <text:p text:style-name="{style_name}">{}</text:p>"#,
                        escape_xml(line)
                    ));
                    body.push('\n');
                }
                block_meta.push(OdtBlockMeta {
                    kind: "calc".to_string(),
                    visibility: *visibility,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::Table {
                id,
                title,
                headers,
                rows,
                visibility,
            } => {
                if pending_break {
                    pending_break = false;
                    body.push_str(r#"      <text:p text:style-name="OdvPageBreak"/>"#);
                    body.push('\n');
                }
                if let Some(t) = title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                    body.push_str(&format!(
                        r#"      <text:p text:style-name="Standard">{}</text:p>"#,
                        escape_xml(t)
                    ));
                    body.push('\n');
                }
                write_odt_table(&mut body, headers, rows);
                block_meta.push(OdtBlockMeta {
                    kind: "table".to_string(),
                    visibility: *visibility,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::StructuredList {
                id,
                list,
                visibility,
            } => {
                if pending_break {
                    pending_break = false;
                    body.push_str(r#"      <text:p text:style-name="OdvPageBreak"/>"#);
                    body.push('\n');
                }
                let projected = crate::model::lists::project_list(list, None);
                if !projected.title.trim().is_empty() {
                    body.push_str(&format!(
                        r#"      <text:p text:style-name="Standard">{}</text:p>"#,
                        escape_xml(&projected.title)
                    ));
                    body.push('\n');
                }
                let headers: Vec<String> =
                    projected.columns.iter().map(|c| c.label.clone()).collect();
                let mut rows: Vec<Vec<String>> = Vec::new();
                for group in &projected.groups {
                    for row in &group.rows {
                        rows.push(row.cells.clone());
                    }
                }
                write_odt_table(&mut body, &headers, &rows);
                block_meta.push(OdtBlockMeta {
                    kind: "structured_list".to_string(),
                    visibility: *visibility,
                    note: None,
                    collapsed: false,
                    status: None,
                    aside_kind: None,
                    aside_title: None,
                    presenter_note: doc.presenter_note(*id).map(str::to_string),
                    media_id: None,
                    media_alt: None,
                    media_paper_url: None,
                });
            }
            BlockNode::PageBreak { .. } => {}
        }
    }

    if pending_break {
        body.push_str(r#"      <text:p text:style-name="OdvPageBreak"/>"#);
        body.push('\n');
    }

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" office:version="1.3">
  <office:automatic-styles>
{auto_styles}  </office:automatic-styles>
  <office:body>
    <office:text>
{body}    </office:text>
  </office:body>
</office:document-content>
"#
    );
    (xml, block_meta, embedded_pngs)
}

fn resolve_odt_png_fallback(media_id: &str, medias: &BTreeMap<String, Vec<u8>>) -> Option<Vec<u8>> {
    validate_media_id(media_id).ok()?;
    let png_name = png_fallback_entry_name(media_id);
    if let Some(png_bytes) = medias.get(&png_name)
        && is_valid_png(png_bytes)
    {
        return Some(png_bytes.clone());
    }
    let avif_name = avif_entry_name(media_id);
    let avif_bytes = medias.get(&avif_name)?;
    let (png_bytes, _, _) = decode_avif_to_png(avif_bytes).ok()?;
    Some(png_bytes)
}

fn write_inlines_xml(inlines: &[InlineNode], out: &mut String) {
    for inline in inlines {
        match inline {
            InlineNode::Text { text } => write_escaped_text_with_breaks(text, out),
            InlineNode::Strong { children } => {
                out.push_str(r#"<text:span text:style-name="OdvStrong">"#);
                write_inlines_xml(children, out);
                out.push_str("</text:span>");
            }
            InlineNode::Emphasis { children } => {
                out.push_str(r#"<text:span text:style-name="OdvEmphasis">"#);
                write_inlines_xml(children, out);
                out.push_str("</text:span>");
            }
            InlineNode::Code { text } => {
                out.push_str(r#"<text:span text:style-name="OdvCode">"#);
                write_escaped_text_with_breaks(text, out);
                out.push_str("</text:span>");
            }
        }
    }
}

fn write_escaped_text_with_breaks(text: &str, out: &mut String) {
    for (idx, line) in text.split('\n').enumerate() {
        if idx > 0 {
            out.push_str("<text:line-break/>");
        }
        out.push_str(&escape_xml(line));
    }
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn collect_styles_from_doc(
    xml: &roxmltree::Document<'_>,
    map: &mut HashMap<String, OdtStyleProps>,
    list_styles_ordered: &mut HashMap<String, bool>,
) {
    for node in xml.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "style" => {
                let Some(name) = attr_local(node, "name") else {
                    continue;
                };
                let mut props = OdtStyleProps::default();
                for child in node.children().filter(|n| n.is_element()) {
                    match child.tag_name().name() {
                        "text-properties" => {
                            if attr_local(child, "font-weight") == Some("bold") {
                                props.bold = true;
                            }
                            if attr_local(child, "font-style") == Some("italic") {
                                props.italic = true;
                            }
                            if attr_local(child, "font-name") == Some("OdvMono") {
                                props.code = true;
                            }
                        }
                        "paragraph-properties"
                            if attr_local(child, "break-before") == Some("page") =>
                        {
                            props.break_before_page = true;
                        }
                        _ => {}
                    }
                }
                map.insert(name.to_string(), props);
            }
            "list-style" => {
                if let Some(name) = attr_local(node, "name") {
                    let ordered = node.children().any(|c| {
                        c.is_element() && c.tag_name().name() == "list-level-style-number"
                    });
                    list_styles_ordered.insert(name.to_string(), ordered);
                }
            }
            _ => {}
        }
    }
}

fn is_blockquote_style(style_name: Option<&str>) -> bool {
    let Some(name) = style_name else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower.contains("quotation") || lower.contains("quote") || lower.contains("citation")
}

fn collect_inlines(
    node: Node<'_, '_>,
    styles: &HashMap<String, OdtStyleProps>,
    inherited: OdtStyleProps,
) -> Vec<InlineNode> {
    let mut out = Vec::new();
    for child in node.children() {
        if child.is_text() {
            let txt = child.text().unwrap_or_default();
            if !txt.is_empty() {
                push_styled_text(&mut out, txt, inherited);
            }
        } else if child.is_element() {
            match child.tag_name().name() {
                "span" => {
                    let mut next_style = inherited;
                    if let Some(sname) = attr_local(child, "style-name") {
                        if sname == "OdvCode" {
                            next_style.code = true;
                        }
                        if let Some(sprops) = styles.get(sname) {
                            next_style.bold |= sprops.bold;
                            next_style.italic |= sprops.italic;
                            next_style.code |= sprops.code;
                        }
                    }
                    out.extend(collect_inlines(child, styles, next_style));
                }
                "s" => {
                    let count = attr_local(child, "c")
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, 32);
                    push_styled_text(&mut out, &" ".repeat(count), inherited);
                }
                "tab" => push_styled_text(&mut out, " ", inherited),
                "line-break" => push_styled_text(&mut out, "\n", inherited),
                "soft-page-break" => {}
                _ => out.extend(collect_inlines(child, styles, inherited)),
            }
        }
    }
    if out.is_empty() {
        out.push(InlineNode::Text {
            text: String::new(),
        });
    }
    out
}

fn push_styled_text(out: &mut Vec<InlineNode>, txt: &str, style: OdtStyleProps) {
    if style.code {
        out.push(InlineNode::Code {
            text: txt.to_string(),
        });
        return;
    }
    let leaf = InlineNode::Text {
        text: txt.to_string(),
    };
    let wrapped = match (style.bold, style.italic) {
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
    out.push(wrapped);
}

fn apply_source_capsule(doc: &mut DocumentAst, capsule: &OdtSourceCapsule) {
    if !capsule.title.trim().is_empty() {
        doc.title = capsule.title.clone();
    }
    if !capsule.author.trim().is_empty() {
        doc.author = capsule.author.clone();
    }
    if !capsule.language.trim().is_empty() {
        doc.language = capsule.language.clone();
    }
    doc.presentation = capsule.presentation;

    let mut meta_cursor = 0usize;
    let mut restored_notes = BTreeMap::new();

    for block in &mut doc.blocks {
        let block_kind = match block {
            BlockNode::Heading { .. } => "heading",
            BlockNode::Paragraph { .. } => "paragraph",
            BlockNode::Blockquote { .. } => "blockquote",
            BlockNode::Aside { .. } => "aside",
            BlockNode::List { .. } => "list",
            BlockNode::Media { .. } => "media",
            BlockNode::Calc { .. } => "calc",
            BlockNode::Table { .. } => "table",
            BlockNode::StructuredList { .. } => "structured_list",
            BlockNode::ThematicBreak { .. } => "thematic_break",
            BlockNode::PageBreak { .. } => continue,
        };

        let Some(pos) = capsule.block_meta[meta_cursor..]
            .iter()
            .position(|m| m.kind == block_kind)
        else {
            continue;
        };
        let meta = &capsule.block_meta[meta_cursor + pos];
        meta_cursor += pos + 1;

        let id = block.id();
        if let Some(pnote) = &meta.presenter_note
            && !pnote.trim().is_empty()
        {
            restored_notes.insert(id.0, pnote.clone());
        }

        match block {
            BlockNode::Heading {
                note,
                collapsed,
                status,
                visibility,
                ..
            } => {
                *note = meta.note.clone();
                *collapsed = meta.collapsed;
                *status = meta.status;
                *visibility = meta.visibility;
            }
            BlockNode::Paragraph { visibility, .. }
            | BlockNode::Blockquote { visibility, .. }
            | BlockNode::List { visibility, .. } => {
                *visibility = meta.visibility;
            }
            BlockNode::Aside {
                kind,
                title,
                visibility,
                ..
            } => {
                if let Some(k) = &meta.aside_kind {
                    *kind = k.clone();
                }
                if let Some(t) = &meta.aside_title {
                    *title = t.clone();
                }
                *visibility = meta.visibility;
            }
            BlockNode::Media { visibility, .. }
            | BlockNode::Calc { visibility, .. }
            | BlockNode::Table { visibility, .. }
            | BlockNode::StructuredList { visibility, .. } => {
                *visibility = meta.visibility;
            }
            BlockNode::ThematicBreak { .. } | BlockNode::PageBreak { .. } => {}
        }
    }

    doc.presenter_notes = restored_notes;
}

fn attr_local<'a>(node: Node<'a, '_>, local: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == local)
        .map(|a| a.value())
}

fn write_odt_table(body: &mut String, headers: &[String], rows: &[Vec<String>]) {
    let col_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    body.push_str("      <table:table>\n");
    if col_count == 1 {
        body.push_str("        <table:table-column/>\n");
    } else {
        body.push_str(&format!(
            "        <table:table-column table:number-columns-repeated=\"{col_count}\"/>\n"
        ));
    }
    if !headers.is_empty() {
        body.push_str("        <table:table-header-rows>\n          <table:table-row>\n");
        for h in headers {
            body.push_str(&format!(
                "            <table:table-cell office:value-type=\"string\"><text:p text:style-name=\"Standard\">{}</text:p></table:table-cell>\n",
                escape_xml(h)
            ));
        }
        body.push_str("          </table:table-row>\n        </table:table-header-rows>\n");
    }
    for row in rows {
        body.push_str("        <table:table-row>\n");
        for cell in row {
            body.push_str(&format!(
                "          <table:table-cell office:value-type=\"string\"><text:p text:style-name=\"Standard\">{}</text:p></table:table-cell>\n",
                escape_xml(cell)
            ));
        }
        body.push_str("        </table:table-row>\n");
    }
    body.push_str("      </table:table>\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document_view::{PaperFormat, paginate_document};
    use crate::pdf::export_document_pdf;

    #[test]
    fn contract_import_real_test_odt_preserves_headings_and_paragraphs() {
        let odt_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/Test.odt");
        let bytes = std::fs::read(odt_path).expect("Test.odt should exist in tests/fixtures/");
        let doc = import_odt_bytes(&bytes, "fr").expect("Test.odt should parse cleanly");

        assert!(doc.title.contains("Performance énergétique"));
        let headings = doc
            .blocks
            .iter()
            .filter(|b| matches!(b, BlockNode::Heading { .. }))
            .count();
        let paragraphs = doc
            .blocks
            .iter()
            .filter(|b| matches!(b, BlockNode::Paragraph { .. }))
            .count();
        assert_eq!(headings, 6);
        assert_eq!(paragraphs, 15);

        let pages = paginate_document(&doc, PaperFormat::A4);
        assert!(
            pages.len() >= 2,
            "Test.odt should paginate into at least 2 A4 pages, got {}",
            pages.len()
        );
        let pdf = export_document_pdf(&doc, PaperFormat::A4);
        assert!(pdf.starts_with(b"%PDF-1.7"));
    }
}
