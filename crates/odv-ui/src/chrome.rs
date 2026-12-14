use crate::input::InspectorField;
use odv_core::ast::{BlockNode, ListReveal, SlideTransition, ViewMode, Visibility, escape_html};
use odv_core::document_view::PaperFormat;
use odv_core::editor::EditorState;
use odv_core::i18n::{Locale, current_locale, tr};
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
    pub confirm_banner: Option<ConfirmBannerKind>,
    pub path_prompt: Option<PathPromptView<'a>>,
    pub spreadsheet_airlock: Option<SpreadsheetAirlockView<'a>>,
    pub status_message: Option<&'a str>,
    pub document_path: Option<&'a Path>,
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
</div>\
<div class=\"odv-tb-group\">\
<button id=\"odv-btn-view-doc\" class=\"odv-tb-btn{doc_active}\" type=\"button\">{doc_lbl}</button>\
<button id=\"odv-btn-view-mm\" class=\"odv-tb-btn{mm_active}\" type=\"button\">{mm_lbl}</button>\
<button id=\"odv-btn-view-slide\" class=\"odv-tb-btn{slide_active}\" type=\"button\">{slide_lbl}</button>\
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
        spell_lbl = escape_html(&tr("Spell")),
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
        format!("{}<span class=\"odv-caret\">|</span>", escape_html(value))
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
            ScreenRatio::Desktop16x9 => "16:9",
            ScreenRatio::MobilePortrait => "9:16 Mobile",
        },
        _ => match params.paper_format {
            PaperFormat::A4 => "A4 (210 × 297 mm)",
            PaperFormat::Letter => "Letter (8.5 × 11 in)",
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

        format!(
            "<section class=\"odv-insp-section\">\
<h3>{blk_title}</h3>\
<p class=\"odv-insp-kind\">{kind_lbl}: <strong>{kind}</strong></p>\
<span class=\"odv-insp-label\">{vis_lbl}</span>\
<div class=\"odv-chip-grid\">{vis_buttons}</div>\
{gdpr_notice}\
</section>\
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
        fmt = escape_html(format_summary),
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
<span class=\"odv-prompt-input\">{}<span class=\"odv-caret\">|</span></span>\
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

pub fn render_app_html(editor: &EditorState, params: RenderParams<'_>) -> String {
    let label = view_label_for(params.active_view);
    let hint = toolbar_hint_for(params.active_view);

    let inner_html = if params.active_view == ViewMode::Presentation {
        editor.render_presentation_inner_html(
            params.active_slide,
            params.screen_ratio,
            params.show_presenter_notes,
            &label,
            &hint,
        )
    } else if params.active_view == ViewMode::Document {
        editor.render_document_inner_html(params.paper_format, &label, &hint)
    } else {
        editor.render_main_inner_html(params.active_view, &label, &hint)
    };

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
