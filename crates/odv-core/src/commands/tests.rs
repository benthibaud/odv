use super::*;
use crate::ast::{DocumentAst, InlineNode};
use crate::model::ColumnType;
use crate::model::selection::block_children_slice;
use crate::presentation::{ScreenRatio, export_standalone_html};

#[test]
fn contract_ctrl_a_delete_and_typing_single_undo() {
    let mut doc = DocumentAst::new("Ctrl+A Contract", "fr");
    let h_id = doc.push_heading(1, "Titre principal", None);
    doc.push_paragraph("Premier paragraphe", Visibility::All);
    let last_id = doc.push_paragraph("Dernier paragraphe", Visibility::All);
    let original_doc = doc.clone();

    let mut editor = EditorState::new(doc);

    // Ctrl+A produces an ordinary selection from start of first block to end of last block
    assert_eq!(
        editor.apply(Command::SelectAllDocument),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.selection.anchor,
        Some(Cursor {
            block_id: h_id,
            offset: 0
        })
    );
    assert_eq!(
        editor.selection.focus,
        Some(Cursor {
            block_id: last_id,
            offset: "Dernier paragraphe".len()
        })
    );

    // Backspace deletes all content in a single Undo step
    assert_eq!(editor.apply(Command::Backspace), CommandOutcome::Applied);
    assert_eq!(editor.document().blocks.len(), 1);
    assert_eq!(editor.active_block_plain_text().as_deref(), Some(""));

    assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
    assert_eq!(editor.document(), &original_doc);
    assert!(!editor.history.can_undo());

    // DeleteForward after Ctrl+A also works in a single Undo step
    assert_eq!(
        editor.apply(Command::SelectAllDocument),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::DeleteForward),
        CommandOutcome::Applied
    );
    assert_eq!(editor.document().blocks.len(), 1);
    assert_eq!(editor.active_block_plain_text().as_deref(), Some(""));
    assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
    assert_eq!(editor.document(), &original_doc);
    assert!(!editor.history.can_undo());

    // Typing after Ctrl+A replaces the whole document in 1 single Undo step
    assert_eq!(
        editor.apply(Command::SelectAllDocument),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::InsertTextWithTypo { text: "X".into() }),
        CommandOutcome::Applied
    );
    assert_eq!(editor.document().blocks.len(), 1);
    assert_eq!(editor.active_block_plain_text().as_deref(), Some("X"));

    assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
    assert_eq!(editor.document(), &original_doc);
    assert!(!editor.history.can_undo());

    // ToggleStrong after Ctrl+A applies to all blocks in 1 Undo step
    assert_eq!(
        editor.apply(Command::SelectAllDocument),
        CommandOutcome::Applied
    );
    assert_eq!(editor.apply(Command::ToggleStrong), CommandOutcome::Applied);
    for block in &editor.document().blocks {
        let children = block_children_slice(block).unwrap();
        assert!(matches!(children.first(), Some(InlineNode::Strong { .. })));
    }
    assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
    assert_eq!(editor.document(), &original_doc);
}

#[test]
fn contract_gdpr_visibility_blocks_merge_and_preserves_purge() {
    let mut doc = DocumentAst::new("GDPR Merge Contract", "fr");
    let p_all = doc.push_paragraph("Public text", Visibility::All);
    let p_secret = doc.push_paragraph("Secret GDPR data", Visibility::OnlyPrint);
    let original_doc = doc.clone();

    let mut editor = EditorState::new(doc);

    // Cross-block selection from middle of All to middle of OnlyPrint
    editor.apply(Command::SetCursorAt {
        block_id: p_all,
        offset: 6,
        extend_selection: false,
    });
    editor.apply(Command::SetCursorAt {
        block_id: p_secret,
        offset: 6,
        extend_selection: true,
    });

    let expected_rejection = CommandOutcome::Rejected(CommandRejection::VisibilityConflict {
        source: Visibility::OnlyPrint,
        target: Visibility::All,
    });

    assert_eq!(editor.apply(Command::Backspace), expected_rejection);
    assert_eq!(editor.document(), &original_doc);
    assert!(!editor.history.can_undo());

    assert_eq!(
        editor.apply(Command::InsertText {
            text: "override".into()
        }),
        expected_rejection
    );
    assert_eq!(editor.document(), &original_doc);
    assert!(!editor.history.can_undo());

    // Backspace at offset 0 of OnlyPrint block must also be rejected
    editor.apply(Command::SetCursorAt {
        block_id: p_secret,
        offset: 0,
        extend_selection: false,
    });
    assert_eq!(editor.apply(Command::Backspace), expected_rejection);
    assert_eq!(editor.document(), &original_doc);

    // DeleteForward at end of All block must also be rejected
    editor.apply(Command::SetCursorAt {
        block_id: p_all,
        offset: "Public text".len(),
        extend_selection: false,
    });
    assert_eq!(editor.apply(Command::DeleteForward), expected_rejection);
    assert_eq!(editor.document(), &original_doc);

    // SplitBlock inside OnlyPrint preserves OnlyPrint visibility on the new block
    editor.apply(Command::SetCursorAt {
        block_id: p_secret,
        offset: 6,
        extend_selection: false,
    });
    assert_eq!(editor.apply(Command::SplitBlock), CommandOutcome::Applied);
    assert_eq!(editor.document().blocks.len(), 3);
    assert_eq!(
        editor.document().blocks[1].visibility(),
        Visibility::OnlyPrint
    );
    assert_eq!(
        editor.document().blocks[2].visibility(),
        Visibility::OnlyPrint
    );

    let standalone = export_standalone_html(editor.document(), ScreenRatio::Desktop16x9);
    assert!(!standalone.contains("Secret"));
    assert!(!standalone.contains("GDPR data"));
}

#[test]
fn contract_multiline_paste_splits_paragraphs_without_micro_typo() {
    let mut doc = DocumentAst::new("Paste Contract", "fr");
    let p_id = doc.push_paragraph("Début Fin", Visibility::All);
    let original_doc = doc.clone();

    let mut editor = EditorState::new(doc);
    editor.apply(Command::SetCursorAt {
        block_id: p_id,
        offset: "Début ".len(),
        extend_selection: false,
    });

    assert_eq!(
        editor.apply(Command::InsertText {
            text: "Ligne --help \"brut\" !\r\nDeuxième : ?\nTroisième".into(),
        }),
        CommandOutcome::Applied
    );

    assert_eq!(editor.document().blocks.len(), 3);
    assert_eq!(
        block_plain_text(&editor.document().blocks[0]).as_deref(),
        Some("Début Ligne --help \"brut\" !")
    );
    assert_eq!(
        block_plain_text(&editor.document().blocks[1]).as_deref(),
        Some("Deuxième : ?")
    );
    assert_eq!(
        block_plain_text(&editor.document().blocks[2]).as_deref(),
        Some("TroisièmeFin")
    );

    for block in &editor.document().blocks {
        assert!(matches!(block, BlockNode::Paragraph { .. }));
        let plain = block_plain_text(block).unwrap();
        assert!(!plain.contains('\n'));
        assert!(!plain.contains('\r'));
        assert!(!plain.contains('\u{00A0}'));
        assert!(!plain.contains('—'));
        assert!(!plain.contains('«'));
    }

    // Single Undo restores the entire initial state
    assert_eq!(editor.apply(Command::Undo), CommandOutcome::Applied);
    assert_eq!(editor.document(), &original_doc);
    assert!(!editor.history.can_undo());

    // Multiline paste inside OnlyPrint propagates OnlyPrint to created paragraphs
    let mut gdpr_doc = DocumentAst::new("GDPR Paste", "fr");
    let gdpr_id = gdpr_doc.push_paragraph("Confidentiel ", Visibility::OnlyPrint);
    let mut gdpr_editor = EditorState::new(gdpr_doc);
    gdpr_editor.apply(Command::FocusBlock { block_id: gdpr_id });
    assert_eq!(
        gdpr_editor.apply(Command::InsertText {
            text: "L1\nL2".into(),
        }),
        CommandOutcome::Applied
    );
    assert_eq!(gdpr_editor.document().blocks.len(), 2);
    assert_eq!(
        gdpr_editor.document().blocks[0].visibility(),
        Visibility::OnlyPrint
    );
    assert_eq!(
        gdpr_editor.document().blocks[1].visibility(),
        Visibility::OnlyPrint
    );
}

#[test]
fn contract_list_editing_split_merge_style_toggle_and_undo() {
    let mut doc = DocumentAst::new("List Contract", "fr");
    let p_id = doc.push_paragraph("Premier", Visibility::All);
    let mut editor = EditorState::new(doc);
    editor.focus_block(p_id);

    // Convert Paragraph -> unordered List
    editor.toggle_list(false);
    assert!(matches!(
        editor.document().blocks[0],
        BlockNode::List { ordered: false, .. }
    ));

    // Typing & French micro-typo inside List item
    editor.insert_text_with_typo(" ");
    editor.insert_text_with_typo("!");
    assert_eq!(
        editor.active_block_plain_text().as_deref(),
        Some("Premier\u{00A0}!")
    );

    // Split item with Enter -> 2 items in same List
    editor.split_block();
    editor.insert_text("Deuxième");
    if let BlockNode::List { items, .. } = &editor.document().blocks[0] {
        assert_eq!(items.len(), 2);
    } else {
        panic!("Expected List");
    }

    // Toggle ordered list
    editor.toggle_list(true);
    assert!(matches!(
        editor.document().blocks[0],
        BlockNode::List { ordered: true, .. }
    ));

    // Cross-item selection + ToggleStrong
    editor.select_all_in_block();
    editor.toggle_strong();
    if let BlockNode::List { items, .. } = &editor.document().blocks[0] {
        assert!(matches!(items[0].first(), Some(InlineNode::Strong { .. })));
        assert!(matches!(items[1].first(), Some(InlineNode::Strong { .. })));
    }

    // Backspace at start of second item merges items back into one
    let item2_start = editor
        .active_block_plain_text()
        .unwrap()
        .find('\n')
        .unwrap()
        + 1;
    editor.set_cursor_at(p_id, item2_start, false);
    editor.backspace();
    if let BlockNode::List { items, .. } = &editor.document().blocks[0] {
        assert_eq!(items.len(), 1);
    }

    // Double Enter at end of empty last item exits list to a new Paragraph
    editor.move_end(false);
    editor.split_block();
    editor.split_block();
    assert_eq!(editor.document().blocks.len(), 2);
    assert!(matches!(
        editor.document().blocks[1],
        BlockNode::Paragraph { .. }
    ));

    // Undo exits list back
    assert!(editor.undo());
    assert_eq!(editor.document().blocks.len(), 1);

    // ToggleList off converts List back to Paragraph(s)
    editor.focus_block(p_id);
    editor.toggle_list(true);
    assert!(matches!(
        editor.document().blocks[0],
        BlockNode::Paragraph { .. }
    ));
}

#[test]
fn contract_thematic_break_insert_focus_edit_and_delete() {
    let mut doc = DocumentAst::new("HR Contract", "fr");
    let p1 = doc.push_paragraph("Avant", Visibility::All);
    let p2 = doc.push_paragraph("Après", Visibility::All);
    let mut editor = EditorState::new(doc);
    editor.focus_block(p1);

    let hr_id = editor.insert_thematic_break().expect("must insert HR");
    assert_eq!(editor.document().blocks.len(), 3);
    assert!(matches!(
        editor.document().blocks[1],
        BlockNode::ThematicBreak { id } if id == hr_id
    ));

    // Navigation skips into ThematicBreak
    editor.focus_block(p1);
    editor.move_down(ViewMode::Document);
    assert_eq!(editor.cursor().map(|c| c.block_id), Some(hr_id));
    editor.move_down(ViewMode::Document);
    assert_eq!(editor.cursor().map(|c| c.block_id), Some(p2));

    // Backspace at offset 0 of p2 deletes preceding ThematicBreak
    editor.move_home(false);
    editor.backspace();
    assert_eq!(editor.document().blocks.len(), 2);
    assert_eq!(editor.cursor().map(|c| c.block_id), Some(p2));

    // Undo restores ThematicBreak, then Backspace directly on ThematicBreak deletes it
    assert!(editor.undo());
    assert_eq!(editor.document().blocks.len(), 3);
    editor.focus_block(hr_id);
    editor.backspace();
    assert_eq!(editor.document().blocks.len(), 2);

    // Undo, then Enter on ThematicBreak inserts Paragraph after it
    assert!(editor.undo());
    editor.focus_block(hr_id);
    editor.split_block();
    assert_eq!(editor.document().blocks.len(), 4);
    assert!(matches!(
        editor.document().blocks[2],
        BlockNode::Paragraph { .. }
    ));
}

#[test]
fn contract_ctrl_a_and_multiblock_selection_preserve_hidden_blocks() {
    // 1) Document view: OnlyMindMap & OnlyWeb blocks must never be selected or deleted by Ctrl+A
    let mut doc = DocumentAst::new("Hidden Safety", "fr");
    let h_id = doc.push_heading(1, "Visible", None);
    let mm_id =
        doc.push_heading_with_visibility(2, "CARTE_MENTALE_SECRETE", None, Visibility::OnlyMindMap);
    let web_id = doc.push_paragraph("WEB_UNIQUEMENT", Visibility::OnlyWeb);
    let p_id = doc.push_paragraph("Corps visible", Visibility::All);
    let mm_end_id =
        doc.push_heading_with_visibility(2, "FIN_CARTE_MENTALE", None, Visibility::OnlyMindMap);

    let mut editor = EditorState::new(doc.clone());
    editor.set_view_mode(ViewMode::Document);
    editor.select_all_doc();

    let copied = editor.copy_text().unwrap_or_default();
    assert!(copied.contains("Visible"));
    assert!(copied.contains("Corps visible"));
    assert!(!copied.contains("CARTE_MENTALE_SECRETE"));
    assert!(!copied.contains("WEB_UNIQUEMENT"));
    assert!(!copied.contains("FIN_CARTE_MENTALE"));

    // Backspace after Ctrl+A in Document view deletes visible content but preserves hidden blocks
    assert_eq!(editor.apply(Command::Backspace), CommandOutcome::Applied);
    assert!(editor.document().index_of(mm_id).is_some());
    assert!(editor.document().index_of(web_id).is_some());
    assert!(editor.document().index_of(mm_end_id).is_some());

    // Single Undo restores exact initial document
    assert!(editor.undo());
    assert_eq!(editor.document(), &doc);

    // Adjacent Backspace/DeleteForward must not merge or delete hidden neighbor
    editor.set_cursor_at(p_id, 0, false);
    assert_eq!(editor.apply(Command::Backspace), CommandOutcome::NoOp);
    editor.set_cursor_at(h_id, "Visible".len(), false);
    assert_eq!(editor.apply(Command::DeleteForward), CommandOutcome::NoOp);
    assert_eq!(editor.document(), &doc);

    // 2) MindMap view: Ctrl+A must preserve hidden explanatory paragraphs
    let mut mm_doc = DocumentAst::new("MM Safety", "fr");
    mm_doc.push_heading(1, "Noeud 1", None);
    let exp_id = mm_doc.push_paragraph("Explication longue préservée", Visibility::All);
    mm_doc.push_heading(2, "Noeud 2", None);
    let mut mm_editor = EditorState::new(mm_doc.clone());
    mm_editor.set_view_mode(ViewMode::MindMap);
    mm_editor.select_all_doc();

    let mm_copied = mm_editor.copy_text().unwrap_or_default();
    assert!(mm_copied.contains("Noeud 1"));
    assert!(mm_copied.contains("Noeud 2"));
    assert!(!mm_copied.contains("Explication longue préservée"));

    assert_eq!(mm_editor.apply(Command::Backspace), CommandOutcome::Applied);
    assert!(mm_editor.document().index_of(exp_id).is_some());
    assert!(mm_editor.undo());
    assert_eq!(mm_editor.document(), &mm_doc);
}

#[test]
fn contract_inspector_metadata_visibility_and_notes_roundtrip_and_undo() {
    use crate::format::OdvPackage;
    use crate::presentation::ScreenRatio;
    use crate::projection::presentation::{build_slides, export_standalone_html};

    let mut doc = DocumentAst::new("Initial Title", "en");
    let h1 = doc.push_heading(1, "Public Heading", None);
    let p_secret = doc.push_paragraph("Confidential internal block", Visibility::All);
    let mut editor = EditorState::new(doc);

    assert_eq!(
        editor.apply(Command::SetDocumentTitle {
            title: "Updated Title".into(),
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetDocumentAuthor {
            author: "Ada Lovelace".into(),
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetDocumentLanguage {
            language: "fr".into(),
        }),
        CommandOutcome::Applied
    );

    editor.focus_block(h1);
    assert_eq!(
        editor.apply(Command::SetActiveHeadingNote {
            note: Some("MindMap branch note".into()),
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetActiveBlockPresenterNote {
            note: Some("SECRET_PRESENTER_SPEECH".into()),
        }),
        CommandOutcome::Applied
    );

    editor.focus_block(p_secret);
    assert_eq!(
        editor.apply(Command::SetActiveBlockVisibility {
            visibility: Visibility::OnlyPrint,
        }),
        CommandOutcome::Applied
    );

    assert!(editor.is_dirty());
    assert_eq!(editor.document().title, "Updated Title");
    assert_eq!(editor.document().author, "Ada Lovelace");
    assert_eq!(editor.document().language, "fr");
    assert_eq!(
        editor.document().blocks[0].note(),
        Some("MindMap branch note")
    );
    assert_eq!(
        editor.document().presenter_note(h1),
        Some("SECRET_PRESENTER_SPEECH")
    );
    assert_eq!(
        editor.document().blocks[1].visibility(),
        Visibility::OnlyPrint
    );

    // Undo reverts visibility, redo restores it
    assert!(editor.undo());
    assert_eq!(editor.document().blocks[1].visibility(), Visibility::All);
    assert!(editor.redo());
    assert_eq!(
        editor.document().blocks[1].visibility(),
        Visibility::OnlyPrint
    );

    // .odv ZIP round-trip preserves metadata, visibility, branch note & presenter note
    let pkg = OdvPackage::new(editor.document().clone());
    let bytes = pkg.write_to_bytes().expect("zip serialize");
    let restored = OdvPackage::read_from_bytes(&bytes).expect("zip deserialize");
    assert_eq!(restored.meta.author, "Ada Lovelace");
    assert_eq!(restored.document, *editor.document());

    // Presenter note appears in slide notes when enabled, never on public stage; OnlyPrint is purged from HTML
    let slides = build_slides(&restored.document);
    assert!(slides.iter().any(|s| {
        s.presenter_notes
            .contains(&"SECRET_PRESENTER_SPEECH".to_string())
    }));
    let stage_public = crate::projection::presentation::render_slide_stage_html(
        &slides,
        0,
        ScreenRatio::Desktop16x9,
        restored.document.presentation,
        false,
    );
    assert!(!stage_public.contains("SECRET_PRESENTER_SPEECH"));
    let html = export_standalone_html(&restored.document, ScreenRatio::Desktop16x9);
    assert!(!html.contains("Confidential internal block"));
}

#[test]
fn contract_editor_typing_coalescing_structural_break_and_arc_sharing() {
    let mut doc = DocumentAst::new("Editor Coalescing", "fr");
    let h1 = doc.push_heading(1, "Titre stable", None);
    let p1 = doc.push_paragraph("", Visibility::All);
    let p2 = doc.push_paragraph("Bloc intact", Visibility::All);

    let mut editor = EditorState::new(doc);
    let saved_h1 = editor.history.saved_block_arc(h1).unwrap();
    let saved_p2 = editor.history.saved_block_arc(p2).unwrap();

    editor.focus_block(p1);
    for ch in ["S", "a", "l", "u", "t"] {
        editor.insert_text_with_typo(ch);
    }
    assert_eq!(editor.history.undo_depth(), 1);
    assert_eq!(editor.active_block_plain_text().as_deref(), Some("Salut"));
    assert!(editor.is_dirty());

    // Space coalesces into the word then closes the group.
    editor.insert_text_with_typo(" ");
    assert_eq!(editor.history.undo_depth(), 1);

    // Next word forms a second Undo step; unaffected blocks still share their Arcs.
    for ch in ["t", "o", "i"] {
        editor.insert_text_with_typo(ch);
    }
    assert_eq!(editor.history.undo_depth(), 2);
    assert!(Arc::ptr_eq(
        &saved_h1,
        &editor.history.block_arc(h1).unwrap()
    ));
    assert!(Arc::ptr_eq(
        &saved_p2,
        &editor.history.block_arc(p2).unwrap()
    ));

    // Structural command (SplitBlock) creates its own Undo step and breaks coalescing.
    editor.split_block();
    assert_eq!(editor.history.undo_depth(), 3);
    assert_eq!(editor.document().blocks.len(), 4);

    // Undo structural split -> back to 3 blocks with "Salut toi".
    assert!(editor.undo());
    assert_eq!(editor.document().blocks.len(), 3);
    editor.focus_block(p1);
    assert_eq!(
        editor.active_block_plain_text().as_deref(),
        Some("Salut toi")
    );

    // Undo second word -> "Salut ", then undo first word -> "".
    assert!(editor.undo());
    editor.focus_block(p1);
    assert_eq!(editor.active_block_plain_text().as_deref(), Some("Salut "));
    assert!(editor.undo());
    editor.focus_block(p1);
    assert_eq!(editor.active_block_plain_text().as_deref(), Some(""));
    assert!(!editor.is_dirty());

    // Redo + mark_saved + dirty integrity.
    assert!(editor.redo());
    editor.mark_saved();
    assert!(!editor.is_dirty());
    editor.focus_block(p1);
    editor.insert_text("!");
    assert!(editor.is_dirty());
    assert!(editor.undo());
    assert!(!editor.is_dirty());
}

#[test]
fn contract_rich_blocks_create_edit_and_undo_atomically() {
    let mut doc = DocumentAst::new("Rich Blocks", "fr");
    doc.push_heading(1, "Intro", None);
    let mut editor = EditorState::new(doc);

    // 1. Table creation, editing and undo
    assert_eq!(
        editor.apply(Command::InsertDefaultTable {
            title: "Budget".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetActiveTableHeader {
            col: 0,
            value: "Item".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetActiveTableCell {
            row: 0,
            col: 1,
            value: "420".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::AddActiveTableRow),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::AddActiveTableColumn),
        CommandOutcome::Applied
    );
    if let Some(BlockNode::Table {
        title,
        headers,
        rows,
        ..
    }) = editor.document().blocks.get(1)
    {
        assert_eq!(title.as_deref(), Some("Budget"));
        assert_eq!(headers.len(), 3);
        assert_eq!(headers[0], "Item");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0][1], "420");
    } else {
        panic!("expected Table block");
    }
    assert!(editor.undo());
    assert!(editor.undo());
    assert_eq!(
        editor.document().blocks.get(1).and_then(|b| match b {
            BlockNode::Table { rows, headers, .. } => Some((headers.len(), rows.len())),
            _ => None,
        }),
        Some((2, 2))
    );

    // 2. StructuredList creation, type cycling and record edit
    assert_eq!(
        editor.apply(Command::InsertDefaultStructuredList {
            title: "Tasks".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::AddActiveListRecord),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetActiveListCell {
            record: 1,
            col: 1,
            raw_value: "250.5".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::CycleActiveListColumnType { col: 0 }),
        CommandOutcome::Applied
    );
    if let Some(BlockNode::StructuredList { list, .. }) = editor
        .document()
        .blocks
        .iter()
        .find(|b| matches!(b, BlockNode::StructuredList { .. }))
    {
        assert_eq!(list.title, "Tasks");
        assert_eq!(list.records.len(), 2);
        assert_eq!(list.records[1].get("amount").as_f64(), Some(250.5));
        assert_eq!(list.columns[0].col_type, ColumnType::Number);
    } else {
        panic!("expected StructuredList block");
    }

    // 3. CalcModel creation, live value + formula edit
    assert_eq!(
        editor.apply(Command::InsertDefaultCalc {
            title: "P&L".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetActiveCalcInputValue {
            metric_idx: 0,
            item_idx: 0,
            raw_value: "200".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetActiveCalcMetricFormula {
            metric_idx: 2,
            formula: Some("Revenue - Cost + 10".into())
        }),
        CommandOutcome::Applied
    );
    if let Some(BlockNode::Calc { model, .. }) = editor
        .document()
        .blocks
        .iter()
        .find(|b| matches!(b, BlockNode::Calc { .. }))
    {
        let proj = crate::model::calc::project_table(model, &model.default_view);
        let html = crate::model::calc::render_calc_table_html(&proj, false, false);
        assert!(html.contains("150")); // 200 - 60 + 10
    } else {
        panic!("expected Calc block");
    }
}

#[test]
fn contract_media_attach_save_reload_and_presentation_projection() {
    let mut doc = DocumentAst::new("Media Test", "fr");
    doc.push_heading(1, "Slides", None);
    let mut editor = EditorState::new(doc);

    // Encode 2x2 PNG in memory via craft_image_codecs
    let img = craft_image_codecs::Image::from_u8(
        2,
        2,
        craft_image_codecs::ChannelLayout::Rgba,
        vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
        ],
    )
    .expect("image");
    let png_bytes = craft_image_codecs::encode(
        &img,
        craft_image_codecs::Format::Png,
        &craft_image_codecs::EncodeOptions::default(),
    )
    .expect("png");

    let media_id = editor.next_media_id("Schema.01");
    assert_eq!(media_id, "schema_01");
    let (avif_name, png_name) = editor
        .attach_media_bytes(&media_id, &png_bytes)
        .expect("attach_media_bytes");
    assert_eq!(avif_name, "schema_01.avif");
    assert_eq!(png_name, "schema_01.png");

    assert_eq!(
        editor.apply(Command::InsertMedia {
            media_id: media_id.clone(),
            alt: "Architecture".into(),
            paper_url: Some("https://odv.example.org".into()),
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::SetActiveMediaAlt {
            alt: "Architecture v2".into()
        }),
        CommandOutcome::Applied
    );

    let slides = crate::projection::presentation::build_slides(editor.document());
    assert_eq!(slides.len(), 1);
    assert!(slides[0].slide_blocks.iter().any(|b| matches!(
        b,
        crate::projection::presentation::SlideBlock::Media { media_id: m, alt, .. }
            if m == "schema_01" && alt == "Architecture v2"
    )));
    let slide_html = editor.render_presentation_inner_html(
        0,
        crate::presentation::ScreenRatio::Desktop16x9,
        false,
        "Screen",
        "",
    );
    assert!(slide_html.contains("medias/schema_01.avif"));
    assert!(slide_html.contains("Architecture v2"));

    let out_path =
        std::env::temp_dir().join(format!("odv_media_roundtrip_{}.odv", std::process::id()));
    editor.save_odv(&out_path).expect("save_odv");
    let reloaded = crate::format::OdvPackage::load_from_file(&out_path).expect("reload");
    assert!(reloaded.medias.contains_key("schema_01.avif"));
    assert!(reloaded.medias.contains_key("schema_01.png"));
    let _ = std::fs::remove_file(&out_path);
}
