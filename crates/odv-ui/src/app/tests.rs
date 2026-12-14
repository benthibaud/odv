use super::dom_sync::*;
use super::media_net::*;
use super::*;
use crate::dialogs::{DialogKind, write_bytes_atomic};
use crate::input::{AppAction, InspectorEditOp, inspector_edit_to_command, translate_chrome_id};
use odv_core::commands::CommandOutcome;
use odv_core::editor::paper_page_step_pt;
use odv_core::media::is_valid_png;
use odv_core::odt::export_odt_bytes;
use odv_core::presentation::export_standalone_html;

fn load_document_from_path(path: &Path) -> Result<(DocumentAst, ViewMode), String> {
    load_package_from_path(path).map(|(doc, _, view)| (doc, view))
}

#[test]
fn diagnose_mindmap_svg_layout() {
    let mut ast = DocumentAst::new("Test", "fr");
    ast.push_heading(1, "Root", None);
    ast.push_heading(2, "Child", None);
    let editor = EditorState::new(ast);
    let inner = editor.render_main_inner_html(ViewMode::MindMap, "MM", "");
    let html = format!("<!DOCTYPE html><html><body><main>{inner}</main></body></html>");
    let mindmap_sheet = UserAgentStylesheet::parse(MINDMAP_CSS);
    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet(), mindmap_sheet],
            ..Default::default()
        },
    );
    doc.resolve(0.0);
    let svg_id = doc
        .query_selector("svg")
        .unwrap()
        .expect("svg node must exist");
    let node = doc.get_node(svg_id).unwrap();
    let svg_data = node.element_data().unwrap().svg_data();
    let has_svg_data = svg_data.is_some();
    let children_count = svg_data.map(|s| s.root().children().len()).unwrap_or(0);
    let size = node.final_layout().size;
    assert!(has_svg_data, "svg_data must be parsed by usvg");
    assert!(
        children_count > 0,
        "usvg tree must have rendered paths/polygons, got 0"
    );
    assert!(
        size.width > 100.0 && size.height > 100.0,
        "svg layout size must be > 100: {size:?}"
    );
}

#[test]
fn contract_no_sticky_or_backdrop_filter_in_css() {
    for (name, css) in [
        ("tokens.css", TOKENS_CSS),
        ("document.css", DOCUMENT_CSS),
        ("presentation.css", PRESENTATION_CSS),
        ("mindmap.css", MINDMAP_CSS),
        ("epub.css", EPUB_CSS),
    ] {
        let lower = css.to_ascii_lowercase();
        assert!(!lower.contains("sticky"), "{name} must not use sticky");
        assert!(
            !lower.contains("backdrop-filter"),
            "{name} must not use backdrop-filter"
        );
    }
}

#[test]
fn contract_fixed_toolbar_and_inspector_hit_test_after_scroll() {
    let mut ast = DocumentAst::new("Scroll Hit Test", "fr");
    ast.push_heading(1, "Titre", None);
    for i in 0..30 {
        ast.push_paragraph(format!("Paragraphe numéro {i}"), Visibility::All);
    }
    let editor = EditorState::new(ast);
    let html = render_app_html(
        &editor,
        RenderParams {
            active_view: ViewMode::Document,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: true,
            inspector_open: true,
            focused_inspector: None,
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );

    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            ua_stylesheets: vec![
                UserAgentStylesheet::default_sheet(),
                UserAgentStylesheet::parse(TOKENS_CSS),
                parse_document_stylesheet(),
            ],
            ..Default::default()
        },
    );
    doc.viewport_mut().window_size = (1120, 760);
    doc.resolve(0.0);
    doc.set_viewport_scroll(blitz_dom::Point { x: 0.0, y: 300.0 });

    let toolbar_id = doc
        .query_selector("#odv-fixed-toolbar")
        .unwrap()
        .expect("fixed toolbar must exist");
    let tb_loc = doc.get_node(toolbar_id).unwrap().final_layout().location;
    assert!(
        tb_loc.y.abs() < 2.0,
        "fixed toolbar must stay at y=0, got {tb_loc:?}"
    );

    let insp_btn_id = doc
        .query_selector("#odv-btn-inspector")
        .unwrap()
        .expect("inspector toggle button must exist");
    let btn_node = doc.get_node(insp_btn_id).unwrap();
    let btn_size = btn_node.final_layout().size;
    let btn_box = btn_node.final_layout();
    let _ = (btn_size, btn_box);

    // Hit in viewport coordinates (x, y) without +scroll
    let open_btn_id = doc
        .query_selector("#odv-btn-open")
        .unwrap()
        .expect("open button must exist");
    let open_node = doc.get_node(open_btn_id).unwrap();
    let open_size = open_node.final_layout().size;
    assert!(open_size.width > 10.0 && open_size.height > 10.0);
    let hit = doc.hit(24.0, 22.0).expect("hit on fixed toolbar");
    let mut cur = Some(hit.node_id);
    let mut found_toolbar = false;
    while let Some(nid) = cur {
        let n = doc.get_node(nid).unwrap();
        if n.attr(blitz_dom::local_name!("id")) == Some("odv-fixed-toolbar") {
            found_toolbar = true;
            break;
        }
        cur = n.parent;
    }
    assert!(
        found_toolbar,
        "viewport hit at (24, 22) after scroll must land on #odv-fixed-toolbar"
    );

    let insp_id = doc
        .query_selector("#odv-inspector")
        .unwrap()
        .expect("inspector must exist");
    let insp_layout = doc.get_node(insp_id).unwrap().final_layout();
    assert!(
        insp_layout.location.x >= 800.0 && insp_layout.size.width >= 290.0,
        "inspector must dock on the right: {insp_layout:?}"
    );
}

#[test]
fn contract_autoscroll_zones_and_max_scroll_bound() {
    assert_eq!(autoscroll_delta_y(20.0, 760.0), -AUTOSCROLL_STEP_PX);
    assert_eq!(autoscroll_delta_y(300.0, 760.0), 0.0);
    assert_eq!(autoscroll_delta_y(740.0, 760.0), AUTOSCROLL_STEP_PX);
    assert_eq!(autoscroll_delta_y(115.0, 120.0), 0.0);

    let mut short_ast = DocumentAst::new("Short Doc", "fr");
    short_ast.push_paragraph("Court.", Visibility::All);
    let short_editor = EditorState::new(short_ast);
    let short_html = render_app_html(
        &short_editor,
        RenderParams {
            active_view: ViewMode::Document,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: false,
            inspector_open: false,
            focused_inspector: None,
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );
    let mut short_doc = HtmlDocument::from_html(
        &short_html,
        DocumentConfig {
            font_ctx: Some(parley::FontContext::new()),
            ua_stylesheets: vec![
                UserAgentStylesheet::default_sheet(),
                UserAgentStylesheet::parse(TOKENS_CSS),
                parse_document_stylesheet(),
            ],
            ..Default::default()
        },
    );
    // A single A4 page is ~1251px tall; use a taller viewport to verify content <= viewport.
    short_doc.viewport_mut().window_size = (1120, 1600);
    short_doc.resolve(0.0);
    assert_eq!(max_viewport_scroll_y(&short_doc), 0.0);
    assert_eq!(advance_scroll_y(0.0, AUTOSCROLL_STEP_PX, 0.0), None);

    let mut long_ast = DocumentAst::new("Long Doc", "fr");
    for i in 0..30 {
        long_ast.push_paragraph(
            format!("Paragraphe {i} pour dépasser largement la hauteur du viewport."),
            Visibility::All,
        );
    }
    let long_editor = EditorState::new(long_ast);
    let long_html = render_app_html(
        &long_editor,
        RenderParams {
            active_view: ViewMode::Document,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: false,
            inspector_open: false,
            focused_inspector: None,
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );
    let mut long_doc = HtmlDocument::from_html(
        &long_html,
        DocumentConfig {
            font_ctx: Some(parley::FontContext::new()),
            ua_stylesheets: vec![
                UserAgentStylesheet::default_sheet(),
                UserAgentStylesheet::parse(TOKENS_CSS),
                parse_document_stylesheet(),
            ],
            ..Default::default()
        },
    );
    long_doc.viewport_mut().window_size = (1120, 760);
    long_doc.resolve(0.0);
    let max_y = max_viewport_scroll_y(&long_doc);
    assert!(max_y > 0.0, "long document must have max_scroll > 0");

    let mut scroll_y = 0.0;
    let mut ticks = 0;
    while let Some(next_y) = advance_scroll_y(scroll_y, AUTOSCROLL_STEP_PX, max_y) {
        assert!(next_y <= max_y + f64::EPSILON);
        scroll_y = next_y;
        ticks += 1;
        assert!(ticks < 5000, "autoscroll must converge to max_y");
    }
    assert!((scroll_y - max_y).abs() < f64::EPSILON);
    assert_eq!(advance_scroll_y(scroll_y, AUTOSCROLL_STEP_PX, max_y), None);

    while let Some(next_y) = advance_scroll_y(scroll_y, -AUTOSCROLL_STEP_PX, max_y) {
        assert!(next_y >= 0.0);
        scroll_y = next_y;
    }
    assert!(scroll_y.abs() < f64::EPSILON);
}

#[test]
fn contract_hit_block_and_offset_never_returns_usize_max() {
    let mut ast = DocumentAst::new("Hit Test", "fr");
    let text = "Bonjour le monde";
    let p_id = ast.push_paragraph(text, Visibility::All);
    let editor = EditorState::new(ast);
    let html = render_app_html(
        &editor,
        RenderParams {
            active_view: ViewMode::Document,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: false,
            inspector_open: false,
            focused_inspector: None,
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );
    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            font_ctx: Some(parley::FontContext::new()),
            ua_stylesheets: vec![
                UserAgentStylesheet::default_sheet(),
                UserAgentStylesheet::parse(TOKENS_CSS),
                parse_document_stylesheet(),
            ],
            html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
            ..Default::default()
        },
    );
    doc.viewport_mut().window_size = (1120, 760);
    doc.resolve(0.0);

    let p_selector = format!("#odv-{}", p_id.0);
    let p_nid = doc
        .query_selector(&p_selector)
        .unwrap()
        .expect("paragraph must exist");
    let p_layout = doc.get_node(p_nid).unwrap().final_layout();
    let p_y = p_layout.location.y + p_layout.size.height * 0.5;
    let p_x_mid = p_layout.location.x + 60.0;

    if let Some((hit_id, off)) = resolve_hit_block_and_offset(&doc, &editor, p_x_mid, p_y) {
        assert_eq!(hit_id, p_id);
        assert!(off <= text.len(), "offset {off} must be <= {}", text.len());
    }

    // Click in left margin / padding inside or just before the paragraph: must never be usize::MAX
    if let Some((hit_id, off)) =
        resolve_hit_block_and_offset(&doc, &editor, p_layout.location.x + 2.0, p_y)
    {
        assert_eq!(hit_id, p_id);
        assert_ne!(off, usize::MAX);
        assert!(off <= text.len());
    }

    // Click in outer page margin (outside any block): must return None
    assert_eq!(resolve_hit_block_and_offset(&doc, &editor, 4.0, p_y), None);
}

#[test]
fn contract_load_document_uses_active_locale_and_preserves_source_lang() {
    use odv_core::i18n::current_locale;
    use std::collections::BTreeMap;

    let saved_locale = current_locale();
    let pid = std::process::id();
    let mm_path = std::env::temp_dir().join(format!("odv_i18n_test_{pid}.mm"));
    let odt_path = std::env::temp_dir().join(format!("odv_i18n_test_{pid}.odt"));

    std::fs::write(&mm_path, "<map><node TEXT=\"Root\"/></map>").expect("write temp mm");

    set_locale(Locale::En);
    let (mm_en, view_en) = load_document_from_path(&mm_path).expect("load mm en");
    assert_eq!(view_en, ViewMode::MindMap);
    assert_eq!(mm_en.language, "en");

    set_locale(Locale::Fr);
    let (mm_fr, view_fr) = load_document_from_path(&mm_path).expect("load mm fr");
    assert_eq!(view_fr, ViewMode::MindMap);
    assert_eq!(mm_fr.language, "fr");

    let odt_bytes =
        odv_core::odt::export_odt_bytes(&DocumentAst::new("Doc", "de"), &BTreeMap::new())
            .expect("export odt");
    std::fs::write(&odt_path, odt_bytes).expect("write temp odt");

    let (odt_doc, odt_view) = load_document_from_path(&odt_path).expect("load odt");
    assert_eq!(odt_view, ViewMode::Document);
    assert_eq!(odt_doc.language, "de");

    let _ = std::fs::remove_file(&mm_path);
    let _ = std::fs::remove_file(&odt_path);
    set_locale(saved_locale);
}

#[test]
fn contract_document_path_resolution_avoids_silent_root_default() {
    assert_eq!(resolve_document_path(None), None);
    assert_eq!(
        resolve_document_path(Some("notes.odv")),
        Some(PathBuf::from("notes.odv"))
    );
    assert_eq!(
        resolve_document_path(Some("carte.xmind")),
        Some(PathBuf::from("carte.odv"))
    );
}

#[test]
fn contract_full_open_inspect_and_save_as_journey() {
    let mut src_doc = DocumentAst::new("Source Doc", "fr");
    let h1 = src_doc.push_heading(1, "Chapitre 1", None);
    let p1 = src_doc.push_paragraph("Donnée sensible à protéger", Visibility::All);
    let src_path = std::env::temp_dir().join(format!("odv_p6_src_{}.odv", std::process::id()));
    let dst_path = std::env::temp_dir().join(format!("odv_p6_dst_{}.odv", std::process::id()));
    OdvPackage::new(src_doc)
        .save_to_file(&src_path)
        .expect("write source odv");

    let (loaded_doc, view) = load_document_from_path(&src_path).expect("open source odv");
    assert_eq!(view, ViewMode::Document);
    let mut editor = EditorState::new(loaded_doc);

    // Edit author via chrome + inspector input translation
    assert!(matches!(
        translate_chrome_id("odv-insp-author"),
        Some(ChromeAction::App(AppAction::FocusInspectorField(
            InspectorField::DocAuthor
        )))
    ));
    let cmd_author = inspector_edit_to_command(
        InspectorField::DocAuthor,
        &editor.document().author,
        InspectorEditOp::InsertText("Ben".into()),
    )
    .unwrap();
    assert_eq!(editor.apply(cmd_author), CommandOutcome::Applied);

    // Edit Mind Map branch note on heading
    editor.focus_block(h1);
    let cmd_branch = inspector_edit_to_command(
        InspectorField::BranchNote,
        "",
        InspectorEditOp::InsertText("Idée centrale".into()),
    )
    .unwrap();
    assert_eq!(editor.apply(cmd_branch), CommandOutcome::Applied);

    // Edit presenter note + GDPR visibility on paragraph
    editor.focus_block(p1);
    let cmd_pnote = inspector_edit_to_command(
        InspectorField::PresenterNote,
        "",
        InspectorEditOp::InsertText("Ne pas lire à voix haute".into()),
    )
    .unwrap();
    assert_eq!(editor.apply(cmd_pnote), CommandOutcome::Applied);
    if let Some(ChromeAction::Core(cmd_vis)) = translate_chrome_id("odv-vis-only-print") {
        assert_eq!(editor.apply(cmd_vis), CommandOutcome::Applied);
    } else {
        panic!("expected SetActiveBlockVisibility");
    }

    // Save under chosen path
    editor.save_odv(&dst_path).expect("save under chosen path");
    assert!(!editor.is_dirty());

    let (reloaded, _) = load_document_from_path(&dst_path).expect("reload saved odv");
    assert_eq!(reloaded.author, "Ben");
    assert_eq!(reloaded.blocks[0].note(), Some("Idée centrale"));
    assert_eq!(
        reloaded.presenter_note(p1),
        Some("Ne pas lire à voix haute")
    );
    assert_eq!(reloaded.blocks[1].visibility(), Visibility::OnlyPrint);

    let exported_html = export_standalone_html(&reloaded, ScreenRatio::Desktop16x9);
    assert!(!exported_html.contains("Donnée sensible à protéger"));

    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&dst_path);
}

#[test]
fn contract_zero_width_caret_preserves_parley_metrics_and_hit_offsets() {
    let mut ast = DocumentAst::new("Zero Width Caret", "fr");
    let text = "Anticonstitutionnellement, cette phrase longue vérifie que l'indicateur de caret ne décale aucune ligne ni aucun indice Parley.";
    let p_id = ast.push_paragraph(text, Visibility::All);
    let empty_id = ast.push_paragraph("", Visibility::All);

    let build_doc = |editor: &EditorState| {
        let html = render_app_html(
            editor,
            RenderParams {
                active_view: ViewMode::Document,
                active_slide: 0,
                screen_ratio: ScreenRatio::Desktop16x9,
                paper_format: PaperFormat::A4,
                show_presenter_notes: false,
                inspector_open: false,
                focused_inspector: None,
                inspector_row: 0,
                inspector_col: 0,
                confirm_banner: None,
                path_prompt: None,
                spreadsheet_airlock: None,
                status_message: None,
                document_path: None,
                document_page_window: None,
            },
        );
        let mut doc = HtmlDocument::from_html(
            &html,
            DocumentConfig {
                font_ctx: Some(parley::FontContext::new()),
                ua_stylesheets: vec![
                    UserAgentStylesheet::default_sheet(),
                    UserAgentStylesheet::parse(TOKENS_CSS),
                    parse_document_stylesheet(),
                ],
                ..Default::default()
            },
        );
        doc.viewport_mut().window_size = (1120, 760);
        doc.as_mut().set_base_url("file:///");
        doc.resolve(0.0);
        doc
    };

    let mut ed_no_caret = EditorState::new(ast.clone());
    ed_no_caret.focus_block(empty_id);
    let doc_no_caret = build_doc(&ed_no_caret);

    let mut ed_with_caret = EditorState::new(ast);
    ed_with_caret.set_cursor_at(p_id, 10, false);
    let doc_with_caret = build_doc(&ed_with_caret);

    let sel = format!("#odv-{}", p_id.0);
    let nid_no = doc_no_caret.query_selector(&sel).unwrap().unwrap();
    let nid_yes = doc_with_caret.query_selector(&sel).unwrap().unwrap();

    let layout_no = doc_no_caret.get_node(nid_no).unwrap().final_layout();
    let layout_yes = doc_with_caret.get_node(nid_yes).unwrap().final_layout();
    assert_eq!(layout_no.size, layout_yes.size);

    let lines_no = doc_no_caret
        .get_node(nid_no)
        .unwrap()
        .element_data()
        .unwrap()
        .inline_layout_data
        .as_ref()
        .unwrap()
        .layout
        .len();
    let lines_yes = doc_with_caret
        .get_node(nid_yes)
        .unwrap()
        .element_data()
        .unwrap()
        .inline_layout_data
        .as_ref()
        .unwrap()
        .layout
        .len();
    assert_eq!(lines_no, lines_yes);

    let abs_origin = |doc: &blitz_dom::BaseDocument, nid: blitz_dom::NodeId| -> (f32, f32) {
        let mut x = 0.0;
        let mut y = 0.0;
        let mut cur = Some(nid);
        while let Some(id) = cur {
            if let Some(n) = doc.get_node(id) {
                let loc = n.final_layout().location;
                x += loc.x;
                y += loc.y;
                cur = n.parent;
            } else {
                break;
            }
        }
        (x, y)
    };

    // Hit-test offsets after the caret (x=220) must match with and without caret (no saturating_sub(1) shift).
    let (abs_x, abs_y) = abs_origin(&doc_no_caret, nid_no);
    let probe_x = abs_x + 220.0;
    let probe_y = abs_y + 8.0;
    let hit_no = resolve_hit_block_and_offset(&doc_no_caret, &ed_no_caret, probe_x, probe_y);
    let hit_yes = resolve_hit_block_and_offset(&doc_with_caret, &ed_with_caret, probe_x, probe_y);
    assert_eq!(hit_no, hit_yes);
    assert!(hit_yes.is_some_and(|(bid, off)| bid == p_id && off > 10));

    // Empty paragraph with caret keeps non-zero height and resolves to offset 0.
    let empty_sel = format!("#odv-{}", empty_id.0);
    let empty_nid = doc_no_caret.query_selector(&empty_sel).unwrap().unwrap();
    let empty_layout = doc_no_caret.get_node(empty_nid).unwrap().final_layout();
    assert!(empty_layout.size.height > 10.0);
    let (empty_x, empty_y) = abs_origin(&doc_no_caret, empty_nid);
    assert_eq!(
        resolve_hit_block_and_offset(&doc_no_caret, &ed_no_caret, empty_x + 12.0, empty_y + 6.0,),
        Some((empty_id, 0))
    );
}

#[test]
fn contract_targeted_dom_mutation_then_hit_never_panics() {
    let mut ast = DocumentAst::new("Targeted DOM", "fr");
    let p1 = ast.push_paragraph("Premier paragraphe", Visibility::All);
    let p2 = ast.push_paragraph("Deuxième paragraphe", Visibility::All);
    let mut editor = EditorState::new(ast);
    editor.focus_block(p1);

    let html = render_app_html(
        &editor,
        RenderParams {
            active_view: ViewMode::Document,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: false,
            inspector_open: false,
            focused_inspector: None,
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );
    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            font_ctx: Some(parley::FontContext::new()),
            ua_stylesheets: vec![
                UserAgentStylesheet::default_sheet(),
                UserAgentStylesheet::parse(TOKENS_CSS),
                parse_document_stylesheet(),
            ],
            html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
            ..Default::default()
        },
    );
    doc.viewport_mut().window_size = (1120, 760);
    doc.as_mut().set_base_url("file:///");
    doc.resolve(0.0);

    editor.apply(Command::InsertText {
        text: " enrichi".into(),
    });
    assert!(apply_targeted_block_sync(
        &mut doc,
        &editor,
        ViewMode::Document,
        &[p1]
    ));
    let p1_nid = doc
        .query_selector(&format!("#odv-{}", p1.0))
        .unwrap()
        .unwrap();
    assert!(
        doc.get_node(p1_nid)
            .unwrap()
            .text_content()
            .contains("Premier paragraphe enrichi")
    );

    editor.apply(Command::SetCursorAt {
        block_id: p2,
        offset: 4,
        extend_selection: false,
    });
    assert!(apply_targeted_block_sync(
        &mut doc,
        &editor,
        ViewMode::Document,
        &[p1, p2]
    ));

    let p2_nid = doc
        .query_selector(&format!("#odv-{}", p2.0))
        .unwrap()
        .unwrap();
    let (mut p2_x, mut p2_y) = (0.0f32, 0.0f32);
    let mut cur = Some(p2_nid);
    while let Some(id) = cur {
        if let Some(n) = doc.get_node(id) {
            let loc = n.final_layout().location;
            p2_x += loc.x;
            p2_y += loc.y;
            cur = n.parent;
        } else {
            break;
        }
    }
    let hit = resolve_hit_block_and_offset(&doc, &editor, p2_x + 40.0, p2_y + 8.0);
    assert!(
        hit.is_some_and(|(bid, off)| bid == p2 && off > 0),
        "expected hit on p2 ({p2:?}) with off > 0 at ({}, {}), got {hit:?}, doc.hit={:?}",
        p2_x + 40.0,
        p2_y + 8.0,
        doc.hit(p2_x + 40.0, p2_y + 8.0)
    );
}

#[test]
fn contract_document_page_virtualization_window_and_spacers() {
    let mut ast = DocumentAst::new("Virtualization", "fr");
    for s in 1..=160 {
        ast.push_heading(1, format!("Section {s}"), None);
        for p in 1..=5 {
            ast.push_paragraph(
                format!(
                    "Paragraphe {s}.{p} : ce bloc de texte réaliste simule un document \
                     long de cinquante pages avec plusieurs lignes par paragraphe afin de \
                     mesurer précisément le fenêtrage et les spacers dans Blitz."
                ),
                Visibility::All,
            );
        }
    }
    let pages = paginate_document(&ast, PaperFormat::A4);
    let total = pages.len();
    assert!(total >= 50);

    let editor = EditorState::new(ast);
    let win_start = compute_page_window(0.0, 760.0, total, PaperFormat::A4, None).unwrap();
    assert_eq!(win_start.0, 0);
    assert!(win_start.1 <= 7);

    let (html_top, meta_top) =
        editor.render_document_inner_html_windowed(PaperFormat::A4, "Doc", "F2", Some(win_start));
    assert_eq!(meta_top.start_page, 0);
    assert!(!html_top.contains("data-spacer=\"top\""));
    assert!(html_top.contains("data-spacer=\"bottom\""));
    assert!(html_top.matches("<section class=\"paper-sheet").count() <= 7);

    let mid_scroll = 25.0 * (paper_page_step_pt(PaperFormat::A4) as f64) * 96.0 / 72.0;
    let win_mid = compute_page_window(mid_scroll, 760.0, total, PaperFormat::A4, None).unwrap();
    assert!(win_mid.0 > 15 && win_mid.1 < total);
    let (html_mid, _) =
        editor.render_document_inner_html_windowed(PaperFormat::A4, "Doc", "F2", Some(win_mid));
    assert!(html_mid.contains("data-spacer=\"top\""));
    assert!(html_mid.contains("data-spacer=\"bottom\""));
    assert!(html_mid.matches("<section class=\"paper-sheet").count() <= 7);

    assert!(!page_window_needs_refresh(
        win_mid,
        mid_scroll,
        760.0,
        total,
        PaperFormat::A4
    ));
    let far_scroll = 40.0 * (paper_page_step_pt(PaperFormat::A4) as f64) * 96.0 / 72.0;
    assert!(page_window_needs_refresh(
        win_mid,
        far_scroll,
        760.0,
        total,
        PaperFormat::A4
    ));
}

#[test]
fn benchmark_sync_dom_50_pages_autoscroll_ticks() {
    use std::time::Instant;

    let tokens = UserAgentStylesheet::parse(TOKENS_CSS);
    let doc_css = parse_document_stylesheet();
    let font_ctx = parley::FontContext::new();

    for (target_label, sections, min_pages) in [("5p", 12, 5), ("20p", 50, 20), ("50p", 130, 50)] {
        let mut ast = DocumentAst::new(format!("Benchmark {target_label}"), "fr");
        let mut first_para_id = None;
        for section in 1..=sections {
            ast.push_heading(1, format!("Chapitre {section} — Synthèse"), None);
            for p in 1..=5 {
                let id = ast.push_paragraph(
                    format!(
                        "Paragraphe {section}.{p} : ce bloc de texte réaliste simule un document \
                         long avec plusieurs lignes par paragraphe afin de mesurer précisément \
                         le coût de reconstruction DOM, fenêtrage et mutation ciblée dans Blitz."
                    ),
                    Visibility::All,
                );
                if first_para_id.is_none() {
                    first_para_id = Some(id);
                }
            }
        }
        let page_count = paginate_document(&ast, PaperFormat::A4).len();
        assert!(
            page_count >= min_pages,
            "expected at least {min_pages} A4 pages for {target_label}, got {page_count}"
        );

        let mut editor = EditorState::new(ast);
        if let Some(pid) = first_para_id {
            editor.focus_block(pid);
        }

        // 1. Full sync_dom baseline (non-windowed)
        let mut full_render_ms = Vec::with_capacity(2);
        let mut full_parse_ms = Vec::with_capacity(2);
        let mut full_resolve_ms = Vec::with_capacity(2);
        let mut full_total_ms = Vec::with_capacity(2);
        for tick in 0..2 {
            let t0 = Instant::now();
            let html = render_app_html(
                &editor,
                RenderParams {
                    active_view: ViewMode::Document,
                    active_slide: 0,
                    screen_ratio: ScreenRatio::Desktop16x9,
                    paper_format: PaperFormat::A4,
                    show_presenter_notes: false,
                    inspector_open: false,
                    focused_inspector: None,
                    inspector_row: 0,
                    inspector_col: 0,
                    confirm_banner: None,
                    path_prompt: None,
                    spreadsheet_airlock: None,
                    status_message: None,
                    document_path: None,
                    document_page_window: None,
                },
            );
            let t_render = t0.elapsed().as_secs_f64() * 1000.0;
            let t1 = Instant::now();
            let mut doc = HtmlDocument::from_html(
                &html,
                DocumentConfig {
                    font_ctx: Some(font_ctx.clone()),
                    ua_stylesheets: vec![
                        UserAgentStylesheet::default_sheet(),
                        tokens.clone(),
                        doc_css.clone(),
                    ],
                    ..Default::default()
                },
            );
            let t_parse = t1.elapsed().as_secs_f64() * 1000.0;
            let t2 = Instant::now();
            doc.as_mut().set_base_url("file:///");
            doc.as_mut().resolve(0.0);
            doc.as_mut().set_viewport_scroll(blitz_dom::Point {
                x: 0.0,
                y: (tick as f64) * 240.0,
            });
            let t_resolve = t2.elapsed().as_secs_f64() * 1000.0;
            full_render_ms.push(t_render);
            full_parse_ms.push(t_parse);
            full_resolve_ms.push(t_resolve);
            full_total_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }

        // 2. Windowed sync_dom (cold path)
        let win = compute_page_window(0.0, 760.0, page_count, PaperFormat::A4, None);
        let t_w0 = Instant::now();
        let w_html = render_app_html(
            &editor,
            RenderParams {
                active_view: ViewMode::Document,
                active_slide: 0,
                screen_ratio: ScreenRatio::Desktop16x9,
                paper_format: PaperFormat::A4,
                show_presenter_notes: false,
                inspector_open: false,
                focused_inspector: None,
                inspector_row: 0,
                inspector_col: 0,
                confirm_banner: None,
                path_prompt: None,
                spreadsheet_airlock: None,
                status_message: None,
                document_path: None,
                document_page_window: win,
            },
        );
        let mut w_doc = HtmlDocument::from_html(
            &w_html,
            DocumentConfig {
                font_ctx: Some(font_ctx.clone()),
                ua_stylesheets: vec![
                    UserAgentStylesheet::default_sheet(),
                    tokens.clone(),
                    doc_css.clone(),
                ],
                html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
                ..Default::default()
            },
        );
        w_doc.as_mut().set_base_url("file:///");
        w_doc.as_mut().resolve(0.0);
        let windowed_ms = t_w0.elapsed().as_secs_f64() * 1000.0;

        // 3. Targeted block DOM mutation (hot path during typing)
        let mut targeted_ms = Vec::with_capacity(5);
        if let Some(pid) = first_para_id {
            for ch in ["a", "b", "c", "d", "e"] {
                editor.apply(Command::InsertText { text: ch.into() });
                let t_hot = Instant::now();
                let ok = apply_targeted_block_sync(&mut w_doc, &editor, ViewMode::Document, &[pid]);
                assert!(ok, "targeted sync must succeed for {target_label}");
                targeted_ms.push(t_hot.elapsed().as_secs_f64() * 1000.0);
            }
        }

        let full_avg = full_total_ms.iter().sum::<f64>() / full_total_ms.len() as f64;
        let render_avg = full_render_ms.iter().sum::<f64>() / full_render_ms.len() as f64;
        let parse_avg = full_parse_ms.iter().sum::<f64>() / full_parse_ms.len() as f64;
        let resolve_avg = full_resolve_ms.iter().sum::<f64>() / full_resolve_ms.len() as f64;
        let targeted_avg = targeted_ms.iter().sum::<f64>() / targeted_ms.len() as f64;
        eprintln!(
            "[PERF {target_label}] pages={page_count}, full={full_avg:.2} ms \
             (render={render_avg:.2}, from_html={parse_avg:.2}, resolve={resolve_avg:.2}), \
             windowed={windowed_ms:.2} ms, targeted_typing={targeted_avg:.2} ms"
        );
        if target_label == "50p" {
            assert!(
                windowed_ms < full_avg * 0.5,
                "expected windowed ({windowed_ms:.2} ms) < 50% of full ({full_avg:.2} ms)"
            );
            assert!(
                targeted_avg < full_avg * 0.2,
                "expected targeted ({targeted_avg:.2} ms) < 20% of full ({full_avg:.2} ms)"
            );
        }
    }
}

#[test]
fn contract_four_view_cycle_and_epub_reader_layout() {
    assert_eq!(next_view_mode(ViewMode::Document), ViewMode::MindMap);
    assert_eq!(next_view_mode(ViewMode::MindMap), ViewMode::Presentation);
    assert_eq!(next_view_mode(ViewMode::Presentation), ViewMode::Epub);
    assert_eq!(next_view_mode(ViewMode::Epub), ViewMode::Document);

    let mut ast = DocumentAst::new("Livre Test", "fr");
    ast.push_heading(1, "Chapitre 1", None);
    ast.push_paragraph("Contenu public du livre.", Visibility::All);
    ast.push_paragraph("ADRESSE_CONFIDENTIELLE_PRINT", Visibility::OnlyPrint);
    let editor = EditorState::new(ast);

    let html = render_app_html(
        &editor,
        RenderParams {
            active_view: ViewMode::Epub,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: false,
            inspector_open: true,
            focused_inspector: None,
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );
    assert!(html.contains("id=\"odv-btn-view-epub\" class=\"odv-tb-btn odv-tb-active\""));
    assert!(html.contains("<section class=\"epub-reader\">"));
    assert!(html.contains("Chapitre 1"));
    assert!(html.contains("Contenu public du livre."));
    assert!(!html.contains("ADRESSE_CONFIDENTIELLE_PRINT"));

    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            ua_stylesheets: vec![
                UserAgentStylesheet::default_sheet(),
                UserAgentStylesheet::parse(EPUB_CSS),
                UserAgentStylesheet::parse(TOKENS_CSS),
            ],
            ..Default::default()
        },
    );
    doc.viewport_mut().window_size = (1120, 760);
    doc.resolve(0.0);
    let tb_id = doc
        .query_selector("#odv-fixed-toolbar")
        .unwrap()
        .expect("fixed toolbar must exist in ePub view");
    let tb_loc = doc.get_node(tb_id).unwrap().final_layout().location;
    assert!(
        tb_loc.y.abs() < 2.0,
        "fixed toolbar must stay at y=0 in ePub view, got {tb_loc:?}"
    );
}

#[test]
fn contract_odt_export_button_and_atomic_roundtrip() {
    let mut ast = DocumentAst::new("Export ODT UI", "fr");
    ast.push_heading(1, "Section ODT", None);
    ast.push_paragraph("Texte exporté vers ODT.", Visibility::All);
    let editor = EditorState::new(ast);

    let html = render_app_html(
        &editor,
        RenderParams {
            active_view: ViewMode::Document,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: false,
            inspector_open: false,
            focused_inspector: None,
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );
    assert!(html.contains("id=\"odv-btn-export-odt\""));

    let odt_bytes =
        export_odt_bytes(editor.document(), &BTreeMap::new()).expect("export_odt_bytes");
    let tmp_dir = std::env::temp_dir().join(format!("odv_ui_odt_{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let odt_path = tmp_dir.join("test_export.odt");
    write_bytes_atomic(&odt_path, &odt_bytes).expect("atomic write odt");
    let (reimported, view) = load_document_from_path(&odt_path).expect("reimport odt");
    assert_eq!(view, ViewMode::Document);
    assert!(!reimported.blocks.is_empty());
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn contract_presentation_inplace_editing_and_hit_test() {
    let mut ast = DocumentAst::new("Keynote", "fr");
    let h1_id = ast.push_heading(1, "Titre diapo", None);
    let sub_id = ast.push_heading(3, "Sous-point", None);
    let list_id = ast.push_list(
        false,
        vec!["Premier point".into(), "Second point".into()],
        Visibility::All,
    );
    let bq_id = ast.alloc_id();
    ast.blocks.push(BlockNode::Blockquote {
        id: bq_id,
        children: vec![InlineNode::Text {
            text: "Citation diapo".into(),
        }],
        visibility: Visibility::All,
    });
    let slide_only_id = ast.push_paragraph("Note écran seule", Visibility::OnlySlide);

    let mut editor = EditorState::new(ast);
    editor.set_view_mode(ViewMode::Presentation);

    let html = render_app_html(
        &editor,
        RenderParams {
            active_view: ViewMode::Presentation,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: false,
            inspector_open: false,
            focused_inspector: None,
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );
    for id in [h1_id, sub_id, list_id, bq_id, slide_only_id] {
        assert!(
            html.contains(&format!("id=\"odv-{}\"", id.0)),
            "presentation HTML must expose id=\"odv-{}\"",
            id.0
        );
    }
    assert!(html.contains("data-item-offset="));

    let mut doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            font_ctx: Some(parley::FontContext::new()),
            ua_stylesheets: vec![
                UserAgentStylesheet::default_sheet(),
                UserAgentStylesheet::parse(TOKENS_CSS),
                UserAgentStylesheet::parse(PRESENTATION_CSS),
            ],
            ..Default::default()
        },
    );
    doc.viewport_mut().window_size = (1120, 760);
    doc.resolve(0.0);

    let list_el = doc
        .query_selector(&format!("#odv-{}", list_id.0))
        .unwrap()
        .expect("list element must exist on slide");
    let mut abs_x = 0.0_f32;
    let mut abs_y = 0.0_f32;
    let mut cur = Some(list_el);
    while let Some(nid) = cur {
        if let Some(n) = doc.get_node(nid) {
            let loc = n.final_layout().location;
            abs_x += loc.x;
            abs_y += loc.y;
            cur = n.parent;
        } else {
            break;
        }
    }
    let hit_res = resolve_hit_block_and_offset(&doc, &editor, abs_x + 36.0, abs_y + 10.0);
    assert_eq!(
        hit_res.map(|(bid, _)| bid),
        Some(list_id),
        "clicking list on slide must resolve to list block id"
    );

    editor.apply(Command::SetCursorAt {
        block_id: slide_only_id,
        offset: 0,
        extend_selection: false,
    });
    assert_eq!(
        editor.apply(Command::InsertTextWithTypo {
            text: "Edit ".into(),
        }),
        CommandOutcome::Applied
    );
    let updated_html =
        editor.render_presentation_inner_html(0, ScreenRatio::Desktop16x9, false, "Screen", "");
    assert!(updated_html.contains("Edit <span class=\"odv-caret\"></span>Note écran seule"));
    assert!(updated_html.contains("odv-caret"));
}

#[test]
fn contract_no_unsupported_pptx_promised_in_ui() {
    let ast = DocumentAst::new("Contrat", "fr");
    let editor = EditorState::new(ast);
    for view in [
        ViewMode::Document,
        ViewMode::MindMap,
        ViewMode::Presentation,
        ViewMode::Epub,
    ] {
        let html = render_app_html(
            &editor,
            RenderParams {
                active_view: view,
                active_slide: 0,
                screen_ratio: ScreenRatio::Desktop16x9,
                paper_format: PaperFormat::A4,
                show_presenter_notes: true,
                inspector_open: true,
                focused_inspector: None,
                inspector_row: 0,
                inspector_col: 0,
                confirm_banner: None,
                path_prompt: None,
                spreadsheet_airlock: None,
                status_message: None,
                document_path: None,
                document_page_window: None,
            },
        );
        let lower = html.to_ascii_lowercase();
        assert!(!lower.contains("pptx"));
        assert!(!lower.contains("powerpoint"));
    }
    let open_req = DialogRequest {
        kind: DialogKind::OpenDocument,
        title: "Open".into(),
        default_name: String::new(),
        initial_dir: None,
    };
    let z = crate::dialogs::build_zenity_args(&open_req)
        .join(" ")
        .to_ascii_lowercase();
    let k = crate::dialogs::build_kdialog_args(&open_req)
        .join(" ")
        .to_ascii_lowercase();
    assert!(!z.contains("pptx"));
    assert!(!k.contains("pptx"));
    let fr_po = include_str!("../../../../locales/fr.po").to_ascii_lowercase();
    assert!(!fr_po.contains("pptx"));
    assert!(!fr_po.contains("powerpoint"));
}

#[test]
fn contract_ui_rich_blocks_media_net_provider_and_inspector() {
    let mut doc = DocumentAst::new("Rich UI", "fr");
    doc.push_heading(1, "Section", None);
    let mut editor = EditorState::new(doc);

    // Attach a generated PNG image and insert Media block
    let img = odv_core::media::encode_rgba8_to_avif_and_png(
        2,
        2,
        &[
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ],
        75,
        10,
    )
    .expect("encode");
    let media_id = editor.next_media_id("diagram");
    editor
        .attach_media_bytes(&media_id, &img.png_bytes)
        .expect("attach");
    assert_eq!(
        editor.apply(Command::InsertMedia {
            media_id: media_id.clone(),
            alt: "Diagram".into(),
            paper_url: Some("https://example.org/fig1".into()),
        }),
        CommandOutcome::Applied
    );

    let store = Arc::new(RwLock::new(editor.medias().clone()));
    let provider = OdvMediaNetProvider { medias: store };
    let resolved = provider
        .resolve_bytes("/medias/diagram.avif")
        .expect("net provider must resolve png fallback");
    assert!(is_valid_png(&resolved));

    // Also test Table + StructuredList + Calc insertion & inspector rendering
    assert_eq!(
        editor.apply(Command::InsertDefaultTable {
            title: "KPIs".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::InsertDefaultStructuredList {
            title: "Contacts".into()
        }),
        CommandOutcome::Applied
    );
    assert_eq!(
        editor.apply(Command::InsertDefaultCalc {
            title: "Forecast".into()
        }),
        CommandOutcome::Applied
    );

    let html = render_app_html(
        &editor,
        RenderParams {
            active_view: ViewMode::Document,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: false,
            inspector_open: true,
            focused_inspector: Some(InspectorField::CalcFormula),
            inspector_row: 2,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: None,
            document_page_window: None,
        },
    );
    assert!(html.contains("odv-btn-insert-media"));
    assert!(html.contains("odv-btn-insert-table"));
    assert!(html.contains("odv-btn-insert-list"));
    assert!(html.contains("odv-btn-insert-calc"));
    assert!(html.contains("medias/diagram.avif"));
    assert!(html.contains("odv-insp-calc-formula"));
    assert!(html.contains("Revenue - Cost"));
}
