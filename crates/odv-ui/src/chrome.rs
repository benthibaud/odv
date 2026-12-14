use crate::input::InspectorField;
use odv_core::ast::{BlockNode, ListReveal, SlideTransition, ViewMode, Visibility, escape_html};
use odv_core::document_view::PaperFormat;
use odv_core::editor::EditorState;
use odv_core::i18n::{Locale, current_locale, tr};
use odv_core::model::calc::{CalcModel, Coord};
use odv_core::model::lists::ColumnType;
use odv_core::presentation::ScreenRatio;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmBannerKind {
    Quit,
    Open,
}

#[derive(Debug, Clone)]
pub struct PathPromptView<'a> {
    pub title: &'a str,
    pub value: &'a str,
}

#[derive(Debug, Clone)]
pub struct AirlockRowView {
    pub index: usize,
    pub selected: bool,
    pub name: String,
    pub range_label: String,
    pub dims_label: String,
    pub dest_label: String,
}

#[derive(Debug, Clone)]
pub struct SpreadsheetAirlockView<'a> {
    pub file_name: &'a str,
    pub rows: Vec<AirlockRowView>,
}

pub struct RenderParams<'a> {
    pub active_view: ViewMode,
    pub active_slide: usize,
    pub screen_ratio: ScreenRatio,
    pub paper_format: PaperFormat,
    pub show_presenter_notes: bool,
    pub inspector_open: bool,
    pub focused_inspector: Option<InspectorField>,
    pub inspector_row: usize,
    pub inspector_col: usize,
    pub confirm_banner: Option<ConfirmBannerKind>,
    pub path_prompt: Option<PathPromptView<'a>>,
    pub spreadsheet_airlock: Option<SpreadsheetAirlockView<'a>>,
    pub status_message: Option<&'a str>,
    pub document_path: Option<&'a Path>,
    pub document_page_window: Option<(usize, usize)>,
}

pub fn html_lang_code() -> &'static str {
    match current_locale() {
        Locale::Fr => "fr",
        Locale::En => "en",
    }
}

pub fn view_label_for(view: ViewMode) -> String {
    match view {
        ViewMode::Document => tr("Document View"),
        ViewMode::MindMap => tr("Mind Map (h1-h5)"),
        ViewMode::Presentation => tr("Screen View"),
        ViewMode::Epub => tr("ePub View"),
        _ => tr("Document View"),
    }
}

pub fn toolbar_hint_for(view: ViewMode) -> String {
    match view {
        ViewMode::Presentation => tr(
            "F2: view | PgUp/PgDn: slide | F5: 16:9/Mobile | F6: notes | F7: spell | Ctrl+S: save | Ctrl+E: HTML | Ctrl+P: PDF",
        ),
        ViewMode::Document => tr(
            "F2: view | F5: A4/Letter | F7: spell | Ctrl+S: save | Ctrl+Enter: page break | Ctrl+P: PDF | Ctrl+B/I | Ctrl+Z/Y | Ctrl+C/V",
        ),
        ViewMode::Epub => tr("F2: view | Ctrl+Shift+E: ePub | Ctrl+S: save | F8: inspector"),
        _ => tr(
            "F2: view | Tab/Enter/F4: mind map | F7: spell | Ctrl+S: save | Shift+Left/Right: select | Ctrl+B/I | Ctrl+Z/Y | Ctrl+C/V",
        ),
    }
}

pub fn window_title_for(editor: &EditorState, document_path: Option<&Path>) -> String {
    let base = tr("Open Document View");
    let file_label = document_path
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| tr("Untitled"));
    if editor.is_dirty() {
        format!("* {base} — {file_label}")
    } else {
        format!("{base} — {file_label}")
    }
}

fn render_fixed_toolbar(editor: &EditorState, params: &RenderParams<'_>) -> String {
    let doc_active = if params.active_view == ViewMode::Document {
        " odv-tb-active"
    } else {
        ""
    };
    let mm_active = if params.active_view == ViewMode::MindMap {
        " odv-tb-active"
    } else {
        ""
    };
    let slide_active = if params.active_view == ViewMode::Presentation {
        " odv-tb-active"
    } else {
        ""
    };
    let epub_active = if params.active_view == ViewMode::Epub {
        " odv-tb-active"
    } else {
        ""
    };
    let insp_active = if params.inspector_open {
        " odv-tb-active"
    } else {
        ""
    };
    let spell_active = if editor.is_spell_check_active() {
        " odv-tb-active"
    } else {
        ""
    };

    let format_btn = match params.active_view {
        ViewMode::Presentation => {
            let lbl = match params.screen_ratio {
                ScreenRatio::Desktop16x9 => "16:9",
                ScreenRatio::MobilePortrait => "9:16",
            };
            format!(
                "<button id=\"odv-btn-format\" class=\"odv-tb-btn\" type=\"button\">{lbl}</button>"
            )
        }
        ViewMode::Document => {
            let lbl = match params.paper_format {
                PaperFormat::A4 => "A4",
                PaperFormat::Letter => "Letter",
            };
            format!(
                "<button id=\"odv-btn-format\" class=\"odv-tb-btn\" type=\"button\">{lbl}</button>"
            )
        }
        _ => String::new(),
    };

    let notes_btn = if params.active_view == ViewMode::Presentation {
        let cls = if params.show_presenter_notes {
            " odv-tb-active"
        } else {
            ""
        };
        format!(
            "<button id=\"odv-btn-notes\" class=\"odv-tb-btn{cls}\" type=\"button\">{}</button>",
            escape_html(&tr("Notes"))
        )
    } else {
        String::new()
    };

    let file_label = params
        .document_path
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| tr("Untitled"));

    let dirty_badge = if editor.is_dirty() {
        format!(
            "<span class=\"odv-dirty-badge\">● {}</span>",
            escape_html(&tr("Unsaved"))
        )
    } else {
        String::new()
    };

    let status_badge = params
        .status_message
        .map(|msg| format!("<span class=\"odv-status-msg\">{}</span>", escape_html(msg)))
        .unwrap_or_default();

    format!(
        "<nav id=\"odv-fixed-toolbar\" class=\"odv-fixed-toolbar\" aria-label=\"{tb_label}\">\
<div class=\"odv-tb-group\">\
<button id=\"odv-btn-open\" class=\"odv-tb-btn\" type=\"button\">{open_lbl}</button>\
<button id=\"odv-btn-save\" class=\"odv-tb-btn\" type=\"button\">{save_lbl}</button>\
<button id=\"odv-btn-save-as\" class=\"odv-tb-btn\" type=\"button\">{save_as_lbl}</button>\
<button id=\"odv-btn-export-pdf\" class=\"odv-tb-btn\" type=\"button\">PDF</button>\
<button id=\"odv-btn-print\" class=\"odv-tb-btn\" type=\"button\">{print_lbl}</button>\
<button id=\"odv-btn-export-html\" class=\"odv-tb-btn\" type=\"button\">HTML</button>\
<button id=\"odv-btn-export-epub\" class=\"odv-tb-btn\" type=\"button\">ePub</button>\
<button id=\"odv-btn-export-odt\" class=\"odv-tb-btn\" type=\"button\">ODT</button>\
</div>\
<div class=\"odv-tb-group\">\
<button id=\"odv-btn-view-doc\" class=\"odv-tb-btn{doc_active}\" type=\"button\">{doc_lbl}</button>\
<button id=\"odv-btn-view-mm\" class=\"odv-tb-btn{mm_active}\" type=\"button\">{mm_lbl}</button>\
<button id=\"odv-btn-view-slide\" class=\"odv-tb-btn{slide_active}\" type=\"button\">{slide_lbl}</button>\
<button id=\"odv-btn-view-epub\" class=\"odv-tb-btn{epub_active}\" type=\"button\">{epub_lbl}</button>\
</div>\
<div class=\"odv-tb-group\">\
<button id=\"odv-btn-bold\" class=\"odv-tb-btn\" type=\"button\"><b>B</b></button>\
<button id=\"odv-btn-italic\" class=\"odv-tb-btn\" type=\"button\"><i>I</i></button>\
<button id=\"odv-btn-undo\" class=\"odv-tb-btn\" type=\"button\">↶</button>\
<button id=\"odv-btn-redo\" class=\"odv-tb-btn\" type=\"button\">↷</button>\
{format_btn}\
{notes_btn}\
<button id=\"odv-btn-spell\" class=\"odv-tb-btn{spell_active}\" type=\"button\">{spell_lbl}</button>\
</div>\
<div class=\"odv-tb-group\">\
<button id=\"odv-btn-insert-media\" class=\"odv-tb-btn\" type=\"button\">{ins_img_lbl}</button>\
<button id=\"odv-btn-insert-table\" class=\"odv-tb-btn\" type=\"button\">{ins_tbl_lbl}</button>\
<button id=\"odv-btn-insert-list\" class=\"odv-tb-btn\" type=\"button\">{ins_lst_lbl}</button>\
<button id=\"odv-btn-insert-calc\" class=\"odv-tb-btn\" type=\"button\">{ins_clc_lbl}</button>\
</div>\
<div class=\"odv-tb-spacer\"></div>\
<div class=\"odv-tb-group odv-tb-status\">\
<span class=\"odv-doc-name\">{file_name}</span>\
{dirty_badge}\
{status_badge}\
<button id=\"odv-btn-inspector\" class=\"odv-tb-btn{insp_active}\" type=\"button\">{insp_lbl}</button>\
</div>\
</nav>",
        tb_label = escape_html(&tr("Toolbar")),
        open_lbl = escape_html(&tr("Open")),
        save_lbl = escape_html(&tr("Save")),
        save_as_lbl = escape_html(&tr("Save As")),
        print_lbl = escape_html(&tr("Print")),
        doc_lbl = escape_html(&tr("Document")),
        mm_lbl = escape_html(&tr("Mind Map")),
        slide_lbl = escape_html(&tr("Screen")),
        epub_lbl = escape_html(&tr("eBook")),
        spell_lbl = escape_html(&tr("Spell")),
        ins_img_lbl = escape_html(&tr("+ Image")),
        ins_tbl_lbl = escape_html(&tr("+ Table")),
        ins_lst_lbl = escape_html(&tr("+ List")),
        ins_clc_lbl = escape_html(&tr("+ Calc")),
        file_name = escape_html(&file_label),
        insp_lbl = escape_html(&tr("Inspector")),
    )
}

fn render_field_box(
    id: &str,
    label: &str,
    value: &str,
    placeholder: &str,
    focused: bool,
) -> String {
    let focus_cls = if focused { " odv-insp-focused" } else { "" };
    let display = if value.is_empty() && !focused {
        format!(
            "<span class=\"odv-insp-placeholder\">{}</span>",
            escape_html(placeholder)
        )
    } else if focused {
        format!("{}<span class=\"odv-caret\"></span>", escape_html(value))
    } else {
        escape_html(value)
    };
    format!(
        "<div class=\"odv-insp-row\">\
<span class=\"odv-insp-label\">{lbl}</span>\
<button id=\"{id}\" class=\"odv-insp-input{focus_cls}\" type=\"button\">{display}</button>\
</div>",
        lbl = escape_html(label),
    )
}

fn render_inspector(editor: &EditorState, params: &RenderParams<'_>) -> String {
    if !params.inspector_open {
        return String::new();
    }

    let doc = editor.document();
    let active_block = editor
        .cursor()
        .and_then(|c| doc.blocks.iter().find(|b| b.id() == c.block_id));

    let title_box = render_field_box(
        "odv-insp-title",
        &tr("Title"),
        &doc.title,
        &tr("Document title"),
        params.focused_inspector == Some(InspectorField::DocTitle),
    );
    let author_box = render_field_box(
        "odv-insp-author",
        &tr("Author"),
        &doc.author,
        &tr("Author name"),
        params.focused_inspector == Some(InspectorField::DocAuthor),
    );
    let lang_box = render_field_box(
        "odv-insp-lang",
        &tr("Language"),
        &doc.language,
        "fr / en",
        params.focused_inspector == Some(InspectorField::DocLanguage),
    );

    let fr_cls = if doc.language.eq_ignore_ascii_case("fr") {
        " odv-chip-active"
    } else {
        ""
    };
    let en_cls = if doc.language.eq_ignore_ascii_case("en") {
        " odv-chip-active"
    } else {
        ""
    };

    let format_summary = match params.active_view {
        ViewMode::Presentation => match params.screen_ratio {
            ScreenRatio::Desktop16x9 => "16:9".to_string(),
            ScreenRatio::MobilePortrait => "9:16 Mobile".to_string(),
        },
        ViewMode::Epub => tr("ePub 3 (Reflowable)"),
        _ => match params.paper_format {
            PaperFormat::A4 => "A4 (210 × 297 mm)".to_string(),
            PaperFormat::Letter => "Letter (8.5 × 11 in)".to_string(),
        },
    };

    let presentation_section = if params.active_view == ViewMode::Presentation {
        let ratio_16_cls = if params.screen_ratio == ScreenRatio::Desktop16x9 {
            " odv-chip-active"
        } else {
            ""
        };
        let ratio_port_cls = if params.screen_ratio == ScreenRatio::MobilePortrait {
            " odv-chip-active"
        } else {
            ""
        };
        let trans_chips = SlideTransition::ALL
            .into_iter()
            .map(|t| {
                let id = match t {
                    SlideTransition::None => "odv-trans-none",
                    SlideTransition::Fade => "odv-trans-fade",
                    SlideTransition::PushLeft => "odv-trans-push-left",
                    SlideTransition::PushUp => "odv-trans-push-up",
                    SlideTransition::ZoomIn => "odv-trans-zoom-in",
                    SlideTransition::Uncover => "odv-trans-uncover",
                    SlideTransition::Wipe => "odv-trans-wipe",
                };
                let active = if doc.presentation.transition == t {
                    " odv-chip-active"
                } else {
                    ""
                };
                format!(
                    "<button id=\"{id}\" class=\"odv-chip{active}\" type=\"button\">{}</button>",
                    escape_html(&tr(t.label()))
                )
            })
            .collect::<Vec<_>>()
            .join("");
        let reveal_chips = ListReveal::ALL
            .into_iter()
            .map(|r| {
                let id = match r {
                    ListReveal::AllAtOnce => "odv-reveal-all",
                    ListReveal::FadeStep => "odv-reveal-fade-step",
                    ListReveal::SlideUpStep => "odv-reveal-slide-up",
                    ListReveal::HighlightStep => "odv-reveal-highlight",
                };
                let active = if doc.presentation.list_reveal == r {
                    " odv-chip-active"
                } else {
                    ""
                };
                format!(
                    "<button id=\"{id}\" class=\"odv-chip{active}\" type=\"button\">{}</button>",
                    escape_html(&tr(r.label()))
                )
            })
            .collect::<Vec<_>>()
            .join("");

        format!(
            "<section class=\"odv-insp-section\">\
<h3>{pres_title}</h3>\
<span class=\"odv-insp-label\">{ratio_lbl}</span>\
<div class=\"odv-chip-grid\">\
<button id=\"odv-ratio-16x9\" class=\"odv-chip{ratio_16_cls}\" type=\"button\">16:9</button>\
<button id=\"odv-ratio-portrait\" class=\"odv-chip{ratio_port_cls}\" type=\"button\">9:16 Mobile</button>\
</div>\
<span class=\"odv-insp-label\">{trans_lbl}</span>\
<div class=\"odv-chip-grid\">{trans_chips}</div>\
<span class=\"odv-insp-label\">{reveal_lbl}</span>\
<div class=\"odv-chip-grid\">{reveal_chips}</div>\
</section>",
            pres_title = escape_html(&tr("Presentation")),
            ratio_lbl = escape_html(&tr("Screen ratio")),
            trans_lbl = escape_html(&tr("Slide transition")),
            reveal_lbl = escape_html(&tr("List reveal")),
        )
    } else {
        String::new()
    };

    let block_section = if let Some(block) = active_block {
        let kind = tr(block.kind_label());
        let vis = block.visibility();
        let vis_buttons = [
            ("odv-vis-all", tr("All"), Visibility::All),
            (
                "odv-vis-only-print",
                tr("Print only"),
                Visibility::OnlyPrint,
            ),
            ("odv-vis-only-web", tr("Web only"), Visibility::OnlyWeb),
            ("odv-vis-only-epub", tr("ePub only"), Visibility::OnlyEpub),
            (
                "odv-vis-only-slide",
                tr("Screen only"),
                Visibility::OnlySlide,
            ),
            (
                "odv-vis-only-mindmap",
                tr("Mind Map only"),
                Visibility::OnlyMindMap,
            ),
        ]
        .into_iter()
        .map(|(id, label, target)| {
            let active = if vis == target {
                " odv-chip-active"
            } else {
                ""
            };
            format!(
                "<button id=\"{id}\" class=\"odv-chip{active}\" type=\"button\">{}</button>",
                escape_html(&label)
            )
        })
        .collect::<Vec<_>>()
        .join("");

        let gdpr_notice = if vis == Visibility::OnlyPrint {
            format!(
                "<p class=\"odv-insp-warning\">{}</p>",
                escape_html(&tr(
                    "GDPR: physically purged from HTML, ePub and Screen exports"
                ))
            )
        } else {
            String::new()
        };

        let branch_note_section = match block {
            BlockNode::Heading { note, .. } => render_field_box(
                "odv-insp-branch-note",
                &tr("Mind Map branch note"),
                note.as_deref().unwrap_or(""),
                &tr("Click to add a branch note"),
                params.focused_inspector == Some(InspectorField::BranchNote),
            ),
            _ => format!(
                "<p class=\"odv-insp-hint\">{}</p>",
                escape_html(&tr("Select a heading to edit its Mind Map branch note"))
            ),
        };

        let presenter_note = doc.presenter_note(block.id()).unwrap_or("");
        let presenter_box = render_field_box(
            "odv-insp-presenter-note",
            &tr("Comment / Presenter note"),
            presenter_note,
            &tr("Click to add a speaker cue"),
            params.focused_inspector == Some(InspectorField::PresenterNote),
        );
        let rich_section = render_rich_block_inspector(block, params);

        format!(
            "<section class=\"odv-insp-section\">\
<h3>{blk_title}</h3>\
<p class=\"odv-insp-kind\">{kind_lbl}: <strong>{kind}</strong></p>\
<span class=\"odv-insp-label\">{vis_lbl}</span>\
<div class=\"odv-chip-grid\">{vis_buttons}</div>\
{gdpr_notice}\
</section>\
{rich_section}\
<section class=\"odv-insp-section\">\
<h3>{mm_title}</h3>\
{branch_note_section}\
</section>\
<section class=\"odv-insp-section\">\
<h3>{notes_title}</h3>\
{presenter_box}\
<p class=\"odv-insp-hint\">{notes_hint}</p>\
</section>",
            blk_title = escape_html(&tr("Active Block & GDPR")),
            kind_lbl = escape_html(&tr("Block type")),
            kind = escape_html(&kind),
            vis_lbl = escape_html(&tr("Visibility scope")),
            mm_title = escape_html(&tr("Mind Map")),
            notes_title = escape_html(&tr("Presenter Notes")),
            notes_hint = escape_html(&tr("Speaker cue only — never printed or exported publicly")),
        )
    } else {
        format!(
            "<section class=\"odv-insp-section\"><p class=\"odv-insp-hint\">{}</p></section>",
            escape_html(&tr("No active block selected"))
        )
    };

    format!(
        "<aside id=\"odv-inspector\" class=\"odv-inspector\" aria-label=\"{insp_title}\">\
<div class=\"odv-insp-header\">\
<h2>{insp_title}</h2>\
<button id=\"odv-insp-close\" class=\"odv-tb-btn\" type=\"button\">×</button>\
</div>\
<section class=\"odv-insp-section\">\
<h3>{meta_title}</h3>\
{title_box}\
{author_box}\
{lang_box}\
<div class=\"odv-chip-grid\">\
<button id=\"odv-insp-lang-fr\" class=\"odv-chip{fr_cls}\" type=\"button\">FR</button>\
<button id=\"odv-insp-lang-en\" class=\"odv-chip{en_cls}\" type=\"button\">EN</button>\
</div>\
<p class=\"odv-insp-hint\">{fmt_lbl}: {fmt}</p>\
</section>\
{presentation_section}\
{block_section}\
</aside>",
        insp_title = escape_html(&tr("Inspector")),
        meta_title = escape_html(&tr("Document Metadata")),
        fmt_lbl = escape_html(&tr("Template")),
        fmt = escape_html(&format_summary),
    )
}

fn render_confirm_banner(kind: ConfirmBannerKind) -> String {
    let prompt = match kind {
        ConfirmBannerKind::Quit => tr("Unsaved changes. Save before quitting?"),
        ConfirmBannerKind::Open => tr("Unsaved changes. Save before opening another file?"),
    };
    format!(
        "<div class=\"odv-confirm-banner\" role=\"alertdialog\">\
<span>{}</span>\
<button id=\"odv-quit-save\" class=\"odv-confirm-btn odv-confirm-btn-primary\" type=\"button\">{}</button>\
<button id=\"odv-quit-discard\" class=\"odv-confirm-btn\" type=\"button\">{}</button>\
<button id=\"odv-quit-cancel\" class=\"odv-confirm-btn\" type=\"button\">{}</button>\
</div>\n",
        escape_html(&prompt),
        escape_html(&tr("Save & Continue (Ctrl+S)")),
        escape_html(&tr("Discard (Q)")),
        escape_html(&tr("Cancel (Esc)")),
    )
}

fn render_path_prompt(prompt: &PathPromptView<'_>) -> String {
    format!(
        "<div id=\"odv-path-prompt\" class=\"odv-path-prompt\" role=\"dialog\">\
<span class=\"odv-prompt-title\">{}</span>\
<span class=\"odv-prompt-input\">{}<span class=\"odv-caret\"></span></span>\
<button id=\"odv-prompt-confirm\" class=\"odv-confirm-btn odv-confirm-btn-primary\" type=\"button\">{}</button>\
<button id=\"odv-prompt-cancel\" class=\"odv-confirm-btn\" type=\"button\">{}</button>\
</div>\n",
        escape_html(prompt.title),
        escape_html(prompt.value),
        escape_html(&tr("Confirm (Enter)")),
        escape_html(&tr("Cancel (Esc)")),
    )
}

fn render_spreadsheet_airlock(airlock: &SpreadsheetAirlockView<'_>) -> String {
    let mut rows_html = String::new();
    for row in &airlock.rows {
        let check = if row.selected { "✓" } else { " " };
        let sel_cls = if row.selected { " odv-tb-active" } else { "" };
        rows_html.push_str(&format!(
            "<div class=\"odv-airlock-row\">\
<button id=\"odv-airlock-toggle-{idx}\" class=\"odv-tb-btn{sel_cls}\" type=\"button\">[{check}]</button>\
<span class=\"odv-airlock-name\">{name}</span>\
<span class=\"odv-airlock-meta\">{range} ({dims})</span>\
<button id=\"odv-airlock-dest-{idx}\" class=\"odv-tb-btn\" type=\"button\">{dest}</button>\
</div>\n",
            idx = row.index,
            name = escape_html(&row.name),
            range = escape_html(&row.range_label),
            dims = escape_html(&row.dims_label),
            dest = escape_html(&row.dest_label),
        ));
    }
    format!(
        "<section id=\"odv-spreadsheet-airlock\" class=\"odv-confirm-banner\" role=\"dialog\">\
<div class=\"odv-airlock-header\"><strong>{}</strong> — {}</div>\
<div class=\"odv-airlock-list\">{rows_html}</div>\
<div class=\"odv-airlock-actions\">\
<button id=\"odv-airlock-import\" class=\"odv-confirm-btn odv-confirm-btn-primary\" type=\"button\">{}</button>\
<button id=\"odv-airlock-cancel\" class=\"odv-confirm-btn\" type=\"button\">{}</button>\
</div>\
</section>\n",
        escape_html(&tr("Spreadsheet Import")),
        escape_html(airlock.file_name),
        escape_html(&tr("Import Selected")),
        escape_html(&tr("Cancel")),
    )
}

pub fn render_main_inner_html(editor: &EditorState, params: &RenderParams<'_>) -> String {
    let label = view_label_for(params.active_view);
    let hint = toolbar_hint_for(params.active_view);

    if params.active_view == ViewMode::Presentation {
        editor.render_presentation_inner_html(
            params.active_slide,
            params.screen_ratio,
            params.show_presenter_notes,
            &label,
            &hint,
        )
    } else if params.active_view == ViewMode::Document {
        editor
            .render_document_inner_html_windowed(
                params.paper_format,
                &label,
                &hint,
                params.document_page_window,
            )
            .0
    } else {
        editor.render_main_inner_html(params.active_view, &label, &hint)
    }
}

pub fn render_app_html(editor: &EditorState, params: RenderParams<'_>) -> String {
    let inner_html = render_main_inner_html(editor, &params);

    let toolbar = render_fixed_toolbar(editor, &params);
    let inspector = render_inspector(editor, &params);
    let banner = params
        .confirm_banner
        .map(render_confirm_banner)
        .unwrap_or_default();
    let prompt_html = params
        .path_prompt
        .as_ref()
        .map(render_path_prompt)
        .unwrap_or_default();
    let airlock_html = params
        .spreadsheet_airlock
        .as_ref()
        .map(render_spreadsheet_airlock)
        .unwrap_or_default();
    let main_cls = if params.inspector_open {
        " class=\"odv-with-inspector\""
    } else {
        ""
    };

    let lang = html_lang_code();
    format!(
        "<!DOCTYPE html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"></head>\
<body>{toolbar}{banner}{prompt_html}{airlock_html}{inspector}<main id=\"odv-main\"{main_cls}>{inner_html}</main></body></html>"
    )
}

fn column_type_label(col_type: &ColumnType) -> String {
    match col_type {
        ColumnType::Text => tr("Text"),
        ColumnType::Number => tr("Number"),
        ColumnType::Currency => tr("Currency"),
        ColumnType::Date => tr("Date"),
        ColumnType::Bool => tr("Bool"),
        ColumnType::Choice { .. } => tr("Choice"),
        ColumnType::Url => tr("URL"),
    }
}

fn calc_input_display(model: &CalcModel, metric_idx: usize, item_idx: usize) -> String {
    let Some(metric) = model.metrics.get(metric_idx) else {
        return String::new();
    };
    let coord = if let Some(dim_name) = metric.dimensions.first()
        && let Some(dim) = model.dimensions.iter().find(|d| &d.name == dim_name)
        && let Some(item_name) = dim.items.get(item_idx)
    {
        Coord::from_pairs(&[(dim_name.as_str(), item_name.as_str())])
    } else {
        Coord::default()
    };
    model
        .inputs
        .iter()
        .find(|entry| entry.metric == metric.name && entry.coord == coord.0)
        .map(|entry| entry.value.format_display(None, None))
        .unwrap_or_default()
}

fn render_axis_nav(
    row_label: &str,
    row: usize,
    row_len: usize,
    col_label: &str,
    col: usize,
    col_len: usize,
) -> String {
    let r_disp = if row_len == 0 {
        0
    } else {
        row.min(row_len - 1) + 1
    };
    let c_disp = if col_len == 0 {
        0
    } else {
        col.min(col_len - 1) + 1
    };
    format!(
        "<div class=\"odv-chip-grid\">\
<button id=\"odv-insp-row-prev\" class=\"odv-chip\" type=\"button\">◀</button>\
<span class=\"odv-insp-hint\">{row_lbl} {r_disp}/{row_len}</span>\
<button id=\"odv-insp-row-next\" class=\"odv-chip\" type=\"button\">▶</button>\
<button id=\"odv-insp-col-prev\" class=\"odv-chip\" type=\"button\">◀</button>\
<span class=\"odv-insp-hint\">{col_lbl} {c_disp}/{col_len}</span>\
<button id=\"odv-insp-col-next\" class=\"odv-chip\" type=\"button\">▶</button>\
</div>",
        row_lbl = escape_html(row_label),
        col_lbl = escape_html(col_label),
    )
}

fn render_rich_block_inspector(block: &BlockNode, params: &RenderParams<'_>) -> String {
    match block {
        BlockNode::Media {
            media_id,
            alt,
            paper_url,
            ..
        } => {
            let alt_box = render_field_box(
                "odv-insp-media-alt",
                &tr("Alt text"),
                alt,
                &tr("Image caption / alt text"),
                params.focused_inspector == Some(InspectorField::MediaAlt),
            );
            let url_box = render_field_box(
                "odv-insp-media-url",
                &tr("Paper URL (QR code)"),
                paper_url.as_deref().unwrap_or(""),
                "https://...",
                params.focused_inspector == Some(InspectorField::MediaPaperUrl),
            );
            format!(
                "<section class=\"odv-insp-section\">\
<h3>{title}</h3>\
<p class=\"odv-insp-hint\">{id_lbl}: <code>{mid}.avif</code></p>\
{alt_box}{url_box}\
</section>",
                title = escape_html(&tr("Media")),
                id_lbl = escape_html(&tr("Asset")),
                mid = escape_html(media_id),
            )
        }
        BlockNode::Table {
            title,
            headers,
            rows,
            ..
        } => {
            let row_idx = if rows.is_empty() {
                0
            } else {
                params.inspector_row.min(rows.len() - 1)
            };
            let col_count = headers.len().max(rows.first().map_or(0, Vec::len));
            let col_idx = if col_count == 0 {
                0
            } else {
                params.inspector_col.min(col_count - 1)
            };
            let title_box = render_field_box(
                "odv-insp-table-title",
                &tr("Title"),
                title.as_deref().unwrap_or(""),
                &tr("Table title"),
                params.focused_inspector == Some(InspectorField::TableTitle),
            );
            let hdr_val = headers.get(col_idx).map(String::as_str).unwrap_or("");
            let hdr_box = render_field_box(
                "odv-insp-table-header",
                &tr("Header"),
                hdr_val,
                &tr("Column header"),
                params.focused_inspector == Some(InspectorField::TableHeader),
            );
            let cell_val = rows
                .get(row_idx)
                .and_then(|r| r.get(col_idx))
                .map(String::as_str)
                .unwrap_or("");
            let cell_box = render_field_box(
                "odv-insp-table-cell",
                &tr("Cell"),
                cell_val,
                &tr("Cell value"),
                params.focused_inspector == Some(InspectorField::TableCell),
            );
            let nav = render_axis_nav(
                &tr("Row"),
                row_idx,
                rows.len(),
                &tr("Col"),
                col_idx,
                col_count,
            );
            format!(
                "<section class=\"odv-insp-section\">\
<h3>{sec_title}</h3>\
{title_box}\
<div class=\"odv-chip-grid\">\
<button id=\"odv-table-add-row\" class=\"odv-chip\" type=\"button\">{add_r}</button>\
<button id=\"odv-table-del-row\" class=\"odv-chip\" type=\"button\">{del_r}</button>\
<button id=\"odv-table-add-col\" class=\"odv-chip\" type=\"button\">{add_c}</button>\
<button id=\"odv-table-del-col\" class=\"odv-chip\" type=\"button\">{del_c}</button>\
</div>\
{nav}{hdr_box}{cell_box}\
</section>",
                sec_title = escape_html(&tr("Table")),
                add_r = escape_html(&tr("+ Row")),
                del_r = escape_html(&tr("- Row")),
                add_c = escape_html(&tr("+ Col")),
                del_c = escape_html(&tr("- Col")),
            )
        }
        BlockNode::StructuredList { list, .. } => {
            let row_idx = if list.records.is_empty() {
                0
            } else {
                params.inspector_row.min(list.records.len() - 1)
            };
            let col_idx = if list.columns.is_empty() {
                0
            } else {
                params.inspector_col.min(list.columns.len() - 1)
            };
            let title_box = render_field_box(
                "odv-insp-list-title",
                &tr("Title"),
                &list.title,
                &tr("List title"),
                params.focused_inspector == Some(InspectorField::ListTitle),
            );
            let col_ref = list.columns.get(col_idx);
            let col_label = col_ref.map(|c| c.label.as_str()).unwrap_or("");
            let col_type_lbl = col_ref
                .map(|c| column_type_label(&c.col_type))
                .unwrap_or_else(|| tr("Text"));
            let col_box = render_field_box(
                "odv-insp-list-col-label",
                &tr("Column label"),
                col_label,
                &tr("Column label"),
                params.focused_inspector == Some(InspectorField::ListColLabel),
            );
            let cell_val = col_ref
                .and_then(|c| list.records.get(row_idx).map(|r| r.get(&c.id).as_text()))
                .unwrap_or_default();
            let cell_box = render_field_box(
                "odv-insp-list-cell",
                &tr("Value"),
                &cell_val,
                &tr("Record value"),
                params.focused_inspector == Some(InspectorField::ListCell),
            );
            let nav = render_axis_nav(
                &tr("Record"),
                row_idx,
                list.records.len(),
                &tr("Col"),
                col_idx,
                list.columns.len(),
            );
            format!(
                "<section class=\"odv-insp-section\">\
<h3>{sec_title}</h3>\
{title_box}\
<div class=\"odv-chip-grid\">\
<button id=\"odv-list-add-record\" class=\"odv-chip\" type=\"button\">{add_r}</button>\
<button id=\"odv-list-del-record\" class=\"odv-chip\" type=\"button\">{del_r}</button>\
<button id=\"odv-list-add-col\" class=\"odv-chip\" type=\"button\">{add_c}</button>\
<button id=\"odv-list-cycle-col-type\" class=\"odv-chip\" type=\"button\">{type_lbl}: {col_type}</button>\
</div>\
{nav}{col_box}{cell_box}\
</section>",
                sec_title = escape_html(&tr("Structured List")),
                add_r = escape_html(&tr("+ Record")),
                del_r = escape_html(&tr("- Record")),
                add_c = escape_html(&tr("+ Col")),
                type_lbl = escape_html(&tr("Type")),
                col_type = escape_html(&col_type_lbl),
            )
        }
        BlockNode::Calc { model, .. } => {
            let m_idx = if model.metrics.is_empty() {
                0
            } else {
                params.inspector_row.min(model.metrics.len() - 1)
            };
            let item_count = model.dimensions.first().map_or(0, |d| d.items.len());
            let i_idx = if item_count == 0 {
                0
            } else {
                params.inspector_col.min(item_count - 1)
            };
            let title_box = render_field_box(
                "odv-insp-calc-title",
                &tr("Title"),
                &model.title,
                &tr("Model title"),
                params.focused_inspector == Some(InspectorField::CalcTitle),
            );
            let metric_ref = model.metrics.get(m_idx);
            let metric_name = metric_ref.map(|m| m.name.as_str()).unwrap_or("");
            let metric_formula = metric_ref.and_then(|m| m.formula.as_deref()).unwrap_or("");
            let name_box = render_field_box(
                "odv-insp-calc-metric-name",
                &tr("Metric name"),
                metric_name,
                &tr("Metric name"),
                params.focused_inspector == Some(InspectorField::CalcMetricName),
            );
            let formula_box = render_field_box(
                "odv-insp-calc-formula",
                &tr("Formula"),
                metric_formula,
                &tr("Empty = input value"),
                params.focused_inspector == Some(InspectorField::CalcFormula),
            );
            let value_box = if metric_ref.is_some_and(|m| m.formula.is_none()) {
                let item_lbl = model
                    .dimensions
                    .first()
                    .and_then(|d| d.items.get(i_idx))
                    .map(String::as_str)
                    .unwrap_or("");
                let lbl = if item_lbl.is_empty() {
                    tr("Value")
                } else {
                    format!("{} ({item_lbl})", tr("Value"))
                };
                render_field_box(
                    "odv-insp-calc-value",
                    &lbl,
                    &calc_input_display(model, m_idx, i_idx),
                    "0",
                    params.focused_inspector == Some(InspectorField::CalcInputValue),
                )
            } else {
                String::new()
            };
            let nav = render_axis_nav(
                &tr("Metric"),
                m_idx,
                model.metrics.len(),
                &tr("Item"),
                i_idx,
                item_count,
            );
            format!(
                "<section class=\"odv-insp-section\">\
<h3>{sec_title}</h3>\
{title_box}\
<div class=\"odv-chip-grid\">\
<button id=\"odv-calc-add-metric\" class=\"odv-chip\" type=\"button\">{add_m}</button>\
<button id=\"odv-calc-add-formula\" class=\"odv-chip\" type=\"button\">{add_f}</button>\
<button id=\"odv-calc-add-dim-item\" class=\"odv-chip\" type=\"button\">{add_i}</button>\
</div>\
{nav}{name_box}{formula_box}{value_box}\
</section>",
                sec_title = escape_html(&tr("Calculation")),
                add_m = escape_html(&tr("+ Metric")),
                add_f = escape_html(&tr("+ Formula")),
                add_i = escape_html(&tr("+ Item")),
            )
        }
        _ => String::new(),
    }
}
