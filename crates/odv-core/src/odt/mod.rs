mod export;
mod import;

pub use export::{export_odt_bytes, export_odt_bytes_with_medias, export_odv_package_to_odt};
pub use import::{import_odt_bytes, import_odt_package};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ast::{DocumentAst, PresentationConfig, TopicStatus, Visibility};

pub const SOURCE_META_PATH: &str = "odv/source-meta.json";

pub(super) const FALLBACK_TOKENS_CSS: &str = include_str!("../../../../styles/tokens.css");
pub(super) const FALLBACK_DOCUMENT_CSS: &str = include_str!("../../../../styles/document.css");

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
pub(super) struct OdtStyleProps {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) code: bool,
    pub(super) break_before_page: bool,
}

pub(super) struct CssTheme {
    pub(super) font_sans: String,
    pub(super) font_serif: String,
    pub(super) font_mono: String,
    pub(super) ink_hex: String,
    pub(super) accent_hex: String,
    pub(super) base_pt: f32,
    pub(super) scale: f32,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BlockNode;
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
