use crate::chrome::{
    AirlockRowView, ConfirmBannerKind, PathPromptView, RenderParams, SpreadsheetAirlockView,
    html_lang_code, render_app_html, window_title_for,
};
use crate::clipboard::PersistentClipboard;
use crate::dialogs::{
    DialogKind, DialogOutcome, DialogRequest, normalize_selected_path, spawn_dialog,
    suggested_export_name, write_bytes_atomic,
};
use crate::input::{
    AppAction, ChromeAction, InspectorField, KeyOutcome, QuitGuardAction, evaluate_confirm_key,
    evaluate_quit_request, inspector_edit_to_command, translate_chrome_id, translate_key,
};
use crate::print::{PrintOutcome, build_print_job, spawn_print_job};
use anyrender_vello_cpu::VelloCpuWindowRenderer;
use blitz_dom::{DocumentConfig, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_shell::{BlitzApplication, BlitzShellProxy, WindowConfig, create_default_event_loop};
use odv_core::ast::{BlockNode, DocumentAst, InlineNode, NodeId, ViewMode, Visibility};
use odv_core::commands::{Command, CommandOutcome, CommandRejection};
use odv_core::document_view::PaperFormat;
use odv_core::docx::import_docx_bytes;
use odv_core::editor::EditorState;
use odv_core::format::OdvPackage;
use odv_core::i18n::{Locale, set_locale, tr};
use odv_core::mindmap::{import_freemind_mm, import_vym_bytes, import_xmind_bytes};
use odv_core::odt::import_odt_bytes;
use odv_core::pdf::{export_document_pdf, export_presentation_pdf};
use odv_core::presentation::{ScreenRatio, build_slides, export_standalone_html};
use odv_core::projection::epub::export_epub_bytes;
use odv_core::spell::SpellChecker;
use odv_core::spreadsheet_import::{
    CalcPromotionConfig, ImportDestination, SpreadsheetInspection, TableImportSelection,
    build_blocks_for_selections, inspect_spreadsheet_bytes,
};
use odv_core::typo::AutoTextCatalog;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, Modifiers, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{WindowAttributes, WindowId};

static TOKENS_CSS: &str = include_str!("../../../styles/tokens.css");
static DOCUMENT_CSS: &str = include_str!("../../../styles/document.css");
static PRESENTATION_CSS: &str = include_str!("../../../styles/presentation.css");
static MINDMAP_CSS: &str = include_str!("../../../styles/mindmap.css");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingAfterSave {
    Quit,
    Open,
}

struct PathPromptState {
    request: DialogRequest,
    value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AirlockDestKind {
    SemanticTable,
    StructuredList,
    CalcModel,
}

impl AirlockDestKind {
    fn label(self) -> String {
        match self {
            Self::SemanticTable => tr("Simple Table"),
            Self::StructuredList => tr("Structured List"),
            Self::CalcModel => tr("Calc Model"),
        }
    }
}

struct AirlockCandidateState {
    candidate_id: String,
    selected: bool,
    dest_kind: AirlockDestKind,
}

struct SpreadsheetAirlockState {
    file_name: String,
    inspection: SpreadsheetInspection,
    items: Vec<AirlockCandidateState>,
}

struct OdvApp {
    inner: BlitzApplication<VelloCpuWindowRenderer>,
    event_proxy: EventLoopProxy,
    dialog_tx: mpsc::Sender<DialogOutcome>,
    dialog_rx: mpsc::Receiver<DialogOutcome>,
    dialog_pending: bool,
    print_tx: mpsc::Sender<PrintOutcome>,
    print_rx: mpsc::Receiver<PrintOutcome>,
    print_pending: bool,
    pending_after_save: Option<PendingAfterSave>,
    active_view: ViewMode,
    last_synced_view: ViewMode,
    active_slide: usize,
    screen_ratio: ScreenRatio,
    paper_format: PaperFormat,
    show_presenter_notes: bool,
    inspector_open: bool,
    focused_inspector: Option<InspectorField>,
    path_prompt: Option<PathPromptState>,
    spreadsheet_airlock: Option<SpreadsheetAirlockState>,
    editor: EditorState,
    modifiers: Modifiers,
    cursor_pos: (f32, f32),
    is_dragging: bool,
    is_panning: bool,
    pan_last_pos: (f32, f32),
    last_click: Option<(std::time::Instant, (f32, f32))>,
    font_ctx: parley::FontContext,
    autotexts: Arc<AutoTextCatalog>,
    tokens_sheet: UserAgentStylesheet,
    document_sheet: UserAgentStylesheet,
    presentation_sheet: UserAgentStylesheet,
    mindmap_sheet: UserAgentStylesheet,
    clipboard: PersistentClipboard,
    document_path: Option<PathBuf>,
    confirm_banner: Option<ConfirmBannerKind>,
    status_message: Option<String>,
}

pub fn resolve_document_path(path_arg: Option<&str>) -> Option<PathBuf> {
    path_arg.map(|raw| {
        let path = Path::new(raw);
        let is_odv = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("odv"));
        if is_odv {
            path.to_path_buf()
        } else {
            path.with_extension("odv")
        }
    })
}

impl OdvApp {
    fn primary_window_id(&self) -> Option<WindowId> {
        self.inner.windows.keys().next().copied()
    }

    fn dispatch_command(&mut self, window_id: WindowId, command: Command) -> CommandOutcome {
        let outcome = self.editor.apply(command);
        match &outcome {
            CommandOutcome::Applied => {
                self.sync_dom(window_id);
            }
            CommandOutcome::Rejected(CommandRejection::VisibilityConflict { .. }) => {
                self.status_message = Some(tr(
                    "Cannot merge blocks with incompatible visibility scopes (GDPR protection)",
                ));
                self.sync_dom(window_id);
            }
            CommandOutcome::NoOp => {}
        }
        outcome
    }

    fn inspector_field_value(&self, field: InspectorField) -> String {
        let doc = self.editor.document();
        match field {
            InspectorField::DocTitle => doc.title.clone(),
            InspectorField::DocAuthor => doc.author.clone(),
            InspectorField::DocLanguage => doc.language.clone(),
            InspectorField::BranchNote => self
                .editor
                .cursor()
                .and_then(|c| doc.blocks.iter().find(|b| b.id() == c.block_id))
                .and_then(BlockNode::note)
                .unwrap_or("")
                .to_string(),
            InspectorField::PresenterNote => self
                .editor
                .cursor()
                .and_then(|c| doc.presenter_note(c.block_id))
                .unwrap_or("")
                .to_string(),
        }
    }

    fn save_to_path(&mut self, path: &Path) -> bool {
        match self.editor.save_odv(path) {
            Ok(()) => {
                self.document_path = Some(path.to_path_buf());
                let file_label = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("document.odv");
                self.status_message = Some(format!("{}: {file_label}", tr("Saved")));
                true
            }
            Err(err) => {
                self.status_message = Some(format!("{}: {err}", tr("Save error")));
                false
            }
        }
    }

    fn request_save(&mut self, window_id: WindowId, force_save_as: bool) -> bool {
        if !force_save_as && let Some(path) = self.document_path.clone() {
            let ok = self.save_to_path(&path);
            self.sync_dom(window_id);
            return ok;
        }
        self.open_dialog(window_id, DialogKind::SaveOdv);
        false
    }

    fn open_dialog(&mut self, window_id: WindowId, kind: DialogKind) {
        if self.dialog_pending {
            return;
        }
        let initial_dir = self
            .document_path
            .as_deref()
            .and_then(Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok());

        let (title, default_name) = match kind {
            DialogKind::OpenDocument => (tr("Open document"), String::new()),
            DialogKind::SaveOdv => {
                let name = self
                    .document_path
                    .as_deref()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .unwrap_or("document.odv")
                    .to_string();
                (tr("Save document as"), name)
            }
            DialogKind::ExportPdf => {
                let suffix = if self.active_view == ViewMode::Presentation {
                    match self.screen_ratio {
                        ScreenRatio::Desktop16x9 => "screen_16x9",
                        ScreenRatio::MobilePortrait => "screen_mobile",
                    }
                } else {
                    match self.paper_format {
                        PaperFormat::A4 => "a4",
                        PaperFormat::Letter => "letter",
                    }
                };
                (
                    tr("Export PDF"),
                    suggested_export_name(self.document_path.as_deref(), suffix, "pdf"),
                )
            }
            DialogKind::ExportHtml => (
                tr("Export standalone HTML"),
                suggested_export_name(self.document_path.as_deref(), "presentation", "html"),
            ),
            DialogKind::ExportEpub => (
                tr("Export ePub"),
                suggested_export_name(self.document_path.as_deref(), "book", "epub"),
            ),
        };

        let request = DialogRequest {
            kind,
            title,
            default_name,
            initial_dir,
        };
        self.dialog_pending = true;
        let proxy = self.event_proxy.clone();
        spawn_dialog(request, self.dialog_tx.clone(), move || {
            proxy.wake_up();
        });
        let _ = window_id;
    }

    fn handle_dialog_outcome(
        &mut self,
        outcome: DialogOutcome,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
    ) {
        self.dialog_pending = false;
        match outcome {
            DialogOutcome::Cancelled => {
                self.pending_after_save = None;
                self.status_message = Some(tr("Cancelled"));
                self.sync_dom(window_id);
            }
            DialogOutcome::Unavailable(request) => {
                let initial = match &request.initial_dir {
                    Some(dir) if !request.default_name.is_empty() => {
                        dir.join(&request.default_name).display().to_string()
                    }
                    Some(dir) => format!("{}/", dir.display()),
                    None => request.default_name.clone(),
                };
                self.path_prompt = Some(PathPromptState {
                    request,
                    value: initial,
                });
                self.sync_dom(window_id);
            }
            DialogOutcome::Selected { kind, path } => {
                self.apply_selected_path(kind, path, event_loop, window_id);
            }
        }
    }

    fn apply_selected_path(
        &mut self,
        kind: DialogKind,
        path: PathBuf,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
    ) {
        match kind {
            DialogKind::OpenDocument => {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                if ext == "xlsx" || ext == "ods" {
                    match std::fs::read(&path)
                        .map_err(|err| format!("Failed to read {}: {err}", path.display()))
                        .and_then(|bytes| {
                            inspect_spreadsheet_bytes(&bytes).map_err(|e| e.to_string())
                        }) {
                        Ok(inspection) => {
                            let file_name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("spreadsheet")
                                .to_string();
                            let items = inspection
                                .candidates
                                .iter()
                                .map(|c| AirlockCandidateState {
                                    candidate_id: c.id.clone(),
                                    selected: true,
                                    dest_kind: if c.calc_promotion_hint.is_some() {
                                        AirlockDestKind::CalcModel
                                    } else {
                                        AirlockDestKind::StructuredList
                                    },
                                })
                                .collect();
                            self.spreadsheet_airlock = Some(SpreadsheetAirlockState {
                                file_name,
                                inspection,
                                items,
                            });
                            self.sync_dom(window_id);
                        }
                        Err(err) => {
                            self.status_message = Some(format!("{}: {err}", tr("Open error")));
                            self.sync_dom(window_id);
                        }
                    }
                    return;
                }
                match load_document_from_path(&path) {
                    Ok((doc, view)) => {
                        let next_path = resolve_document_path(path.to_str());
                        let mut editor = EditorState::new(doc);
                        editor.set_view_mode(view);
                        if let Ok(checker) = SpellChecker::load_system(&editor.document().language)
                        {
                            editor.set_spell_checker(Some(Arc::new(checker)));
                        }
                        self.editor = editor;
                        self.document_path = next_path;
                        self.active_view = view;
                        self.active_slide = 0;
                        self.focused_inspector = None;
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("document");
                        self.status_message = Some(format!("{}: {name}", tr("Opened")));
                        self.sync_dom(window_id);
                    }
                    Err(err) => {
                        self.status_message = Some(format!("{}: {err}", tr("Open error")));
                        self.sync_dom(window_id);
                    }
                }
            }
            DialogKind::SaveOdv => {
                let saved = self.save_to_path(&path);
                let next = self.pending_after_save.take();
                if saved {
                    match next {
                        Some(PendingAfterSave::Quit) => {
                            event_loop.exit();
                            return;
                        }
                        Some(PendingAfterSave::Open) => {
                            self.sync_dom(window_id);
                            self.open_dialog(window_id, DialogKind::OpenDocument);
                            return;
                        }
                        None => {}
                    }
                }
                self.sync_dom(window_id);
            }
            DialogKind::ExportPdf => {
                let pdf_bytes = if self.active_view == ViewMode::Presentation {
                    export_presentation_pdf(self.editor.document(), self.screen_ratio)
                } else {
                    export_document_pdf(self.editor.document(), self.paper_format)
                };
                match write_bytes_atomic(&path, &pdf_bytes) {
                    Ok(()) => {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("export.pdf");
                        self.status_message = Some(format!("{}: {name}", tr("Exported PDF")));
                    }
                    Err(err) => {
                        self.status_message = Some(format!("{}: {err}", tr("Export error")));
                    }
                }
                self.sync_dom(window_id);
            }
            DialogKind::ExportHtml => {
                let html = export_standalone_html(self.editor.document(), self.screen_ratio);
                match write_bytes_atomic(&path, html.as_bytes()) {
                    Ok(()) => {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("export.html");
                        self.status_message = Some(format!("{}: {name}", tr("Exported HTML")));
                    }
                    Err(err) => {
                        self.status_message = Some(format!("{}: {err}", tr("Export error")));
                    }
                }
                self.sync_dom(window_id);
            }
            DialogKind::ExportEpub => {
                match export_epub_bytes(self.editor.document()) {
                    Ok(epub_bytes) => match write_bytes_atomic(&path, &epub_bytes) {
                        Ok(()) => {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("export.epub");
                            self.status_message = Some(format!("{}: {name}", tr("Exported ePub")));
                        }
                        Err(err) => {
                            self.status_message = Some(format!("{}: {err}", tr("Export error")));
                        }
                    },
                    Err(err) => {
                        self.status_message = Some(format!("{}: {err}", tr("Export error")));
                    }
                }
                self.sync_dom(window_id);
            }
        }
    }

    fn request_open_flow(&mut self, window_id: WindowId) {
        if self.editor.is_dirty() {
            self.confirm_banner = Some(ConfirmBannerKind::Open);
            self.sync_dom(window_id);
        } else {
            self.open_dialog(window_id, DialogKind::OpenDocument);
        }
    }

    fn apply_quit_action(
        &mut self,
        action: QuitGuardAction,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
    ) {
        let banner_kind = self.confirm_banner.unwrap_or(ConfirmBannerKind::Quit);
        match action {
            QuitGuardAction::Continue => {}
            QuitGuardAction::AskConfirmation => {
                self.confirm_banner = Some(ConfirmBannerKind::Quit);
                self.sync_dom(window_id);
            }
            QuitGuardAction::CancelConfirmation => {
                self.confirm_banner = None;
                self.pending_after_save = None;
                self.sync_dom(window_id);
            }
            QuitGuardAction::SaveAndExit => {
                self.confirm_banner = None;
                match banner_kind {
                    ConfirmBannerKind::Quit => {
                        if self.document_path.is_some() {
                            if self.request_save(window_id, false) {
                                event_loop.exit();
                            }
                        } else {
                            self.pending_after_save = Some(PendingAfterSave::Quit);
                            self.request_save(window_id, true);
                        }
                    }
                    ConfirmBannerKind::Open => {
                        if self.document_path.is_some() {
                            if self.request_save(window_id, false) {
                                self.open_dialog(window_id, DialogKind::OpenDocument);
                            }
                        } else {
                            self.pending_after_save = Some(PendingAfterSave::Open);
                            self.request_save(window_id, true);
                        }
                    }
                }
            }
            QuitGuardAction::ExitNow => {
                self.confirm_banner = None;
                match banner_kind {
                    ConfirmBannerKind::Quit => event_loop.exit(),
                    ConfirmBannerKind::Open => {
                        self.sync_dom(window_id);
                        self.open_dialog(window_id, DialogKind::OpenDocument);
                    }
                }
            }
        }
    }

    fn apply_app_action(
        &mut self,
        action: AppAction,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
    ) {
        match action {
            AppAction::RequestQuit => {
                let q =
                    evaluate_quit_request(self.editor.is_dirty(), self.confirm_banner.is_some());
                self.apply_quit_action(q, event_loop, window_id);
            }
            AppAction::CycleView => {
                self.active_view = match self.active_view {
                    ViewMode::Document => ViewMode::MindMap,
                    ViewMode::MindMap => ViewMode::Presentation,
                    _ => ViewMode::Document,
                };
                self.editor.set_view_mode(self.active_view);
                self.sync_dom(window_id);
            }
            AppAction::SwitchView(mode) => {
                if self.active_view != mode {
                    self.active_view = mode;
                    self.editor.set_view_mode(mode);
                    self.sync_dom(window_id);
                }
            }
            AppAction::OpenDialog => self.request_open_flow(window_id),
            AppAction::Save => {
                self.request_save(window_id, false);
            }
            AppAction::SaveAs => {
                self.request_save(window_id, true);
            }
            AppAction::ExportHtml => self.open_dialog(window_id, DialogKind::ExportHtml),
            AppAction::ExportPdf => self.open_dialog(window_id, DialogKind::ExportPdf),
            AppAction::ExportEpub => self.open_dialog(window_id, DialogKind::ExportEpub),
            AppAction::PrintPdf => {
                if !self.print_pending {
                    let pdf_bytes = if self.active_view == ViewMode::Presentation {
                        export_presentation_pdf(self.editor.document(), self.screen_ratio)
                    } else {
                        export_document_pdf(self.editor.document(), self.paper_format)
                    };
                    let job = build_print_job(&self.editor.document().title, None);
                    self.print_pending = true;
                    self.status_message = Some(tr("Printing..."));
                    self.sync_dom(window_id);
                    let proxy = self.event_proxy.clone();
                    spawn_print_job(pdf_bytes, job, self.print_tx.clone(), move || {
                        proxy.wake_up();
                    });
                }
            }
            AppAction::Copy => {
                if let Some(text) = self.editor.copy_text() {
                    let _ = self.clipboard.set_text(&text);
                }
            }
            AppAction::Paste => {
                if let Ok(text) = self.clipboard.get_text() {
                    self.dispatch_command(window_id, Command::InsertText { text });
                }
            }
            AppAction::ToggleInspector => {
                self.inspector_open = !self.inspector_open;
                if !self.inspector_open {
                    self.focused_inspector = None;
                }
                self.sync_dom(window_id);
            }
            AppAction::TogglePaperOrRatio => {
                if self.active_view == ViewMode::Presentation {
                    self.screen_ratio = match self.screen_ratio {
                        ScreenRatio::Desktop16x9 => ScreenRatio::MobilePortrait,
                        ScreenRatio::MobilePortrait => ScreenRatio::Desktop16x9,
                    };
                    self.sync_dom(window_id);
                } else if self.active_view == ViewMode::Document {
                    self.paper_format = match self.paper_format {
                        PaperFormat::A4 => PaperFormat::Letter,
                        PaperFormat::Letter => PaperFormat::A4,
                    };
                    self.sync_dom(window_id);
                }
            }
            AppAction::SetScreenRatio(ratio) => {
                if self.active_view == ViewMode::Presentation && self.screen_ratio != ratio {
                    self.screen_ratio = ratio;
                    self.sync_dom(window_id);
                }
            }
            AppAction::TogglePresenterNotes => {
                if self.active_view == ViewMode::Presentation {
                    self.show_presenter_notes = !self.show_presenter_notes;
                    self.sync_dom(window_id);
                }
            }
            AppAction::ToggleSpellCheck => {
                self.editor.apply(Command::ToggleSpellCheck);
                let enabled = self.editor.is_spell_check_active();
                self.status_message = Some(if enabled {
                    tr("Spell check: on")
                } else {
                    tr("Spell check: off")
                });
                self.sync_dom(window_id);
            }
            AppAction::NextSlide => {
                if self.active_view == ViewMode::Presentation {
                    let total = build_slides(self.editor.document()).len();
                    if self.active_slide + 1 < total {
                        self.active_slide += 1;
                        self.sync_dom(window_id);
                    }
                }
            }
            AppAction::PrevSlide => {
                if self.active_view == ViewMode::Presentation && self.active_slide > 0 {
                    self.active_slide -= 1;
                    self.sync_dom(window_id);
                }
            }
            AppAction::UnfocusInspector => {
                if self.focused_inspector.is_some() {
                    self.focused_inspector = None;
                    self.sync_dom(window_id);
                }
            }
            AppAction::FocusInspectorField(field) => {
                self.inspector_open = true;
                self.focused_inspector = Some(field);
                self.sync_dom(window_id);
            }
        }
    }

    fn apply_chrome_action(
        &mut self,
        action: ChromeAction,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
    ) {
        match action {
            ChromeAction::Core(cmd) => {
                self.dispatch_command(window_id, cmd);
            }
            ChromeAction::App(app_action) => {
                self.apply_app_action(app_action, event_loop, window_id);
            }
            ChromeAction::QuitGuard(quit_action) => {
                self.apply_quit_action(quit_action, event_loop, window_id);
            }
            ChromeAction::PromptConfirm => {
                if let Some(prompt) = self.path_prompt.take() {
                    let trimmed = prompt.value.trim();
                    if trimmed.is_empty() {
                        self.status_message = Some(tr("Empty path"));
                        self.sync_dom(window_id);
                    } else {
                        let path =
                            normalize_selected_path(prompt.request.kind, PathBuf::from(trimmed));
                        self.apply_selected_path(prompt.request.kind, path, event_loop, window_id);
                    }
                }
            }
            ChromeAction::PromptCancel => {
                self.path_prompt = None;
                self.pending_after_save = None;
                self.status_message = Some(tr("Cancelled"));
                self.sync_dom(window_id);
            }
            ChromeAction::AirlockToggle(idx) => {
                if let Some(airlock) = &mut self.spreadsheet_airlock
                    && let Some(item) = airlock.items.get_mut(idx)
                {
                    item.selected = !item.selected;
                    self.sync_dom(window_id);
                }
            }
            ChromeAction::AirlockCycleDest(idx) => {
                if let Some(airlock) = &mut self.spreadsheet_airlock
                    && let Some(item) = airlock.items.get_mut(idx)
                {
                    let has_calc = airlock
                        .inspection
                        .candidates
                        .get(idx)
                        .is_some_and(|c| c.calc_promotion_hint.is_some());
                    item.dest_kind = match item.dest_kind {
                        AirlockDestKind::SemanticTable => AirlockDestKind::StructuredList,
                        AirlockDestKind::StructuredList => {
                            if has_calc {
                                AirlockDestKind::CalcModel
                            } else {
                                AirlockDestKind::SemanticTable
                            }
                        }
                        AirlockDestKind::CalcModel => AirlockDestKind::SemanticTable,
                    };
                    self.sync_dom(window_id);
                }
            }
            ChromeAction::AirlockConfirm => {
                if let Some(airlock) = self.spreadsheet_airlock.take() {
                    let mut selections = Vec::new();
                    for (idx, item) in airlock.items.iter().enumerate() {
                        if !item.selected {
                            continue;
                        }
                        let Some(cand) = airlock.inspection.candidates.get(idx) else {
                            continue;
                        };
                        let destination = match item.dest_kind {
                            AirlockDestKind::SemanticTable => ImportDestination::SemanticTable,
                            AirlockDestKind::StructuredList => ImportDestination::StructuredList,
                            AirlockDestKind::CalcModel => {
                                if let Some(hint) = &cand.calc_promotion_hint {
                                    ImportDestination::CalcModel(CalcPromotionConfig {
                                        model_id: format!("calc_{}", idx + 1),
                                        title: cand.name.clone(),
                                        row_dimension_name: hint.row_dimension_name.clone(),
                                        col_dimension_name: hint.col_dimension_name.clone(),
                                        metric_name: hint.suggested_metric_name.clone(),
                                        global_formulas: Vec::new(),
                                    })
                                } else {
                                    ImportDestination::StructuredList
                                }
                            }
                        };
                        selections.push(TableImportSelection {
                            candidate_id: item.candidate_id.clone(),
                            destination,
                            title_override: None,
                        });
                    }
                    if selections.is_empty() {
                        self.status_message = Some(tr("No tables selected"));
                        self.sync_dom(window_id);
                    } else {
                        let mut next_num = 1u64;
                        let mut alloc = || {
                            let id = NodeId(next_num);
                            next_num += 1;
                            id
                        };
                        match build_blocks_for_selections(
                            &airlock.inspection,
                            &selections,
                            &mut alloc,
                        ) {
                            Ok(blocks) => {
                                let count = blocks.len();
                                self.status_message =
                                    Some(format!("{}: {count}", tr("Imported tables")));
                                self.dispatch_command(window_id, Command::InsertBlocks { blocks });
                            }
                            Err(err) => {
                                self.status_message =
                                    Some(format!("{}: {err}", tr("Import error")));
                                self.sync_dom(window_id);
                            }
                        }
                    }
                }
            }
            ChromeAction::AirlockCancel => {
                self.spreadsheet_airlock = None;
                self.status_message = Some(tr("Cancelled"));
                self.sync_dom(window_id);
            }
        }
    }

    fn hit_chrome_control(&self, window_id: WindowId, x: f32, y: f32) -> Option<ChromeAction> {
        let view = self.inner.windows.get(&window_id)?;
        let doc = view.doc.inner();
        let hit = doc.hit(x, y)?;
        let mut cur_id = Some(hit.node_id);
        while let Some(nid) = cur_id {
            let node = doc.get_node(nid)?;
            if let Some(val) = node.attr(blitz_dom::local_name!("id"))
                && let Some(action) = translate_chrome_id(val)
            {
                return Some(action);
            }
            cur_id = node.parent;
        }
        None
    }

    fn sync_dom(&mut self, window_id: WindowId) {
        if self.active_view == ViewMode::Presentation {
            let total_slides = build_slides(self.editor.document()).len().max(1);
            if self.active_slide >= total_slides {
                self.active_slide = total_slides - 1;
            }
        }
        let prompt_view = self.path_prompt.as_ref().map(|p| PathPromptView {
            title: &p.request.title,
            value: &p.value,
        });
        let airlock_view = self.spreadsheet_airlock.as_ref().map(|a| {
            let rows = a
                .inspection
                .candidates
                .iter()
                .zip(a.items.iter())
                .enumerate()
                .map(|(idx, (cand, item))| AirlockRowView {
                    index: idx,
                    selected: item.selected,
                    name: cand.name.clone(),
                    range_label: cand.range_label.clone(),
                    dims_label: format!("{}x{}", cand.row_count, cand.col_count),
                    dest_label: item.dest_kind.label(),
                })
                .collect();
            SpreadsheetAirlockView {
                file_name: &a.file_name,
                rows,
            }
        });
        let html = render_app_html(
            &self.editor,
            RenderParams {
                active_view: self.active_view,
                active_slide: self.active_slide,
                screen_ratio: self.screen_ratio,
                paper_format: self.paper_format,
                show_presenter_notes: self.show_presenter_notes,
                inspector_open: self.inspector_open,
                focused_inspector: self.focused_inspector,
                confirm_banner: self.confirm_banner,
                path_prompt: prompt_view,
                spreadsheet_airlock: airlock_view,
                status_message: self.status_message.as_deref(),
                document_path: self.document_path.as_deref(),
            },
        );
        let ua_stylesheets = match self.active_view {
            ViewMode::MindMap => vec![
                UserAgentStylesheet::default_sheet(),
                self.tokens_sheet.clone(),
                self.mindmap_sheet.clone(),
            ],
            ViewMode::Presentation => vec![
                UserAgentStylesheet::default_sheet(),
                self.tokens_sheet.clone(),
                self.presentation_sheet.clone(),
            ],
            _ => vec![
                UserAgentStylesheet::default_sheet(),
                self.tokens_sheet.clone(),
                self.document_sheet.clone(),
            ],
        };
        let config = DocumentConfig {
            font_ctx: Some(self.font_ctx.clone()),
            ua_stylesheets,
            ..Default::default()
        };
        let new_doc = HtmlDocument::from_html(&html, config);
        let new_title = window_title_for(&self.editor, self.document_path.as_deref());

        if let Some(view) = self.inner.windows.get_mut(&window_id) {
            let saved_scroll = if self.active_view == self.last_synced_view {
                view.doc.inner().viewport_scroll()
            } else {
                blitz_dom::Point::ZERO
            };
            view.window.set_title(&new_title);
            view.replace_document(Box::new(new_doc), false);
            {
                let mut doc = view.doc.inner_mut();
                doc.resolve(0.0);
                doc.set_viewport_scroll(saved_scroll);
            }
            view.request_redraw();
        }
        self.last_synced_view = self.active_view;
    }

    fn hit_block_and_offset(&self, window_id: WindowId, x: f32, y: f32) -> Option<(NodeId, usize)> {
        let view = self.inner.windows.get(&window_id)?;
        let doc = view.doc.inner();
        let scroll = doc.viewport_scroll();
        let hit = doc.hit(x + scroll.x as f32, y + scroll.y as f32)?;

        let mut odv_id = None;
        let mut item_offset: usize = 0;
        let mut cur_id = Some(hit.node_id);
        while let Some(nid) = cur_id {
            let node = doc.get_node(nid)?;
            if item_offset == 0
                && let Some(off_str) = node.attr(blitz_dom::LocalName::from("data-item-offset"))
                && let Ok(parsed_off) = off_str.parse::<usize>()
            {
                item_offset = parsed_off;
            }
            if let Some(val) = node.attr(blitz_dom::local_name!("id"))
                && let Some(num) = val.strip_prefix("odv-")
                && let Ok(parsed) = num.parse::<u64>()
            {
                odv_id = Some(NodeId(parsed));
                break;
            }
            cur_id = node.parent;
        }
        let block_id = odv_id?;

        let mut offset = usize::MAX;
        if hit.is_text
            && let Some(hit_node) = doc.get_node(hit.node_id)
            && let Some(inline_root) = hit_node.inline_root_ancestor()
            && let Some(el) = inline_root.element_data()
            && let Some(ild) = el.inline_layout_data.as_ref()
        {
            let scale = ild.layout.scale();
            let parley_cursor =
                parley::layout::Cursor::from_point(&ild.layout, hit.x * scale, hit.y * scale);
            let raw_idx = item_offset + parley_cursor.index();
            offset = if let Some(active_cur) = self.editor.cursor()
                && active_cur.block_id == block_id
                && raw_idx > active_cur.offset
            {
                raw_idx.saturating_sub(1)
            } else {
                raw_idx
            };
        }
        Some((block_id, offset))
    }
}

impl ApplicationHandler for OdvApp {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.can_create_surfaces(event_loop);
    }

    fn destroy_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.destroy_surfaces(event_loop);
    }

    fn resumed(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.resumed(event_loop);
    }

    fn suspended(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.suspended(event_loop);
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        match &event {
            WindowEvent::CloseRequested => {
                let action =
                    evaluate_quit_request(self.editor.is_dirty(), self.confirm_banner.is_some());
                self.apply_quit_action(action, event_loop, window_id);
                return;
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = *mods;
            }
            WindowEvent::PointerMoved { position, .. } => {
                let scale = self
                    .inner
                    .windows
                    .get(&window_id)
                    .map(|v| v.window.scale_factor() as f32)
                    .unwrap_or(1.0);
                let new_pos = (position.x as f32 / scale, position.y as f32 / scale);
                self.cursor_pos = new_pos;
                if self.is_panning {
                    let dx = (self.pan_last_pos.0 - new_pos.0) as f64;
                    let dy = (self.pan_last_pos.1 - new_pos.1) as f64;
                    self.pan_last_pos = new_pos;
                    if let Some(view) = self.inner.windows.get_mut(&window_id) {
                        let mut doc = view.doc.inner_mut();
                        let mut cur = doc.viewport_scroll();
                        cur.x = (cur.x + dx).max(0.0);
                        cur.y = (cur.y + dy).max(0.0);
                        doc.set_viewport_scroll(cur);
                        drop(doc);
                        view.request_redraw();
                    }
                    return;
                }
                if self.is_dragging {
                    if let Some(view) = self.inner.windows.get_mut(&window_id) {
                        let win_h = view.window.outer_size().height as f32 / scale;
                        let delta_y = if new_pos.1 < 92.0 {
                            -24.0
                        } else if win_h > 140.0 && new_pos.1 > win_h - 36.0 {
                            24.0
                        } else {
                            0.0
                        };
                        if delta_y != 0.0 {
                            let mut doc = view.doc.inner_mut();
                            let mut cur = doc.viewport_scroll();
                            let next_y = (cur.y + delta_y).max(0.0);
                            if (next_y - cur.y).abs() > f64::EPSILON {
                                cur.y = next_y;
                                doc.set_viewport_scroll(cur);
                                drop(doc);
                                view.request_redraw();
                            }
                        }
                    }
                    if let Some((odv_id, offset)) =
                        self.hit_block_and_offset(window_id, self.cursor_pos.0, self.cursor_pos.1)
                    {
                        let unchanged = self
                            .editor
                            .cursor()
                            .is_some_and(|c| c.block_id == odv_id && c.offset == offset);
                        if !unchanged {
                            self.dispatch_command(
                                window_id,
                                Command::SetCursorAt {
                                    block_id: odv_id,
                                    offset,
                                    extend_selection: true,
                                },
                            );
                        }
                    }
                }
            }
            WindowEvent::PointerButton {
                state: ElementState::Released,
                button: winit::event::ButtonSource::Mouse(MouseButton::Left),
                ..
            } => {
                self.is_dragging = false;
                self.is_panning = false;
            }
            WindowEvent::PointerButton {
                state: ElementState::Pressed,
                button: winit::event::ButtonSource::Mouse(MouseButton::Left),
                ..
            } => {
                if let Some(action) =
                    self.hit_chrome_control(window_id, self.cursor_pos.0, self.cursor_pos.1)
                {
                    self.is_dragging = false;
                    self.is_panning = false;
                    self.apply_chrome_action(action, event_loop, window_id);
                    return;
                }
                if self.confirm_banner.is_some() || self.path_prompt.is_some() {
                    return;
                }
                if self.focused_inspector.is_some() {
                    self.focused_inspector = None;
                    self.sync_dom(window_id);
                }
                if let Some((odv_id, offset)) =
                    self.hit_block_and_offset(window_id, self.cursor_pos.0, self.cursor_pos.1)
                {
                    self.is_panning = false;
                    let now = std::time::Instant::now();
                    let is_double_click = self.last_click.is_some_and(|(prev_t, prev_pos)| {
                        now.duration_since(prev_t).as_millis() < 400
                            && (prev_pos.0 - self.cursor_pos.0).abs() < 6.0
                            && (prev_pos.1 - self.cursor_pos.1).abs() < 6.0
                    });
                    if is_double_click {
                        self.dispatch_command(
                            window_id,
                            Command::SelectWordAt {
                                block_id: odv_id,
                                offset,
                            },
                        );
                        self.last_click = None;
                        self.is_dragging = false;
                    } else {
                        let shift = self.modifiers.state().shift_key();
                        self.dispatch_command(
                            window_id,
                            Command::SetCursorAt {
                                block_id: odv_id,
                                offset,
                                extend_selection: shift,
                            },
                        );
                        self.last_click = Some((now, self.cursor_pos));
                        self.is_dragging = true;
                    }
                    return;
                } else if self.active_view == ViewMode::MindMap {
                    self.is_panning = true;
                    self.pan_last_pos = self.cursor_pos;
                }
            }
            WindowEvent::KeyboardInput {
                event: key_event, ..
            } if key_event.state == ElementState::Pressed => {
                let ctrl = self.modifiers.state().control_key();
                let shift = self.modifiers.state().shift_key();

                if self.path_prompt.is_some() {
                    match &key_event.logical_key {
                        Key::Named(NamedKey::Enter) => {
                            self.apply_chrome_action(
                                ChromeAction::PromptConfirm,
                                event_loop,
                                window_id,
                            );
                        }
                        Key::Named(NamedKey::Escape) => {
                            self.apply_chrome_action(
                                ChromeAction::PromptCancel,
                                event_loop,
                                window_id,
                            );
                        }
                        Key::Named(NamedKey::Backspace) => {
                            if let Some(p) = &mut self.path_prompt {
                                p.value.pop();
                            }
                            self.sync_dom(window_id);
                        }
                        _ => {
                            if !ctrl
                                && let Some(txt) = &key_event.text
                                && !txt.is_empty()
                                && !txt.chars().all(char::is_control)
                            {
                                if let Some(p) = &mut self.path_prompt {
                                    p.value.push_str(txt.as_str());
                                }
                                self.sync_dom(window_id);
                            }
                        }
                    }
                    return;
                }

                if self.confirm_banner.is_some() {
                    let action = evaluate_confirm_key(&key_event.logical_key, ctrl);
                    self.apply_quit_action(action, event_loop, window_id);
                    return;
                }

                let text = key_event.text.as_ref().map(|t| t.as_str());
                match translate_key(
                    &key_event.logical_key,
                    text,
                    ctrl,
                    shift,
                    self.active_view,
                    self.focused_inspector,
                    &self.autotexts,
                ) {
                    KeyOutcome::Core(cmd) => {
                        self.dispatch_command(window_id, cmd);
                        return;
                    }
                    KeyOutcome::App(app_action) => {
                        self.apply_app_action(app_action, event_loop, window_id);
                        return;
                    }
                    KeyOutcome::InspectorEdit(op) => {
                        if let Some(field) = self.focused_inspector {
                            let cur = self.inspector_field_value(field);
                            if let Some(cmd) = inspector_edit_to_command(field, &cur, op) {
                                self.dispatch_command(window_id, cmd);
                            }
                        }
                        return;
                    }
                    KeyOutcome::Ignored => {}
                }
            }
            _ => {}
        }

        self.inner.window_event(event_loop, window_id, event);
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        while let Ok(outcome) = self.dialog_rx.try_recv() {
            if let Some(window_id) = self.primary_window_id() {
                self.handle_dialog_outcome(outcome, event_loop, window_id);
            }
        }
        while let Ok(outcome) = self.print_rx.try_recv() {
            self.print_pending = false;
            self.status_message = Some(match outcome {
                PrintOutcome::Submitted(receipt) if !receipt.trim().is_empty() => {
                    format!("{}: {receipt}", tr("Printed"))
                }
                PrintOutcome::Submitted(_) => tr("Printed"),
                PrintOutcome::Failed(err) => format!("{}: {err}", tr("Print error")),
            });
            if let Some(window_id) = self.primary_window_id() {
                self.sync_dom(window_id);
            }
        }
        self.inner.proxy_wake_up(event_loop);
    }
}

pub fn sample_document() -> DocumentAst {
    let mut doc = DocumentAst::new(tr("Open Document View"), html_lang_code());
    doc.push_heading(
        1,
        tr("1. Vision & Single Source"),
        Some(tr("Key idea: one document, 4 views")),
    );
    doc.push_paragraph(
        tr("Click any block to edit it. Ctrl+B toggles semantic bold."),
        Visibility::All,
    );
    doc.push_heading(
        2,
        tr("1.1. AST Editing Prototype in Blitz"),
        Some(tr("F2 switches Document / Mind Map / Presentation")),
    );
    let q_id = doc.alloc_id();
    doc.blocks.push(BlockNode::Blockquote {
        id: q_id,
        children: vec![InlineNode::Text {
            text: tr("Try accents, Ctrl+Z/Y, Ctrl+C/V and Ctrl+S."),
        }],
        visibility: Visibility::All,
    });
    doc
}

pub fn load_document_from_path(path: &Path) -> Result<(DocumentAst, ViewMode), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let bytes =
        std::fs::read(path).map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
    match ext.as_str() {
        "xmind" => import_xmind_bytes(&bytes, "fr")
            .map(|doc| (doc, ViewMode::MindMap))
            .map_err(|err| format!("Invalid .xmind file {}: {err}", path.display())),
        "vym" => import_vym_bytes(&bytes, "fr")
            .map(|doc| (doc, ViewMode::MindMap))
            .map_err(|err| format!("Invalid .vym file {}: {err}", path.display())),
        "mm" => import_freemind_mm(&String::from_utf8_lossy(&bytes), "fr")
            .map(|doc| (doc, ViewMode::MindMap))
            .map_err(|err| format!("Invalid .mm file {}: {err}", path.display())),
        "odv" => OdvPackage::read_from_bytes(&bytes)
            .map(|pkg| (pkg.document, ViewMode::Document))
            .map_err(|err| format!("Invalid .odv file {}: {err}", path.display())),
        "odt" => import_odt_bytes(&bytes, "fr")
            .map(|doc| (doc, ViewMode::Document))
            .map_err(|err| format!("Invalid .odt file {}: {err}", path.display())),
        "docx" => import_docx_bytes(&bytes, "fr")
            .map(|doc| (doc, ViewMode::Document))
            .map_err(|err| format!("Invalid .docx file {}: {err}", path.display())),
        _ => Ok((sample_document(), ViewMode::Document)),
    }
}

pub fn run() -> std::process::ExitCode {
    if std::env::var_os("LANG").is_none() {
        set_locale(Locale::Fr);
    }

    let path_arg = std::env::args().nth(1);
    let document_path = resolve_document_path(path_arg.as_deref());
    let (initial_doc, initial_view) = if let Some(path_str) = path_arg.as_deref() {
        match load_document_from_path(Path::new(path_str)) {
            Ok(loaded) => loaded,
            Err(err) => {
                eprintln!("{err}");
                return std::process::ExitCode::FAILURE;
            }
        }
    } else {
        (sample_document(), ViewMode::Document)
    };

    let event_loop = create_default_event_loop();
    let event_proxy = event_loop.create_proxy();
    let (proxy, receiver) = BlitzShellProxy::new(event_proxy.clone());
    let (dialog_tx, dialog_rx) = mpsc::channel();
    let (print_tx, print_rx) = mpsc::channel();

    let font_ctx = parley::FontContext::new();
    let tokens_sheet = UserAgentStylesheet::parse(TOKENS_CSS);
    let document_sheet = UserAgentStylesheet::parse(DOCUMENT_CSS);
    let presentation_sheet = UserAgentStylesheet::parse(PRESENTATION_CSS);
    let mindmap_sheet = UserAgentStylesheet::parse(MINDMAP_CSS);

    let mut editor = EditorState::new(initial_doc);
    editor.set_view_mode(initial_view);
    if let Ok(checker) = SpellChecker::load_system(&editor.document().language) {
        editor.set_spell_checker(Some(Arc::new(checker)));
    }
    let html = render_app_html(
        &editor,
        RenderParams {
            active_view: initial_view,
            active_slide: 0,
            screen_ratio: ScreenRatio::Desktop16x9,
            paper_format: PaperFormat::A4,
            show_presenter_notes: true,
            inspector_open: false,
            focused_inspector: None,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: document_path.as_deref(),
        },
    );

    let ua_stylesheets = if initial_view == ViewMode::MindMap {
        vec![
            UserAgentStylesheet::default_sheet(),
            tokens_sheet.clone(),
            mindmap_sheet.clone(),
        ]
    } else {
        vec![
            UserAgentStylesheet::default_sheet(),
            tokens_sheet.clone(),
            document_sheet.clone(),
        ]
    };

    let doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            font_ctx: Some(font_ctx.clone()),
            ua_stylesheets,
            ..Default::default()
        },
    );

    let renderer = VelloCpuWindowRenderer::new();
    let attrs = WindowAttributes::default()
        .with_title(window_title_for(&editor, document_path.as_deref()))
        .with_surface_size(LogicalSize::new(1120.0, 760.0));

    let mut inner = BlitzApplication::new(proxy, receiver);
    inner.add_window(WindowConfig::with_attributes(
        Box::new(doc),
        renderer,
        attrs,
    ));

    let app = OdvApp {
        inner,
        event_proxy,
        dialog_tx,
        dialog_rx,
        dialog_pending: false,
        print_tx,
        print_rx,
        print_pending: false,
        pending_after_save: None,
        active_view: initial_view,
        last_synced_view: initial_view,
        active_slide: 0,
        screen_ratio: ScreenRatio::Desktop16x9,
        paper_format: PaperFormat::A4,
        show_presenter_notes: true,
        inspector_open: false,
        focused_inspector: None,
        path_prompt: None,
        spreadsheet_airlock: None,
        editor,
        modifiers: Modifiers::default(),
        cursor_pos: (0.0, 0.0),
        is_dragging: false,
        is_panning: false,
        pan_last_pos: (0.0, 0.0),
        last_click: None,
        font_ctx,
        autotexts: Arc::new(AutoTextCatalog::default_catalog()),
        tokens_sheet,
        document_sheet,
        presentation_sheet,
        mindmap_sheet,
        clipboard: PersistentClipboard::new(),
        document_path,
        confirm_banner: None,
        status_message: None,
    };

    if let Err(err) = event_loop.run_app(app) {
        eprintln!("Event loop error: {err}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::InspectorEditOp;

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
                confirm_banner: None,
                path_prompt: None,
                spreadsheet_airlock: None,
                status_message: None,
                document_path: None,
            },
        );

        let mut doc = HtmlDocument::from_html(
            &html,
            DocumentConfig {
                ua_stylesheets: vec![
                    UserAgentStylesheet::default_sheet(),
                    UserAgentStylesheet::parse(TOKENS_CSS),
                    UserAgentStylesheet::parse(DOCUMENT_CSS),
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
    fn benchmark_sync_dom_50_pages_autoscroll_ticks() {
        use odv_core::projection::document::paginate_document;
        use std::time::Instant;

        let mut ast = DocumentAst::new("Benchmark 50 Pages", "fr");
        for section in 1..=130 {
            ast.push_heading(1, format!("Chapitre {section} — Synthèse"), None);
            for p in 1..=5 {
                ast.push_paragraph(
                    format!(
                        "Paragraphe {section}.{p} : ce bloc de texte réaliste simule un document \
                         long de cinquante pages avec plusieurs lignes par paragraphe afin de \
                         mesurer précisément le coût de reconstruction DOM, resolve(0.0) et \
                         autoscroll par tic dans Blitz."
                    ),
                    Visibility::All,
                );
            }
        }
        let page_count = paginate_document(&ast, PaperFormat::A4).len();
        assert!(
            page_count >= 50,
            "expected at least 50 A4 pages, got {page_count}"
        );

        let editor = EditorState::new(ast);
        let tokens = UserAgentStylesheet::parse(TOKENS_CSS);
        let doc_css = UserAgentStylesheet::parse(DOCUMENT_CSS);
        let font_ctx = parley::FontContext::new();

        let mut render_ms = Vec::with_capacity(2);
        let mut parse_ms = Vec::with_capacity(2);
        let mut resolve_ms = Vec::with_capacity(2);
        let mut sync_ms = Vec::with_capacity(2);
        let mut last_doc = None;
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
                    confirm_banner: None,
                    path_prompt: None,
                    spreadsheet_airlock: None,
                    status_message: None,
                    document_path: None,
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

            render_ms.push(t_render);
            parse_ms.push(t_parse);
            resolve_ms.push(t_resolve);
            sync_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            last_doc = Some(doc);
        }

        let mut scroll_only_ms = Vec::with_capacity(20);
        if let Some(mut doc) = last_doc {
            for tick in 0..20 {
                let t0 = Instant::now();
                doc.as_mut().set_viewport_scroll(blitz_dom::Point {
                    x: 0.0,
                    y: (tick as f64) * 24.0,
                });
                scroll_only_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
        }

        let sync_avg = sync_ms.iter().sum::<f64>() / sync_ms.len() as f64;
        let render_avg = render_ms.iter().sum::<f64>() / render_ms.len() as f64;
        let parse_avg = parse_ms.iter().sum::<f64>() / parse_ms.len() as f64;
        let resolve_avg = resolve_ms.iter().sum::<f64>() / resolve_ms.len() as f64;
        let scroll_avg = scroll_only_ms.iter().sum::<f64>() / scroll_only_ms.len() as f64;
        eprintln!(
            "[PERF 50p] pages={page_count}, full sync_dom avg={sync_avg:.2} ms \
             (render={render_avg:.2} ms, from_html={parse_avg:.2} ms, resolve={resolve_avg:.2} ms), \
             scroll-only tick avg={scroll_avg:.4} ms"
        );
    }
}
