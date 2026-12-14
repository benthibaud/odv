use super::*;
use crate::ast::{BlockNode, Visibility};

#[test]
fn contract_editor_typing_split_bold_and_undo() {
    let mut doc = DocumentAst::new("Editor", "fr");
    let p_id = doc.push_paragraph("Bonjour", Visibility::All);
    let mut editor = EditorState::new(doc);
    editor.focus_block(p_id);

    editor.insert_text(" à tous");
    assert_eq!(
        editor.active_block_plain_text().as_deref(),
        Some("Bonjour à tous")
    );

    editor.toggle_strong();
    let html = editor.render_main_inner_html(ViewMode::Document, "ODV", "F2");
    assert!(html.contains("<strong>Bonjour à tous</strong><span class=\"odv-caret\"></span>"));

    editor.split_block();
    assert_eq!(editor.document().blocks.len(), 2);

    assert!(editor.undo());
    assert_eq!(editor.document().blocks.len(), 1);
}

#[test]
fn contract_intrablock_selection_bold_italic_and_copy() {
    let mut doc = DocumentAst::new("Selection", "fr");
    let p_id = doc.push_paragraph("Hello semantic world", Visibility::All);
    let mut editor = EditorState::new(doc);
    editor.focus_block(p_id);

    // Move back 6 bytes (" world"), then select "semantic" (8 bytes)
    for _ in 0..6 {
        editor.move_left(false);
    }
    for _ in 0..8 {
        editor.move_left(true);
    }

    assert_eq!(editor.copy_text().as_deref(), Some("semantic"));

    // Apply bold + italic only to "semantic"
    editor.toggle_strong();
    editor.toggle_emphasis();

    let html = editor.render_main_inner_html(ViewMode::Document, "ODV", "F2");
    assert!(html.contains("Hello "));
    assert!(html.contains("<span class=\"odv-caret\"></span><mark class=\"odv-selection\"><strong><em>semantic</em></strong></mark>"));
    assert!(html.contains(" world"));

    // Convert paragraph to h2 and back
    editor.set_active_block_heading(Some(2));
    assert!(matches!(
        editor.document().blocks[0],
        BlockNode::Heading { level: 2, .. }
    ));
    editor.set_active_block_heading(None);
    assert!(matches!(
        editor.document().blocks[0],
        BlockNode::Paragraph { .. }
    ));
}

#[test]
fn contract_autotext_f3_expansion_and_micro_typo() {
    let mut doc = DocumentAst::new("AutoText", "fr");
    let p_id = doc.push_paragraph("", Visibility::All);
    let mut editor = EditorState::new(doc);
    editor.focus_block(p_id);

    for ch in ["o", "e", "u", "f", " ", "!", " "] {
        editor.insert_text_with_typo(ch);
    }
    assert_eq!(
        editor.active_block_plain_text().as_deref(),
        Some("œuf\u{00A0}! ")
    );

    for ch in ["f", "o", "c", "u", "s"] {
        editor.insert_text_with_typo(ch);
    }
    let catalog = AutoTextCatalog::default_catalog();
    assert!(editor.trigger_autotext(&catalog));
    assert!(matches!(
        editor.document().blocks.last(),
        Some(BlockNode::Aside { kind, .. }) if kind == "encadre-focus"
    ));
}

#[test]
fn contract_word_navigation_home_end_select_all_and_delete() {
    let mut doc = DocumentAst::new("Nav", "fr");
    let p_id = doc.push_paragraph("Alpha Beta Gamma", Visibility::All);
    let mut editor = EditorState::new(doc);
    editor.focus_block(p_id);

    editor.move_home(false);
    assert_eq!(editor.cursor().unwrap().offset, 0);

    editor.move_word_right(true);
    assert_eq!(editor.copy_text().as_deref(), Some("Alpha "));

    editor.move_end(false);
    editor.move_word_left(true);
    assert_eq!(editor.copy_text().as_deref(), Some("Gamma"));

    editor.select_all_in_block();
    assert_eq!(editor.copy_text().as_deref(), Some("Alpha Beta Gamma"));

    editor.move_home(false);
    editor.delete_forward();
    assert_eq!(
        editor.active_block_plain_text().as_deref(),
        Some("lpha Beta Gamma")
    );
}

#[test]
fn contract_mouse_click_drag_and_double_click_word() {
    let mut doc = DocumentAst::new("Mouse", "fr");
    let p_id = doc.push_paragraph("Bonjour sémantique rapide", Visibility::All);
    let mut editor = EditorState::new(doc);

    // Double-click inside "sémantique" (byte offset ~12)
    editor.select_word_at(p_id, 12);
    assert_eq!(editor.copy_text().as_deref(), Some("sémantique"));

    // Click at offset 0 then drag to offset 7 ("Bonjour")
    editor.set_cursor_at(p_id, 0, false);
    assert!(editor.selection_range().is_none());
    editor.set_cursor_at(p_id, 7, true);
    assert_eq!(editor.copy_text().as_deref(), Some("Bonjour"));
}

#[test]
fn contract_ctrl_a_whole_document_vs_ctrl_shift_a_block() {
    let mut doc = DocumentAst::new("SelectAll", "fr");
    doc.push_heading(1, "Titre", None);
    let p_id = doc.push_paragraph("Paragraphe", Visibility::All);
    let mut editor = EditorState::new(doc);
    editor.focus_block(p_id);

    editor.select_all_doc();
    assert_eq!(editor.copy_text().as_deref(), Some("Titre\n\nParagraphe"));
    let html = editor.render_main_inner_html(ViewMode::Document, "ODV", "F2");
    assert!(html.contains("<mark class=\"odv-selection\">Titre</mark>"));
    assert!(html.contains("<mark class=\"odv-selection\">Paragraphe</mark>"));

    editor.select_all_in_block();
    assert_eq!(editor.copy_text().as_deref(), Some("Paragraphe"));
}

#[test]
fn contract_mindmap_keyboard_workflow_preserves_explanations() {
    let mut doc = DocumentAst::new("MM", "fr");
    let h1 = doc.push_heading(1, "Branche A", Some("Note A".into()));
    doc.push_paragraph("Texte explicatif A", Visibility::All);
    let h2 = doc.push_heading(1, "Branche B", None);
    doc.push_paragraph("Texte explicatif B", Visibility::All);

    let mut editor = EditorState::new(doc);
    editor.focus_block(h1);
    assert!(editor.toggle_heading_collapsed());
    assert!(editor.document().mindmap_outline()[0].collapsed);

    let child = editor.add_mindmap_child("Sous-branche A1").unwrap();
    assert_eq!(editor.document().mindmap_outline()[1].id, child);
    assert_eq!(editor.document().mindmap_outline()[1].level, 2);

    editor.focus_block(h2);
    assert!(editor.move_active_branch(true));
    let outline = editor.document().mindmap_outline();
    assert_eq!(outline[0].id, h2);
    assert_eq!(outline[1].id, h1);
}

#[test]
fn contract_cross_block_mouse_selection_and_paginated_document_view() {
    let mut doc = DocumentAst::new("Multi", "fr");
    let h_id = doc.push_heading(1, "Bonjour", None);
    let p_id = doc.push_paragraph("Monde entier", Visibility::All);
    let mut editor = EditorState::new(doc);

    editor.set_cursor_at(h_id, 3, false);
    editor.set_cursor_at(p_id, 5, true);
    assert_eq!(editor.copy_text().as_deref(), Some("jour\n\nMonde"));

    let html = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F2");
    assert!(html.contains("class=\"paper-sheet paper-a4\""));
    assert!(html.contains("class=\"paper-body\""));
    assert!(html.contains("Page 1 / 1"));
    assert!(html.contains("<mark class=\"odv-selection\">jour</mark>"));
    assert!(html.contains("<mark class=\"odv-selection\">Monde</mark>"));

    editor.backspace();
    assert_eq!(editor.document().blocks.len(), 1);
    assert_eq!(
        editor.active_block_plain_text().as_deref(),
        Some("Bon entier")
    );
}

#[test]
fn contract_dirty_flag_tracks_edits_undo_and_atomic_save() {
    let mut doc = DocumentAst::new("Dirty Contract", "en");
    doc.push_paragraph("Hello", Visibility::All);
    let mut editor = EditorState::new(doc);

    assert!(!editor.is_dirty());

    editor.insert_text(" world");
    assert!(editor.is_dirty());

    assert!(editor.undo());
    assert!(!editor.is_dirty());

    assert!(editor.redo());
    assert!(editor.is_dirty());

    let test_dir =
        std::env::temp_dir().join(format!("odv_editor_dirty_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&test_dir);
    std::fs::create_dir_all(&test_dir).unwrap();
    let target = test_dir.join("saved.odv");

    editor
        .save_odv(&target)
        .expect("save_odv must succeed atomically");
    assert!(!editor.is_dirty());

    let loaded = crate::format::OdvPackage::load_from_file(&target).unwrap();
    assert_eq!(&loaded.document, editor.document());

    editor.insert_text("!");
    assert!(editor.is_dirty());

    let _ = std::fs::remove_dir_all(&test_dir);
}

#[test]
fn contract_spellchecker_highlights_misspelled_words_without_mutating_ast() {
    let aff = "SET UTF-8\n";
    let dic = "3\nbonjour\nmonde\nvalide\n";
    let checker = Arc::new(SpellChecker::from_aff_dic(aff, dic).unwrap());

    let mut doc = DocumentAst::new("Spell Contract", "fr");
    let p_id = doc.push_paragraph("bonjour erreurxyz monde", Visibility::All);
    let mut editor = EditorState::new(doc.clone());
    editor.set_spell_checker(Some(checker));

    assert!(editor.is_spell_check_active());
    assert_eq!(
        editor.spell_errors_in_block(p_id),
        vec![(8, "erreurxyz".to_string())]
    );

    let html = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F7");
    assert!(html.contains("<u class=\"odv-misspelled\">erreurxyz</u>"));
    assert!(!html.contains("<u class=\"odv-misspelled\">bonjour</u>"));
    assert!(!editor.is_dirty());
    assert_eq!(editor.document(), &doc);

    assert!(!editor.toggle_spell_check());
    let html_off = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F7");
    assert!(!html_off.contains("odv-misspelled"));

    assert!(editor.toggle_spell_check());
    editor.set_cursor_at(p_id, 8, false);
    editor.select_word_at(p_id, 10);
    editor.insert_text("valide");
    let html_fixed = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F7");
    assert!(!html_fixed.contains("odv-misspelled"));
}

#[test]
fn contract_list_and_thematic_break_interactive_rendering() {
    let mut doc = DocumentAst::new("Orphans", "fr");
    let ul_id = doc.push_list(false, vec!["Alpha".into(), "Beta".into()], Visibility::All);
    let hr_id = doc.push_thematic_break();
    let ol_id = doc.push_list(true, vec!["Un".into(), "Deux".into()], Visibility::All);

    let mut editor = EditorState::new(doc);
    editor.set_cursor_at(ul_id, 6 + 2, false); // inside "Beta" at offset 2
    editor.set_cursor_at(ul_id, 6 + 4, true); // select "ta"

    let doc_html = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F2");
    assert!(doc_html.contains(&format!(
        "<ul id=\"odv-{}\" class=\"odv-block odv-active-block\">",
        ul_id.0
    )));
    assert!(doc_html.contains("<li data-item-offset=\"0\">Alpha</li>"));
    assert!(doc_html.contains("<li data-item-offset=\"6\">Be<mark class=\"odv-selection\">ta</mark><span class=\"odv-caret\"></span></li>"));
    assert!(doc_html.contains(&format!(
        "<hr id=\"odv-{}\" class=\"odv-block odv-thematic-break\" />",
        hr_id.0
    )));
    assert!(doc_html.contains(&format!("<ol id=\"odv-{}\" class=\"odv-block\">", ol_id.0)));

    // Active ThematicBreak
    editor.focus_block(hr_id);
    let main_html = editor.render_main_inner_html(ViewMode::Document, "Doc", "F2");
    assert!(main_html.contains(&format!(
        "<hr id=\"odv-{}\" class=\"odv-block odv-thematic-break odv-active-block\" />",
        hr_id.0
    )));

    // Selected ThematicBreak inside Ctrl+A span
    editor.select_all_doc();
    let sel_html = editor.render_document_inner_html(PaperFormat::A4, "Doc", "F2");
    assert!(sel_html.contains("odv-selected-block"));
}
