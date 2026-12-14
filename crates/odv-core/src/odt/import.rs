use std::collections::{BTreeMap, HashMap};

use craft_odf::{Limits, Package};
use roxmltree::Node;

use crate::ast::{
    BlockNode, BreakTarget, CURRENT_SCHEMA_VERSION, DocumentAst, InlineNode, Visibility,
};
use crate::document_view::plain_inlines;

use super::{OdtError, OdtImportResult, OdtSourceCapsule, OdtStyleProps, SOURCE_META_PATH};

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
