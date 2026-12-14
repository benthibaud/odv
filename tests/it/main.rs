use std::collections::BTreeMap;
use std::io::{Cursor, Write};
use std::sync::Arc;

use craft_odf::{Limits as OdfLimits, Package as OdfPackage, mime as OdfMime};
use craft_wordmodel::props::{Align, CharProps, Highlight, Rgb, TextColor, Underline};
use craft_wordmodel::{Document as WordDocument, ListKind, Paragraph as WordParagraph, para_block};
use odv_core::ast::{
    BlockNode, BreakTarget, CURRENT_SCHEMA_VERSION, DocumentAst, InlineNode, ListReveal,
    PresentationConfig, SlideTransition, TopicStatus, Visibility,
};
use odv_core::docx::import_docx_with_report;
use odv_core::format::{FormatError, OdvPackage};
use odv_core::layout::PaperFormat;
use odv_core::layout::afm::{PdfFont, text_width_pt, wrap_text_afm_for_lang};
use odv_core::layout::hyphen::hyphenate_word;
use odv_core::media::{
    avif_entry_name, decode_avif_to_png, is_valid_avif, is_valid_png, png_fallback_entry_name,
    validate_media_id,
};
use odv_core::mindmap::{import_freemind_mm, import_vym_bytes, import_xmind_bytes};
use odv_core::odt::{
    SOURCE_META_PATH, export_odt_bytes, export_odv_package_to_odt, import_odt_bytes,
    import_odt_package,
};
use odv_core::pdf::export_odv_package_to_pdf;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn plain_inlines(nodes: &[InlineNode]) -> String {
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

fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, data) in entries {
            zip.start_file(*name, opts)
                .expect("start_file must succeed");
            zip.write_all(data).expect("write_all must succeed");
        }
        zip.finish().expect("finish must succeed");
    }
    buf.into_inner()
}

#[test]
fn contract_odt_roundtrip_preserves_ast_styles_and_capsule_and_isolates_gdpr() {
    let mut doc = DocumentAst::new("Rapport Énergétique", "fr");
    doc.author = "Alice Martin".to_string();
    doc.presentation = PresentationConfig {
        transition: SlideTransition::PushLeft,
        list_reveal: ListReveal::FadeStep,
        duration_ms: 400,
        step_delay_ms: 120,
    };

    let h1 = doc.push_heading_with_visibility(
        1,
        "Introduction",
        Some("Note carte mentale secrète".into()),
        Visibility::All,
    );
    if let Some(BlockNode::Heading { status, .. }) = doc.blocks.first_mut() {
        *status = Some(TopicStatus::Review);
    }
    doc.set_presenter_note(h1, Some("Antisèche orateur confidentielle".into()));

    let p_id = doc.alloc_id();
    doc.blocks.push(BlockNode::Paragraph {
        id: p_id,
        children: vec![
            InlineNode::Text {
                text: "Texte ".into(),
            },
            InlineNode::Strong {
                children: vec![InlineNode::Text {
                    text: "important".into(),
                }],
            },
            InlineNode::Text {
                text: " et ".into(),
            },
            InlineNode::Emphasis {
                children: vec![InlineNode::Text {
                    text: "nuancé".into(),
                }],
            },
            InlineNode::Text {
                text: " avec ".into(),
            },
            InlineNode::Code {
                text: "kWh/m2".into(),
            },
            InlineNode::Text { text: ".".into() },
        ],
        visibility: Visibility::OnlyPrint,
    });

    let q_id = doc.alloc_id();
    doc.blocks.push(BlockNode::Blockquote {
        id: q_id,
        children: vec![InlineNode::Text {
            text: "La sobriété d'abord.".into(),
        }],
        visibility: Visibility::All,
    });

    let a_id = doc.alloc_id();
    doc.blocks.push(BlockNode::Aside {
        id: a_id,
        kind: "address-dl".into(),
        title: "Destinataire".into(),
        children: vec![InlineNode::Text {
            text: "12 rue des Lilas".into(),
        }],
        visibility: Visibility::OnlyPrint,
    });

    let l_id = doc.alloc_id();
    doc.blocks.push(BlockNode::List {
        id: l_id,
        ordered: true,
        items: vec![
            vec![InlineNode::Text {
                text: "Étape 1".into(),
            }],
            vec![InlineNode::Text {
                text: "Étape 2".into(),
            }],
        ],
        visibility: Visibility::All,
    });

    let pb_id = doc.alloc_id();
    doc.blocks.push(BlockNode::PageBreak {
        id: pb_id,
        target: BreakTarget::Print,
    });

    doc.push_heading_with_visibility(
        2,
        "Branche purement carte mentale",
        Some("Ne doit pas fuiter dans content.xml".into()),
        Visibility::OnlyMindMap,
    );

    let tb_id = doc.alloc_id();
    doc.blocks.push(BlockNode::ThematicBreak { id: tb_id });

    doc.push_paragraph("Conclusion imprimable.", Visibility::All);

    let mut styles = BTreeMap::new();
    styles.insert(
        "tokens.css".to_string(),
        ":root { --font-sans: \"Inter\", sans-serif; --type-scale: 1.3; --accent: #0f766e; }"
            .to_string(),
    );

    let odt_bytes = export_odt_bytes(&doc, &styles).expect("ODT export must succeed");

    let mut pkg = OdfPackage::open(&odt_bytes, &OdfLimits::DEFAULT)
        .expect("craft-odf must open exported ODT");
    assert_eq!(pkg.mimetype().as_deref(), Some(OdfMime::TEXT));
    let manifest = pkg.manifest_strict().expect("manifest must be valid");
    assert!(manifest.entry("content.xml").is_some());
    assert!(manifest.entry("styles.xml").is_some());
    assert!(manifest.entry(SOURCE_META_PATH).is_some());

    let styles_xml = String::from_utf8(
        pkg.read("styles.xml")
            .expect("read styles.xml")
            .expect("styles.xml present"),
    )
    .expect("utf8");
    assert!(styles_xml.contains("Inter"));
    assert!(styles_xml.contains("#0f766e"));

    let content_xml = String::from_utf8(
        pkg.read("content.xml")
            .expect("read content.xml")
            .expect("content.xml present"),
    )
    .expect("utf8");
    assert!(!content_xml.contains("Note carte mentale secrète"));
    assert!(!content_xml.contains("Antisèche orateur confidentielle"));
    assert!(!content_xml.contains("Branche purement carte mentale"));
    assert!(content_xml.contains("12 rue des Lilas"));

    let imported = import_odt_package(&odt_bytes, "fr").expect("ODT reimport must succeed");
    assert!(imported.capsule_restored);
    assert_eq!(imported.document.title, "Rapport Énergétique");
    assert_eq!(imported.document.author, "Alice Martin");
    assert_eq!(imported.document.presentation, doc.presentation);
    assert_eq!(imported.styles.get("tokens.css"), styles.get("tokens.css"));

    let re_h1 = imported
        .document
        .blocks
        .iter()
        .find(|b| matches!(b, BlockNode::Heading { level: 1, .. }))
        .expect("H1 restored");
    assert_eq!(re_h1.note(), Some("Note carte mentale secrète"));
    assert_eq!(
        imported.document.presenter_note(re_h1.id()),
        Some("Antisèche orateur confidentielle")
    );
    assert!(matches!(
        re_h1,
        BlockNode::Heading {
            status: Some(TopicStatus::Review),
            ..
        }
    ));

    let re_aside = imported
        .document
        .blocks
        .iter()
        .find(|b| matches!(b, BlockNode::Aside { .. }))
        .expect("Aside restored");
    assert_eq!(re_aside.visibility(), Visibility::OnlyPrint);
    assert!(matches!(
        re_aside,
        BlockNode::Aside { kind, title, .. } if kind == "address-dl" && title == "Destinataire"
    ));

    let re_list = imported
        .document
        .blocks
        .iter()
        .find(|b| matches!(b, BlockNode::List { .. }))
        .expect("List restored");
    assert!(matches!(
        re_list,
        BlockNode::List {
            ordered: true,
            items,
            ..
        } if items.len() == 2
    ));
}

#[test]
fn contract_odt_import_cleans_noisy_third_party_styles_and_reads_fixture() {
    let content_xml = r##"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0">
  <office:automatic-styles>
    <style:style style:name="P1" style:family="paragraph">
      <style:paragraph-properties fo:text-align="right" fo:background-color="#ff00ff"/>
    </style:style>
    <style:style style:name="T1" style:family="text">
      <style:text-properties fo:color="#ff0000" fo:font-size="42pt" fo:font-weight="bold"/>
    </style:style>
  </office:automatic-styles>
  <office:body>
    <office:text>
      <text:h text:outline-level="1">Titre Externe</text:h>
      <text:p text:style-name="P1">Texte <text:span text:style-name="T1">accentué</text:span> propre.</text:p>
    </office:text>
  </office:body>
</office:document-content>"##;
    let noisy_odt = make_zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", content_xml.as_bytes()),
    ]);
    let imported = import_odt_package(&noisy_odt, "fr").expect("noisy ODT must parse");
    assert!(!imported.capsule_restored);
    assert_eq!(imported.document.title, "Titre Externe");
    assert_eq!(imported.document.blocks.len(), 2);

    let fixture_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/Test.odt");
    let fixture_bytes = std::fs::read(fixture_path).expect("Test.odt fixture must exist");
    let fixture_doc = import_odt_bytes(&fixture_bytes, "fr").expect("Test.odt must parse");
    assert!(fixture_doc.title.contains("Performance énergétique"));
}

#[test]
fn contract_docx_airlock_strips_local_styles_and_extracts_semantic_ast() {
    let mut wdoc = WordDocument::new();
    wdoc.core.title = "Note de cadrage DOCX".to_string();
    wdoc.core.creator = "Bob Dupont".to_string();

    let bullet_num = Arc::make_mut(&mut wdoc.numbering).add_list(ListKind::Bullet);
    let ordered_num = Arc::make_mut(&mut wdoc.numbering).add_list(ListKind::Numbered);

    let mut h1 = WordParagraph::with_text(
        "Objectifs",
        CharProps {
            color: Some(TextColor::Rgb(Rgb(220, 20, 60))),
            font: Some("Comic Sans MS".into()),
            size: Some(28.0),
            ..Default::default()
        },
    );
    h1.props.style = Some("Heading 1".into());
    h1.props.outline_level = Some(0);
    h1.props.align = Some(Align::Center);

    let mut p1 = WordParagraph::new();
    p1.props.align = Some(Align::Right);
    p1.props.space_before = Some(24.0);
    p1.push_text(
        "Normal ",
        &CharProps {
            font: Some("Times New Roman".into()),
            size: Some(14.0),
            color: Some(TextColor::Rgb(Rgb(10, 20, 30))),
            ..Default::default()
        },
    );
    p1.push_text(
        "gras ",
        &CharProps {
            bold: Some(true),
            highlight: Some(Highlight::Yellow),
            underline: Some(Underline::Single),
            ..Default::default()
        },
    );
    p1.push_text(
        "italique ",
        &CharProps {
            italic: Some(true),
            ..Default::default()
        },
    );
    p1.push_text(
        "let x = 1;",
        &CharProps {
            font: Some("JetBrains Mono".into()),
            ..Default::default()
        },
    );
    p1.push_text(
        "texte supprimé",
        &CharProps {
            del: Some(1),
            ..Default::default()
        },
    );

    let mut quote = WordParagraph::with_text("Citation sobre", CharProps::default());
    quote.props.style = Some("Quote".into());

    let mut b1 = WordParagraph::with_text("Point A", CharProps::default());
    b1.props.numbering = Some(craft_wordmodel::props::NumRef {
        num: bullet_num,
        level: 0,
    });
    let mut b2 = WordParagraph::with_text("Point B", CharProps::default());
    b2.props.numbering = Some(craft_wordmodel::props::NumRef {
        num: bullet_num,
        level: 0,
    });

    let mut o1 = WordParagraph::with_text("Phase 1", CharProps::default());
    o1.props.numbering = Some(craft_wordmodel::props::NumRef {
        num: ordered_num,
        level: 0,
    });

    let mut p_after_break = WordParagraph::with_text("Après saut", CharProps::default());
    p_after_break.props.page_break_before = Some(true);

    wdoc.body = vec![
        para_block(h1),
        para_block(p1),
        para_block(quote),
        para_block(b1),
        para_block(b2),
        para_block(o1),
        para_block(p_after_break),
    ];

    let docx_bytes = craft_docx::write(&wdoc).expect("craft_docx::write must succeed");
    let report = import_docx_with_report(&docx_bytes, "fr").expect("docx airlock must succeed");

    assert!(
        report.stripped_local_styles >= 8,
        "expected local styles to be stripped, got {}",
        report.stripped_local_styles
    );
    assert_eq!(report.document.title, "Note de cadrage DOCX");
    assert_eq!(report.document.author, "Bob Dupont");

    assert!(matches!(
        &report.document.blocks[0],
        BlockNode::Heading { level: 1, .. }
    ));

    let p_block = &report.document.blocks[1];
    let BlockNode::Paragraph { children, .. } = p_block else {
        panic!("expected paragraph at index 1, got {p_block:?}");
    };
    let plain = plain_inlines(children);
    assert!(plain.contains("Normal gras italique let x = 1;"));
    assert!(!plain.contains("texte supprimé"));
    assert!(
        children
            .iter()
            .any(|n| matches!(n, InlineNode::Strong { .. }))
    );
    assert!(
        children
            .iter()
            .any(|n| matches!(n, InlineNode::Emphasis { .. }))
    );
    assert!(
        children
            .iter()
            .any(|n| matches!(n, InlineNode::Code { text } if text == "let x = 1;"))
    );

    assert!(matches!(
        &report.document.blocks[2],
        BlockNode::Blockquote { .. }
    ));
    assert!(matches!(
        &report.document.blocks[3],
        BlockNode::List {
            ordered: false,
            items,
            ..
        } if items.len() == 2
    ));
    assert!(matches!(
        &report.document.blocks[4],
        BlockNode::List {
            ordered: true,
            items,
            ..
        } if items.len() == 1
    ));
    assert!(matches!(
        &report.document.blocks[5],
        BlockNode::PageBreak {
            target: BreakTarget::Print,
            ..
        }
    ));
}

#[test]
fn hostile_input_sweep_all_parsers_never_panic() {
    let deep_xml = format!("{}<a>{}</a>", "<root>".repeat(200), "</root>".repeat(200));
    let empty_zip = make_zip(&[]);
    let bad_entry_zip = make_zip(&[("wrong.txt", b"hello")]);
    let malformed_xml_zip = make_zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", b"<office:document-content><unclosed"),
        ("meta.xml", b"\xff\xfe\xfd"),
        (SOURCE_META_PATH, b"{not-valid-json"),
        ("map.xml", b"<vymmap><broken"),
        ("document.json", b"{corrupted"),
        ("meta.json", b"{corrupted"),
        ("word/document.xml", b"<w:document><unclosed"),
    ]);
    let future_odv = make_zip(&[
        (
            "meta.json",
            format!(
                r#"{{"schema_version":{},"title":"Future","author":"","language":"fr","created_with":"test"}}"#,
                CURRENT_SCHEMA_VERSION + 50
            )
            .as_bytes(),
        ),
        ("document.json", b"{}"),
    ]);
    let dtd_xml = r#"<?xml version="1.0"?><!DOCTYPE foo [<!ENTITY xxe "boom">]><map><node TEXT="&xxe;"/></map>"#;

    let binary_corpus: Vec<&[u8]> = vec![
        b"",
        b"\x00",
        b"PK",
        b"PK\x03\x04\x14\x00\x00\x00",
        b"not a zip archive at all",
        b"\xff\xfe\xfd\x00\x01\x02\x03",
        &empty_zip,
        &bad_entry_zip,
        &malformed_xml_zip,
        &future_odv,
        deep_xml.as_bytes(),
        dtd_xml.as_bytes(),
    ];

    for payload in &binary_corpus {
        let _ = OdvPackage::read_from_bytes(payload);
        let _ = import_odt_package(payload, "fr");
        let _ = import_odt_bytes(payload, "fr");
        let _ = import_docx_with_report(payload, "fr");
        let _ = import_xmind_bytes(payload, "fr");
        let _ = import_vym_bytes(payload, "fr");
        let _ = odv_core::spreadsheet_import::inspect_spreadsheet_bytes(payload);
        let _ = odv_core::spreadsheet_import::inspect_xlsx_bytes(payload);
        let _ = odv_core::spreadsheet_import::inspect_ods_bytes(payload);
    }

    // Hostile ODS repeat-bomb (`number-rows-repeated="10000000"`) and empty spreadsheet
    let ods_repeat_bomb = make_zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"),
        (
            "content.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Bomb">
      <table:table-row table:number-rows-repeated="10000000">
        <table:table-cell office:value-type="string"><text:p>X</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#,
        ),
    ]);
    assert!(odv_core::spreadsheet_import::inspect_ods_bytes(&ods_repeat_bomb).is_err());

    let ods_empty = make_zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"),
        (
            "content.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0">
  <office:body><office:spreadsheet><table:table table:name="Empty"/></office:spreadsheet></office:body>
</office:document-content>"#,
        ),
    ]);
    assert!(matches!(
        odv_core::spreadsheet_import::inspect_ods_bytes(&ods_empty),
        Err(odv_core::spreadsheet_import::SpreadsheetImportError::NoTablesDetected)
    ));

    let xml_corpus = [
        "",
        "   ",
        "<not-closed",
        "<other-root/>",
        "<map></map>",
        "<vymmap></vymmap>",
        deep_xml.as_str(),
        dtd_xml,
    ];
    for xml in xml_corpus {
        let _ = import_freemind_mm(xml, "fr");
    }

    assert!(matches!(
        OdvPackage::read_from_bytes(&future_odv),
        Err(FormatError::UnsupportedSchemaVersion { .. })
    ));
    assert!(OdvPackage::read_from_bytes(b"").is_err());
    assert!(import_odt_package(b"", "fr").is_err());
    assert!(import_docx_with_report(b"", "fr").is_err());
    assert!(import_xmind_bytes(b"", "fr").is_err());
    assert!(import_vym_bytes(b"", "fr").is_err());
    assert!(import_freemind_mm("", "fr").is_err());

    // Hostile media IDs and corrupted AVIF/PNG payloads must return errors cleanly without panicking.
    for bad_id in ["", ".", "..", "../evil", "dir/file", "a\\b", "bad.ext"] {
        assert!(validate_media_id(bad_id).is_err());
    }
    for payload in &binary_corpus {
        let _ = decode_avif_to_png(payload);
    }
}

#[test]
fn contract_odv_avif_media_with_png_fallback_and_paper_qr_in_pdf_and_odt() {
    let mut doc = DocumentAst::new("Médias AVIF & Papier", "fr");
    doc.push_heading(1, "Illustration", None);
    doc.push_media(
        "schema_01",
        "Schéma d'architecture",
        Some("https://odv.example.org/schema".to_string()),
        Visibility::All,
    );

    let mut pkg = OdvPackage::new(doc);
    let mut rgba = Vec::with_capacity(8 * 8 * 4);
    for y in 0..8u8 {
        for x in 0..8u8 {
            rgba.extend_from_slice(&[x * 30, y * 30, 200, 255]);
        }
    }
    let (avif_name, png_name) = pkg
        .attach_media_rgba8("schema_01", 8, 8, &rgba)
        .expect("AVIF + PNG attachment must succeed");
    assert_eq!(avif_name, avif_entry_name("schema_01"));
    assert_eq!(png_name, png_fallback_entry_name("schema_01"));
    assert!(is_valid_avif(&pkg.medias[&avif_name]));
    assert!(is_valid_png(&pkg.medias[&png_name]));

    let zip_bytes = pkg
        .write_to_bytes()
        .expect(".odv serialization must succeed");
    let restored = OdvPackage::read_from_bytes(&zip_bytes).expect(".odv read must succeed");
    assert!(is_valid_avif(&restored.medias["schema_01.avif"]));
    assert!(is_valid_png(&restored.medias["schema_01.png"]));

    // Even if the static PNG is removed from the archive, resolve_png_fallback decodes the AVIF.
    let mut avif_only = restored.clone();
    avif_only.medias.remove("schema_01.png");
    let regenerated_png = avif_only
        .resolve_png_fallback("schema_01")
        .expect("AVIF -> PNG fallback decoding must succeed");
    assert!(is_valid_png(&regenerated_png));

    // Printable PDF must embed an ImageXObject and render the paper URL + QR code.
    let pdf_bytes = export_odv_package_to_pdf(&restored, PaperFormat::A4);
    let raw_pdf = String::from_utf8_lossy(&pdf_bytes);
    assert!(raw_pdf.starts_with("%PDF-"));
    assert!(raw_pdf.contains("/Subtype /Image"));
    assert!(raw_pdf.contains("https://odv.example.org/schema"));

    // ODT export must embed Pictures/schema_01.png in the ODF package and reference it in content.xml.
    let odt_bytes =
        export_odv_package_to_odt(&restored).expect("ODT export with media must succeed");
    let mut odf = OdfPackage::open(&odt_bytes, &OdfLimits::DEFAULT)
        .expect("craft-odf must open exported ODT");
    let png_in_odt = odf
        .read("Pictures/schema_01.png")
        .expect("read Pictures/schema_01.png")
        .expect("Pictures/schema_01.png must exist in ODT");
    assert!(is_valid_png(&png_in_odt));
    let content_xml = String::from_utf8(
        odf.read("content.xml")
            .expect("read content.xml")
            .expect("content.xml present"),
    )
    .expect("utf8");
    assert!(content_xml.contains("Pictures/schema_01.png"));
    assert!(content_xml.contains("https://odv.example.org/schema"));
}

#[test]
fn contract_multilingual_hyphenation_fr_en_in_layout() {
    let fr_syllables = hyphenate_word("programmation", "fr");
    assert!(
        fr_syllables.len() >= 3,
        "French hyphenation should split 'programmation': {fr_syllables:?}"
    );
    assert_eq!(fr_syllables.concat(), "programmation");

    let en_syllables = hyphenate_word("typography", "en");
    assert!(
        en_syllables.len() >= 2,
        "English hyphenation should split 'typography': {en_syllables:?}"
    );
    assert_eq!(en_syllables.concat(), "typography");

    let max_w = 82.0;
    let fr_wrapped = wrap_text_afm_for_lang(
        "Une programmation anticonstitutionnellement rigoureuse.",
        max_w,
        PdfFont::Helvetica,
        11.0,
        Some("fr"),
    );
    assert!(
        fr_wrapped.iter().any(|line| line.ends_with('-')),
        "expected French hyphenated line break in {fr_wrapped:?}"
    );
    for line in &fr_wrapped {
        assert!(
            text_width_pt(PdfFont::Helvetica, line, 11.0) <= max_w,
            "French wrapped line `{line}` exceeds {max_w}pt"
        );
    }

    let en_wrapped = wrap_text_afm_for_lang(
        "Careful internationalization improves readability.",
        max_w,
        PdfFont::Helvetica,
        11.0,
        Some("en"),
    );
    assert!(
        en_wrapped.iter().any(|line| line.ends_with('-')),
        "expected English hyphenated line break in {en_wrapped:?}"
    );
    for line in &en_wrapped {
        assert!(
            text_width_pt(PdfFont::Helvetica, line, 11.0) <= max_w,
            "English wrapped line `{line}` exceeds {max_w}pt"
        );
    }
}

#[test]
fn contract_calc_incremental_dag_and_cycle_detection() {
    use odv_core::model::calc::{CalcEngine, CalcError, CalcModel, CalcScalar, CellKey, Coord};

    let mut model = CalcModel::new("budget", "Budget Trimestriel");
    model.add_dimension("Quarter", ["Q1", "Q2", "Q3", "Q4"]);
    model.add_input_metric("Revenus", ["Quarter"], Some("#,##0"), Some("EUR"));
    model.add_input_metric("Charges", ["Quarter"], Some("#,##0"), Some("EUR"));
    model.add_formula_metric(
        "Marge",
        ["Quarter"],
        "Revenus - Charges",
        Some("#,##0"),
        Some("EUR"),
    );
    model.add_formula_metric(
        "TotalMarge",
        Vec::<&str>::new(),
        "SUM(Marge)",
        Some("#,##0"),
        Some("EUR"),
    );

    for (q, rev, chg) in [
        ("Q1", 100.0, 40.0),
        ("Q2", 120.0, 50.0),
        ("Q3", 150.0, 60.0),
        ("Q4", 200.0, 80.0),
    ] {
        model.set_input_value(
            "Revenus",
            Coord::from_pairs(&[("Quarter", q)]),
            CalcScalar::number(rev),
        );
        model.set_input_value(
            "Charges",
            Coord::from_pairs(&[("Quarter", q)]),
            CalcScalar::number(chg),
        );
    }

    let mut engine = CalcEngine::from_model(&model);
    assert_eq!(
        engine.value("Marge", &Coord::from_pairs(&[("Quarter", "Q1")])),
        CalcScalar::number(60.0)
    );
    assert_eq!(
        engine.value("Marge", &Coord::from_pairs(&[("Quarter", "Q2")])),
        CalcScalar::number(70.0)
    );
    assert_eq!(
        engine.value("TotalMarge", &Coord::scalar()),
        CalcScalar::number(60.0 + 70.0 + 90.0 + 120.0)
    );

    // Mutate only Q1 and verify only dependent nodes are recalculated.
    engine.set_input(
        "Revenus",
        Coord::from_pairs(&[("Quarter", "Q1")]),
        CalcScalar::number(110.0),
    );
    engine.recalculate();

    let recalc = engine.last_recalculated();
    assert!(recalc.contains(&CellKey {
        metric: "Marge".to_string(),
        coord: Coord::from_pairs(&[("Quarter", "Q1")]),
    }));
    assert!(recalc.contains(&CellKey {
        metric: "TotalMarge".to_string(),
        coord: Coord::scalar(),
    }));
    for untouched in ["Q2", "Q3", "Q4"] {
        assert!(!recalc.contains(&CellKey {
            metric: "Marge".to_string(),
            coord: Coord::from_pairs(&[("Quarter", untouched)]),
        }));
    }
    assert_eq!(
        engine.value("TotalMarge", &Coord::scalar()),
        CalcScalar::number(70.0 + 70.0 + 90.0 + 120.0)
    );

    // Cycle detection without panic
    let mut cyclic = CalcModel::new("cycle", "Cycle");
    cyclic.add_formula_metric("A", Vec::<&str>::new(), "B + 1", None, None);
    cyclic.add_formula_metric("B", Vec::<&str>::new(), "A + 1", None, None);
    let cyc_engine = CalcEngine::from_model(&cyclic);
    assert!(matches!(
        cyc_engine.value("A", &Coord::scalar()),
        CalcScalar::Error(CalcError::Cycle(_))
    ));
}

#[test]
fn contract_calc_broadcasting_functions_numfmt_and_math() {
    use odv_core::model::calc::{
        CalcEngine, CalcError, CalcModel, CalcScalar, Coord, validate_equation_latex,
    };

    let mut model = CalcModel::new("sales", "Sales Broadcasting");
    model.add_dimension("Region", ["Nord", "Sud"]);
    model.add_dimension("Quarter", ["Q1", "Q2"]);

    model.add_input_metric("Revenus", ["Region", "Quarter"], Some("#,##0.00"), None);
    model.add_input_metric("Charges", ["Quarter"], Some("#,##0.00"), None);
    model.add_input_metric("TauxTaxe", Vec::<&str>::new(), Some("0.0%"), None);
    // Dimensions intentionally empty -> inferred union [Region, Quarter] via broadcasting!
    model.add_formula_metric(
        "Marge",
        Vec::<&str>::new(),
        "ROUND((Revenus - Charges) * (1 - TauxTaxe), 2)",
        Some("#,##0.00"),
        Some("EUR"),
    );
    model.add_formula_metric(
        "MargeParRegion",
        ["Region"],
        "SUM(Marge)",
        Some("#,##0.00"),
        Some("EUR"),
    );
    model.add_formula_metric(
        "MoyenneMarge",
        Vec::<&str>::new(),
        "AVERAGE(Marge)",
        Some("#,##0.00"),
        Some("EUR"),
    );

    model.set_input_value("TauxTaxe", Coord::scalar(), CalcScalar::number(0.20));
    model.set_input_value(
        "Charges",
        Coord::from_pairs(&[("Quarter", "Q1")]),
        CalcScalar::number(30.0),
    );
    model.set_input_value(
        "Charges",
        Coord::from_pairs(&[("Quarter", "Q2")]),
        CalcScalar::number(40.0),
    );
    model.set_input_value(
        "Revenus",
        Coord::from_pairs(&[("Region", "Nord"), ("Quarter", "Q1")]),
        CalcScalar::number(100.0),
    );
    model.set_input_value(
        "Revenus",
        Coord::from_pairs(&[("Region", "Nord"), ("Quarter", "Q2")]),
        CalcScalar::number(140.0),
    );
    model.set_input_value(
        "Revenus",
        Coord::from_pairs(&[("Region", "Sud"), ("Quarter", "Q1")]),
        CalcScalar::number(80.0),
    );
    model.set_input_value(
        "Revenus",
        Coord::from_pairs(&[("Region", "Sud"), ("Quarter", "Q2")]),
        CalcScalar::number(110.0),
    );

    let engine = CalcEngine::from_model(&model);
    let nord_q1 = engine.value(
        "Marge",
        &Coord::from_pairs(&[("Region", "Nord"), ("Quarter", "Q1")]),
    );
    assert_eq!(nord_q1, CalcScalar::number(56.0));
    assert_eq!(
        nord_q1.format_display(Some("#,##0.00"), Some("EUR")),
        "56.00 EUR"
    );

    let nord_total = engine.value("MargeParRegion", &Coord::from_pairs(&[("Region", "Nord")]));
    // Nord Q1 = (100-30)*0.8 = 56.0, Nord Q2 = (140-40)*0.8 = 80.0 => 136.0
    assert_eq!(nord_total, CalcScalar::number(136.0));

    let avg = engine.value("MoyenneMarge", &Coord::scalar());
    // (56 + 80 + 40 + 56) / 4 = 58.0
    assert_eq!(avg, CalcScalar::number(58.0));

    // gridcraft-math validation
    assert!(validate_equation_latex(r"M = (R - C) \times (1 - \tau)").is_ok());
    assert!(matches!(
        validate_equation_latex(r"\frac{1}{"),
        Err(CalcError::InvalidEquation(_))
    ));
}

#[test]
fn contract_calc_inline_references_and_error_honesty() {
    use odv_core::ast::ViewMode;
    use odv_core::model::calc::{CalcModel, CalcScalar, Coord};
    use odv_core::projection::document::render_paginated_document_html;
    use odv_core::projection::epub::build_epub_chapters;
    use odv_core::projection::presentation::build_slides;

    let mut model = CalcModel::new("pnl", "P&L");
    model.add_dimension("Quarter", ["Q1", "Q2"]);
    model.add_input_metric("Revenus", ["Quarter"], Some("#,##0"), Some("EUR"));
    model.add_input_metric("Charges", ["Quarter"], Some("#,##0"), Some("EUR"));
    model.add_formula_metric(
        "Marge",
        ["Quarter"],
        "Revenus - Charges",
        Some("#,##0"),
        Some("EUR"),
    );
    model.set_input_value(
        "Revenus",
        Coord::from_pairs(&[("Quarter", "Q1")]),
        CalcScalar::number(1000.0),
    );
    model.set_input_value(
        "Charges",
        Coord::from_pairs(&[("Quarter", "Q1")]),
        CalcScalar::number(400.0),
    );
    model.set_input_value(
        "Revenus",
        Coord::from_pairs(&[("Quarter", "Q2")]),
        CalcScalar::number(1500.0),
    );
    model.set_input_value(
        "Charges",
        Coord::from_pairs(&[("Quarter", "Q2")]),
        CalcScalar::number(600.0),
    );

    let mut doc = DocumentAst::new("Finance Report", "fr");
    doc.push_heading(1, "Synthèse {Marge.Total}", Some("T1: {Marge.Q1}".into()));
    doc.push_calc(model, Visibility::All);
    doc.push_paragraph(
        "La marge totale atteint {Marge.Total} (dont {Marge.Q1} au T1, err {Marge.Q99}).",
        Visibility::All,
    );

    let doc_html = render_paginated_document_html(&doc, PaperFormat::A4);
    assert!(doc_html.contains("1,500 EUR"));
    assert!(doc_html.contains("600 EUR"));
    assert!(doc_html.contains("#REF!"));

    let epub_chapters = build_epub_chapters(&doc);
    assert!(epub_chapters[0].body_xhtml.contains("1,500 EUR"));
    assert!(epub_chapters[0].body_xhtml.contains("#REF!"));

    let slides = build_slides(&doc);
    assert!(slides[0].title.contains("1,500 EUR"));
    assert!(slides[0].keypoints[0].contains("600 EUR"));
    assert!(
        slides[0]
            .script_notes
            .iter()
            .any(|n| n.contains("1,500 EUR") && n.contains("#REF!"))
    );

    let semantic = doc.to_semantic_html(ViewMode::Web, "ODV", "Preview");
    assert!(semantic.contains("1,500 EUR"));
    assert!(semantic.contains("#REF!"));
}

#[test]
fn contract_calc_pivot_readonly_invariance_across_all_views_and_odv_roundtrip() {
    use odv_core::ast::ViewMode;
    use odv_core::model::calc::{
        CalcModel, CalcScalar, Coord, MetricAxis, PivotSpec, project_table,
    };
    use odv_core::projection::document::render_paginated_document_html;
    use odv_core::projection::epub::export_epub_bytes;
    use odv_core::projection::mindmap::{MindMapStructure, project_mindmap_html};
    use odv_core::projection::presentation::{ScreenRatio, export_standalone_html};
    use odv_core::projection::presenter_notes::render_presenter_notes_view_html;
    use odv_core::projection::project_calc_with_pivot;

    let mut public_model = CalcModel::new("budget", "Budget Public");
    public_model.add_dimension("Region", ["Nord", "Sud"]);
    public_model.add_dimension("Quarter", ["Q1", "Q2"]);
    public_model.add_input_metric("Revenus", ["Region", "Quarter"], Some("#,##0"), Some("EUR"));
    public_model.add_input_metric("Charges", ["Region", "Quarter"], Some("#,##0"), Some("EUR"));
    public_model.add_formula_metric(
        "Marge",
        ["Region", "Quarter"],
        "Revenus - Charges",
        Some("#,##0"),
        Some("EUR"),
    );
    public_model.default_view = PivotSpec {
        rows: vec!["Region".into()],
        columns: vec!["Quarter".into()],
        filters: BTreeMap::new(),
        metric_axis: MetricAxis::Rows,
        show_totals: true,
    };

    for (r, q, rev, chg) in [
        ("Nord", "Q1", 100.0, 40.0),
        ("Nord", "Q2", 120.0, 50.0),
        ("Sud", "Q1", 80.0, 30.0),
        ("Sud", "Q2", 90.0, 35.0),
    ] {
        public_model.set_input_value(
            "Revenus",
            Coord::from_pairs(&[("Region", r), ("Quarter", q)]),
            CalcScalar::number(rev),
        );
        public_model.set_input_value(
            "Charges",
            Coord::from_pairs(&[("Region", r), ("Quarter", q)]),
            CalcScalar::number(chg),
        );
    }

    let mut secret_model = CalcModel::new("payroll", "SECRET_RGPD_PAYROLL");
    secret_model.add_input_metric("SalaireNet", Vec::<&str>::new(), Some("#,##0"), Some("EUR"));
    secret_model.set_input_value("SalaireNet", Coord::scalar(), CalcScalar::number(4200.0));

    let mut doc = DocumentAst::new("Multi-View Calc", "fr");
    doc.push_heading(1, "Résultats", None);
    let calc_id = doc.push_calc(public_model.clone(), Visibility::All);
    doc.push_calc(secret_model, Visibility::OnlyPrint);
    doc.push_paragraph("Marge globale : {budget.Marge.Total}.", Visibility::All);

    let snapshot = doc.clone();

    // 1. MindMap: badge only, no table
    let mm_html = project_mindmap_html(&doc, None, None, MindMapStructure::Balanced);
    assert!(mm_html.contains("mm-calc"));
    assert!(!mm_html.contains("<table>"));
    assert!(!mm_html.contains("SECRET_RGPD_PAYROLL"));

    // 2. Document: full table + OnlyPrint included
    let doc_html = render_paginated_document_html(&doc, PaperFormat::A4);
    assert!(doc_html.contains("Budget Public"));
    assert!(doc_html.contains("SECRET_RGPD_PAYROLL"));
    assert!(doc_html.contains("235 EUR"));

    // 3. ePub 3: valid ePub, OnlyPrint purged
    let epub_bytes = export_epub_bytes(&doc).expect("ePub export must succeed");
    assert!(craft_epub::is_epub(&epub_bytes));
    let mut epub = craft_epub::Epub::open(&epub_bytes).expect("ePub must open");
    let ch1 = String::from_utf8(epub.read("OEBPS/chapter-1.xhtml").unwrap().unwrap()).unwrap();
    assert!(ch1.contains("Budget Public"));
    assert!(!ch1.contains("SECRET_RGPD_PAYROLL"));

    // 4. Presentation & PresenterNotes: compact table on slide, detail in notes, OnlyPrint purged
    let slide_html = export_standalone_html(&doc, ScreenRatio::Desktop16x9);
    assert!(slide_html.contains("Budget Public"));
    assert!(!slide_html.contains("SECRET_RGPD_PAYROLL"));
    let notes_html = render_presenter_notes_view_html(&doc);
    assert!(notes_html.contains("235 EUR"));
    assert!(!notes_html.contains("SECRET_RGPD_PAYROLL"));

    // Read-only pivoting with different PivotSpecs
    let pivoted_cols = PivotSpec {
        rows: vec!["Quarter".into()],
        columns: vec!["Region".into()],
        filters: BTreeMap::new(),
        metric_axis: MetricAxis::Columns,
        show_totals: true,
    };
    let table_pivoted = project_table(&public_model, &pivoted_cols);
    assert!(
        table_pivoted
            .col_headers
            .iter()
            .any(|h| h == "Marge (Nord)")
    );
    assert!(table_pivoted.col_headers.iter().any(|h| h == "Marge (Sud)"));

    let mut filtered = PivotSpec {
        rows: vec!["Quarter".into()],
        columns: Vec::new(),
        filters: BTreeMap::new(),
        metric_axis: MetricAxis::Columns,
        show_totals: true,
    };
    filtered.filters.insert("Region".into(), "Nord".into());
    let pivoted_html = project_calc_with_pivot(&doc, calc_id, &filtered, ViewMode::Document)
        .expect("pivoted HTML must succeed");
    assert!(pivoted_html.contains("Region=Nord"));
    assert!(pivoted_html.contains("130 EUR"));

    // Strict AST invariance after all projections and pivots
    assert_eq!(doc, snapshot);

    // Full .odv ZIP round-trip preserves CalcModel
    let pkg = OdvPackage::new(doc.clone());
    let zip_bytes = pkg.write_to_bytes().expect("write_to_bytes must succeed");
    let restored = OdvPackage::read_from_bytes(&zip_bytes).expect("read_from_bytes must succeed");
    assert_eq!(restored.document, doc);
}

#[test]
fn contract_structured_list_projection_cards_and_calc_aggregates() {
    use odv_core::model::calc::{CalcEngine, CalcModel, Coord};
    use odv_core::model::lists::{
        ColumnType, FilterOp, ListFilter, ListSort, ListViewSpec, SortDirection, StructuredList,
        TypedColumn, TypedRecord, TypedValue, project_list, render_list_cards_html,
        render_list_table_html,
    };
    use odv_core::projection::document::render_paginated_document_html;
    use odv_core::projection::epub::export_epub_bytes;
    use odv_core::projection::mindmap::{MindMapStructure, project_mindmap_html};
    use odv_core::projection::presentation::{
        ScreenRatio, build_slides, export_standalone_html, render_slide_stage_html,
    };

    let mut r1 = BTreeMap::new();
    r1.insert("item".into(), TypedValue::Text("Laptop".into()));
    r1.insert("cat".into(), TypedValue::Choice("Hardware".into()));
    r1.insert("amount".into(), TypedValue::number(1200.0));

    let mut r2 = BTreeMap::new();
    r2.insert("item".into(), TypedValue::Text("IDE".into()));
    r2.insert("cat".into(), TypedValue::Choice("Software".into()));
    r2.insert("amount".into(), TypedValue::number(300.0));

    let mut r3 = BTreeMap::new();
    r3.insert("item".into(), TypedValue::Text("Screen".into()));
    r3.insert("cat".into(), TypedValue::Choice("Hardware".into()));
    r3.insert("amount".into(), TypedValue::number(450.0));

    let list = StructuredList {
        id: "expenses".into(),
        title: "Expenses".into(),
        columns: vec![
            TypedColumn::new("item", "Item", ColumnType::Text),
            TypedColumn::new(
                "cat",
                "Category",
                ColumnType::Choice {
                    options: vec!["Hardware".into(), "Software".into()],
                },
            ),
            TypedColumn {
                id: "amount".into(),
                label: "Amount".into(),
                col_type: ColumnType::Currency,
                number_format: Some("#,##0".into()),
                unit: Some("EUR".into()),
            },
        ],
        records: vec![
            TypedRecord::new("r1", r1),
            TypedRecord::new("r2", r2),
            TypedRecord::new("r3", r3),
        ],
        default_view: ListViewSpec::default(),
    };

    // Read-only projection with filter + sort + group_by
    let custom_view = ListViewSpec {
        filters: vec![ListFilter {
            column: "amount".into(),
            op: FilterOp::Gte,
            value: TypedValue::number(400.0),
        }],
        sorts: vec![ListSort {
            column: "amount".into(),
            direction: SortDirection::Asc,
        }],
        group_by: Some("cat".into()),
        visible_columns: vec!["item".into(), "amount".into()],
    };
    let proj = project_list(&list, Some(&custom_view));
    assert_eq!(proj.matched_records, 2);
    assert_eq!(proj.groups[0].group_label.as_deref(), Some("Hardware"));
    assert_eq!(proj.groups[0].rows[0].cells[0], "Screen");
    assert_eq!(proj.groups[0].rows[1].cells[0], "Laptop");
    assert!(render_list_table_html(&proj, false).contains("odv-list-group-row"));
    assert!(render_list_cards_html(&proj).contains("odv-list-card"));

    // CalcModel consuming StructuredList aggregates (including dimensional filtering)
    let mut calc_model = CalcModel::new("summary", "Budget Summary");
    calc_model.add_dimension("cat", ["Hardware", "Software"]);
    calc_model.add_formula_metric(
        "Total",
        ["cat"],
        "LIST_SUM(\"expenses\", \"amount\", \"cat\")",
        Some("#,##0"),
        Some("EUR"),
    );
    calc_model.add_formula_metric(
        "Items",
        Vec::<&str>::new(),
        "LIST_COUNT(\"expenses\")",
        None,
        None,
    );

    let engine = CalcEngine::from_model_with_lists(&calc_model, &[&list]);
    assert_eq!(
        engine
            .value("Total", &Coord::from_pairs(&[("cat", "Hardware")]))
            .as_f64(),
        Some(1650.0)
    );
    assert_eq!(
        engine
            .value("Total", &Coord::from_pairs(&[("cat", "Software")]))
            .as_f64(),
        Some(300.0)
    );
    assert_eq!(engine.value("Items", &Coord::scalar()).as_f64(), Some(3.0));

    let mut doc = DocumentAst::new("Grist List Demo", "fr");
    doc.push_heading(1, "Inventaire", None);
    doc.push_structured_list(list.clone(), Visibility::All);
    doc.push_calc(calc_model, Visibility::All);
    doc.push_paragraph(
        "Total ({expenses.Count} fiches) : {expenses.amount.Sum}.",
        Visibility::All,
    );

    let snapshot = doc.clone();

    // 1. MindMap: badge only
    let mm = project_mindmap_html(&doc, None, None, MindMapStructure::Balanced);
    assert!(mm.contains("mm-calc"));
    assert!(!mm.contains("<table"));

    // 2. Document A4: table view + inline aggregates
    let doc_html = render_paginated_document_html(&doc, PaperFormat::A4);
    assert!(doc_html.contains("odv-list-table"));
    assert!(doc_html.contains("1,200 EUR"));
    assert!(doc_html.contains("3 fiches"));
    assert!(doc_html.contains("1,950 EUR"));

    // 3. ePub 3: stacked readable cards
    let epub_bytes = export_epub_bytes(&doc).expect("epub export");
    let mut epub = craft_epub::Epub::open(&epub_bytes).expect("epub open");
    let ch1 = String::from_utf8(epub.read("OEBPS/chapter-1.xhtml").unwrap().unwrap()).unwrap();
    assert!(ch1.contains("odv-list-cards"));
    assert!(ch1.contains("odv-list-card"));

    // 4. Presentation: table in 16:9, cards in Portrait (9:16)
    let slides = build_slides(&doc);
    let stage_16_9 = render_slide_stage_html(
        &slides,
        0,
        ScreenRatio::Desktop16x9,
        PresentationConfig::default(),
        false,
    );
    assert!(stage_16_9.contains("odv-list-table"));
    let stage_portrait = render_slide_stage_html(
        &slides,
        0,
        ScreenRatio::MobilePortrait,
        PresentationConfig::default(),
        false,
    );
    assert!(stage_portrait.contains("odv-list-cards"));
    let standalone_portrait = export_standalone_html(&doc, ScreenRatio::MobilePortrait);
    assert!(standalone_portrait.contains("odv-list-cards"));

    // Projection invariance + .odv round-trip + .odt table export
    assert_eq!(doc, snapshot);
    let pkg = OdvPackage::new(doc.clone());
    let odv_bytes = pkg.write_to_bytes().expect("odv write");
    let restored = OdvPackage::read_from_bytes(&odv_bytes).expect("odv read");
    assert_eq!(restored.document, doc);

    let odt_bytes = export_odt_bytes(&doc, &BTreeMap::new()).expect("odt export");
    let mut odt_pkg = OdfPackage::open(&odt_bytes, &OdfLimits::DEFAULT).expect("odt open");
    let content_xml = String::from_utf8(odt_pkg.read("content.xml").unwrap().unwrap()).unwrap();
    assert!(content_xml.contains("<table:table>"));
}

#[test]
fn contract_spreadsheet_airlock_xlsx_and_ods_multi_tables_three_destinations() {
    use odv_core::commands::{Command, CommandOutcome};
    use odv_core::editor::EditorState;
    use odv_core::projection::document::render_paginated_document_html;
    use odv_core::projection::epub::export_epub_bytes;
    use odv_core::projection::presentation::{ScreenRatio, export_standalone_html};
    use odv_core::spreadsheet_import::{
        CalcPromotionConfig, ImportDestination, TableImportSelection, TableSourceKind,
        build_blocks_for_selections, inspect_spreadsheet_bytes,
    };

    // Build a multi-table .xlsx in memory: 1 named table (A1:C3) + 1 contiguous island (E1:G3)
    let xlsx_bytes = make_zip(&[
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/tables/table1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"/>
</Types>"#,
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Finance" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>Product</t></is></c>
      <c r="B1" t="inlineStr"><is><t>Q1</t></is></c>
      <c r="C1" t="inlineStr"><is><t>Q2</t></is></c>
      <c r="E1" t="inlineStr"><is><t>Task</t></is></c>
      <c r="F1" t="inlineStr"><is><t>Owner</t></is></c>
      <c r="G1" t="inlineStr"><is><t>Done</t></is></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>Alpha</t></is></c>
      <c r="B2"><v>100</v></c>
      <c r="C2"><v>150</v></c>
      <c r="E2" t="inlineStr"><is><t>Spec</t></is></c>
      <c r="F2" t="inlineStr"><is><t>Alice</t></is></c>
      <c r="G2" t="b"><v>1</v></c>
    </row>
    <row r="3">
      <c r="A3" t="inlineStr"><is><t>Beta</t></is></c>
      <c r="B3"><v>80</v></c>
      <c r="C3"><v>120</v></c>
      <c r="E3" t="inlineStr"><is><t>Test</t></is></c>
      <c r="F3" t="inlineStr"><is><t>Bob</t></is></c>
      <c r="G3" t="b"><v>0</v></c>
    </row>
  </sheetData>
  <tableParts count="1"><tablePart r:id="rId1"/></tableParts>
</worksheet>"#,
        ),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table1.xml"/>
</Relationships>"#,
        ),
        (
            "xl/tables/table1.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="1" name="RevenueTable" displayName="RevenueTable" ref="A1:C3" totalsRowShown="0">
  <tableColumns count="3">
    <tableColumn id="1" name="Product"/>
    <tableColumn id="2" name="Q1"/>
    <tableColumn id="3" name="Q2"/>
  </tableColumns>
</table>"#,
        ),
    ]);

    let xlsx_insp = inspect_spreadsheet_bytes(&xlsx_bytes).expect("xlsx inspect");
    assert_eq!(xlsx_insp.candidates.len(), 2);
    assert_eq!(
        xlsx_insp.candidates[0].source_kind,
        TableSourceKind::NamedTable
    );
    assert_eq!(xlsx_insp.candidates[0].name, "RevenueTable");
    assert!(xlsx_insp.candidates[0].calc_promotion_hint.is_some());
    assert_eq!(
        xlsx_insp.candidates[1].source_kind,
        TableSourceKind::ContiguousIsland
    );

    // Build an .ods with 2 separate contiguous islands
    let ods_bytes = make_zip(&[
        ("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"),
        (
            "content.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Sheet1">
      <table:table-row>
        <table:table-cell office:value-type="string"><text:p>City</text:p></table:table-cell>
        <table:table-cell office:value-type="string"><text:p>Pop</text:p></table:table-cell>
      </table:table-row>
      <table:table-row>
        <table:table-cell office:value-type="string"><text:p>Lyon</text:p></table:table-cell>
        <table:table-cell office:value-type="float" office:value="522000"><text:p>522000</text:p></table:table-cell>
      </table:table-row>
      <table:table-row/>
      <table:table-row>
        <table:table-cell office:value-type="string"><text:p>Item</text:p></table:table-cell>
        <table:table-cell office:value-type="string"><text:p>Cost</text:p></table:table-cell>
      </table:table-row>
      <table:table-row>
        <table:table-cell office:value-type="string"><text:p>Desk</text:p></table:table-cell>
        <table:table-cell office:value-type="currency" office:value="350" office:currency="EUR"><text:p>350 EUR</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#,
        ),
    ]);

    let ods_insp = inspect_spreadsheet_bytes(&ods_bytes).expect("ods inspect");
    assert_eq!(ods_insp.candidates.len(), 2);

    // Import into all 3 destinations + atomic InsertBlocks + single Undo
    let mut seq = 100u64;
    let mut alloc = || {
        seq += 1;
        odv_core::ast::NodeId(seq)
    };
    let hint = xlsx_insp.candidates[0]
        .calc_promotion_hint
        .as_ref()
        .expect("hint");
    let xlsx_blocks = build_blocks_for_selections(
        &xlsx_insp,
        &[
            TableImportSelection {
                candidate_id: xlsx_insp.candidates[0].id.clone(),
                destination: ImportDestination::CalcModel(CalcPromotionConfig {
                    model_id: "rev_calc".into(),
                    title: "Revenue Calc".into(),
                    row_dimension_name: hint.row_dimension_name.clone(),
                    col_dimension_name: hint.col_dimension_name.clone(),
                    metric_name: hint.suggested_metric_name.clone(),
                    global_formulas: Vec::new(),
                }),
                title_override: None,
            },
            TableImportSelection {
                candidate_id: xlsx_insp.candidates[1].id.clone(),
                destination: ImportDestination::StructuredList,
                title_override: Some("Tasks".into()),
            },
        ],
        &mut alloc,
    )
    .expect("xlsx build blocks");

    let ods_blocks = build_blocks_for_selections(
        &ods_insp,
        &[TableImportSelection {
            candidate_id: ods_insp.candidates[0].id.clone(),
            destination: ImportDestination::SemanticTable,
            title_override: Some("Cities".into()),
        }],
        &mut alloc,
    )
    .expect("ods build blocks");

    let mut all_blocks = xlsx_blocks;
    all_blocks.extend(ods_blocks);
    assert_eq!(all_blocks.len(), 3);

    let mut doc = DocumentAst::new("Import Demo", "fr");
    doc.push_heading(1, "Données importées", None);
    let mut editor = EditorState::new(doc);
    let initial_count = editor.document().blocks.len();

    assert_eq!(
        editor.apply(Command::InsertBlocks { blocks: all_blocks }),
        CommandOutcome::Applied
    );
    assert_eq!(editor.document().blocks.len(), initial_count + 3);

    let imported_doc = editor.document();
    assert!(render_paginated_document_html(imported_doc, PaperFormat::A4).contains("Revenue Calc"));
    assert!(render_paginated_document_html(imported_doc, PaperFormat::A4).contains("Cities"));
    assert!(
        export_standalone_html(imported_doc, ScreenRatio::MobilePortrait)
            .contains("odv-list-cards")
    );
    assert!(craft_epub::is_epub(
        &export_epub_bytes(imported_doc).expect("epub")
    ));

    // Single atomic Undo removes all 3 imported blocks cleanly
    assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
    assert_eq!(editor.document().blocks.len(), initial_count);
}

fn unquote_po_string(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn parse_po_catalog(po: &str) -> (std::collections::HashMap<String, String>, Vec<String>) {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        MsgId,
        MsgStr,
    }
    let mut entries = std::collections::HashMap::new();
    let mut duplicates = Vec::new();
    let mut cur_id = String::new();
    let mut cur_str = String::new();
    let mut has_id = false;
    let mut section = Section::None;

    let flush = |has_id: &mut bool,
                 cur_id: &mut String,
                 cur_str: &mut String,
                 entries: &mut std::collections::HashMap<String, String>,
                 duplicates: &mut Vec<String>| {
        if *has_id {
            if entries.contains_key(cur_id.as_str()) {
                duplicates.push(cur_id.clone());
            } else {
                entries.insert(cur_id.clone(), cur_str.clone());
            }
            cur_id.clear();
            cur_str.clear();
            *has_id = false;
        }
    };

    for raw_line in po.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            flush(
                &mut has_id,
                &mut cur_id,
                &mut cur_str,
                &mut entries,
                &mut duplicates,
            );
            section = Section::None;
            continue;
        }
        if let Some(rest) = line.strip_prefix("msgid ") {
            flush(
                &mut has_id,
                &mut cur_id,
                &mut cur_str,
                &mut entries,
                &mut duplicates,
            );
            let inner = rest.trim();
            if let Some(s) = inner.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                cur_id.push_str(&unquote_po_string(s));
            }
            has_id = true;
            section = Section::MsgId;
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            let inner = rest.trim();
            if let Some(s) = inner.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
                cur_str.push_str(&unquote_po_string(s));
            }
            section = Section::MsgStr;
        } else if let Some(s) = line.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
            match section {
                Section::MsgId => cur_id.push_str(&unquote_po_string(s)),
                Section::MsgStr => cur_str.push_str(&unquote_po_string(s)),
                Section::None => {}
            }
        }
    }
    flush(
        &mut has_id,
        &mut cur_id,
        &mut cur_str,
        &mut entries,
        &mut duplicates,
    );
    (entries, duplicates)
}

fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(read_dir) = std::fs::read_dir(dir) {
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
}

fn extract_tr_literals(src: &str) -> Vec<String> {
    let bytes = src.as_bytes();
    let mut keys = Vec::new();
    let mut i = 0usize;
    while i + 3 < bytes.len() {
        let is_boundary = i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric()
                || bytes[i - 1] == b'_'
                || bytes[i - 1] == b'.');
        if is_boundary && bytes[i] == b't' && bytes[i + 1] == b'r' {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'(' {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'"' {
                    j += 1;
                    let mut raw = String::new();
                    let mut escaped = false;
                    while j < bytes.len() {
                        let ch = src[j..].chars().next().unwrap_or('\0');
                        let clen = ch.len_utf8();
                        if escaped {
                            raw.push('\\');
                            raw.push(ch);
                            escaped = false;
                            j += clen;
                        } else if ch == '\\' {
                            escaped = true;
                            j += clen;
                        } else if ch == '"' {
                            keys.push(unquote_po_string(&raw));
                            j += clen;
                            break;
                        } else {
                            raw.push(ch);
                            j += clen;
                        }
                    }
                    i = j;
                    continue;
                }
            }
        }
        i += src[i..].chars().next().map_or(1, char::len_utf8);
    }
    keys
}

#[test]
fn contract_i18n_fr_po_covers_all_tr_calls_without_duplicates() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root");
    let po_content =
        std::fs::read_to_string(root.join("locales/fr.po")).expect("read locales/fr.po");
    let (catalog, duplicates) = parse_po_catalog(&po_content);
    assert!(
        duplicates.is_empty(),
        "Duplicate msgids in locales/fr.po: {duplicates:?}"
    );

    let empty_translations: Vec<&String> = catalog
        .iter()
        .filter(|(k, v)| !k.is_empty() && v.trim().is_empty())
        .map(|(k, _)| k)
        .collect();
    assert!(
        empty_translations.is_empty(),
        "Empty msgstr entries in locales/fr.po: {empty_translations:?}"
    );

    let mut rs_files = Vec::new();
    collect_rs_files(&root.join("crates/odv-core/src"), &mut rs_files);
    collect_rs_files(&root.join("crates/odv-ui/src"), &mut rs_files);
    assert!(!rs_files.is_empty());

    let mut missing = Vec::new();
    for path in rs_files {
        let src = std::fs::read_to_string(&path).expect("read rs source");
        for key in extract_tr_literals(&src) {
            if !catalog.contains_key(&key) && !missing.contains(&key) {
                missing.push(key);
            }
        }
    }
    assert!(
        missing.is_empty(),
        "Missing fr.po translations for tr(...) keys: {missing:?}"
    );
}
