mod actions;
mod dom_sync;
mod io_flow;
mod media_net;

#[cfg(test)]
mod tests;

use crate::chrome::{
    ConfirmBannerKind, RenderParams, html_lang_code, render_app_html, window_title_for,
};
use crate::clipboard::PersistentClipboard;
use crate::dialogs::{DialogOutcome, DialogRequest};
use crate::input::{
    ChromeAction, InspectorField, KeyOutcome, evaluate_confirm_key, evaluate_quit_request,
    inspector_edit_to_command_at, translate_key,
};
use crate::print::PrintOutcome;
use anyrender_vello_cpu::VelloCpuWindowRenderer;
use blitz_dom::{DocumentConfig, UserAgentStylesheet};
use blitz_html::HtmlDocument;
use blitz_shell::{BlitzApplication, BlitzShellProxy, WindowConfig, create_default_event_loop};
use odv_core::ast::{BlockNode, DocumentAst, InlineNode, NodeId, ViewMode, Visibility};
use odv_core::commands::Command;
use odv_core::document_view::{PaperFormat, paginate_document};
use odv_core::docx::import_docx_bytes;
use odv_core::editor::EditorState;
use odv_core::format::OdvPackage;
use odv_core::i18n::{Locale, set_locale, tr};
use odv_core::mindmap::{import_freemind_mm, import_vym_bytes, import_xmind_bytes};
use odv_core::odt::import_odt_bytes;
use odv_core::presentation::ScreenRatio;
use odv_core::spell::SpellChecker;
use odv_core::spreadsheet_import::SpreadsheetInspection;
use odv_core::typo::AutoTextCatalog;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, mpsc};
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, Modifiers, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{WindowAttributes, WindowId};

use dom_sync::{
    AUTOSCROLL_TICK_INTERVAL, DomSyncCache, advance_scroll_y, autoscroll_delta_y,
    collect_touched_blocks, compute_page_window, max_viewport_scroll_y, pagination_signature,
};
use media_net::OdvMediaNetProvider;

pub(super) static TOKENS_CSS: &str = include_str!("../../../../styles/tokens.css");
pub(super) static DOCUMENT_CSS: &str = include_str!("../../../../styles/document.css");
pub(super) static PRESENTATION_CSS: &str = include_str!("../../../../styles/presentation.css");
pub(super) static MINDMAP_CSS: &str = include_str!("../../../../styles/mindmap.css");
pub(super) static EPUB_CSS: &str = include_str!("../../../../styles/epub.css");

pub(crate) fn next_view_mode(current: ViewMode) -> ViewMode {
    match current {
        ViewMode::Document => ViewMode::MindMap,
        ViewMode::MindMap => ViewMode::Presentation,
        ViewMode::Presentation => ViewMode::Epub,
        _ => ViewMode::Document,
    }
}

fn parse_document_stylesheet() -> UserAgentStylesheet {
    UserAgentStylesheet::parse(&odv_core::layout::build_document_stylesheet(DOCUMENT_CSS))
}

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
    inspector_row: usize,
    inspector_col: usize,
    last_inspector_block: Option<NodeId>,
    media_store: Arc<RwLock<BTreeMap<String, Vec<u8>>>>,
    media_net_provider: Arc<OdvMediaNetProvider>,
    path_prompt: Option<PathPromptState>,
    spreadsheet_airlock: Option<SpreadsheetAirlockState>,
    editor: EditorState,
    modifiers: Modifiers,
    cursor_pos: (f32, f32),
    is_dragging: bool,
    autoscroll_next_tick: Option<Instant>,
    is_panning: bool,
    pan_last_pos: (f32, f32),
    last_click: Option<(std::time::Instant, (f32, f32))>,
    font_ctx: parley::FontContext,
    autotexts: Arc<AutoTextCatalog>,
    tokens_sheet: UserAgentStylesheet,
    document_sheet: UserAgentStylesheet,
    presentation_sheet: UserAgentStylesheet,
    mindmap_sheet: UserAgentStylesheet,
    epub_sheet: UserAgentStylesheet,
    clipboard: PersistentClipboard,
    document_path: Option<PathBuf>,
    confirm_banner: Option<ConfirmBannerKind>,
    status_message: Option<String>,
    dom_cache: DomSyncCache,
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
                    self.maybe_refresh_document_window(window_id);
                    return;
                }
                if self.is_dragging {
                    let win_h = self
                        .inner
                        .windows
                        .get(&window_id)
                        .map(|v| {
                            v.window.outer_size().height as f32
                                / v.window.scale_factor().max(f64::EPSILON) as f32
                        })
                        .unwrap_or(0.0);
                    if autoscroll_delta_y(new_pos.1, win_h) == 0.0 {
                        self.autoscroll_next_tick = None;
                    } else if self.autoscroll_next_tick.is_none()
                        && self.apply_drag_autoscroll_step(window_id)
                    {
                        self.autoscroll_next_tick = Some(Instant::now() + AUTOSCROLL_TICK_INTERVAL);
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
                self.autoscroll_next_tick = None;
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
                    self.autoscroll_next_tick = None;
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
                        self.autoscroll_next_tick = None;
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
                            let (row, col) = self.clamped_inspector_coords();
                            if let Some(cmd) =
                                inspector_edit_to_command_at(field, &cur, op, row, col)
                            {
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

        let is_wheel = matches!(event, WindowEvent::MouseWheel { .. });
        self.inner.window_event(event_loop, window_id, event);
        if is_wheel {
            self.maybe_refresh_document_window(window_id);
        }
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

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.inner.about_to_wait(event_loop);
        if self.is_dragging
            && let Some(window_id) = self.primary_window_id()
        {
            let can_scroll = self
                .inner
                .windows
                .get(&window_id)
                .map(|view| {
                    let scale = view.window.scale_factor().max(f64::EPSILON) as f32;
                    let win_h = view.window.outer_size().height as f32 / scale;
                    let delta_y = autoscroll_delta_y(self.cursor_pos.1, win_h);
                    if delta_y == 0.0 {
                        false
                    } else {
                        let doc = view.doc.inner();
                        let cur_y = doc.viewport_scroll().y;
                        let max_y = max_viewport_scroll_y(&doc);
                        advance_scroll_y(cur_y, delta_y, max_y).is_some()
                    }
                })
                .unwrap_or(false);

            if !can_scroll {
                self.autoscroll_next_tick = None;
                event_loop.set_control_flow(ControlFlow::Wait);
                return;
            }

            let now = Instant::now();
            match self.autoscroll_next_tick {
                Some(deadline) if now < deadline => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                }
                _ => {
                    if self.apply_drag_autoscroll_step(window_id) {
                        let next = Instant::now() + AUTOSCROLL_TICK_INTERVAL;
                        self.autoscroll_next_tick = Some(next);
                        event_loop.set_control_flow(ControlFlow::WaitUntil(next));
                    } else {
                        self.autoscroll_next_tick = None;
                        event_loop.set_control_flow(ControlFlow::Wait);
                    }
                }
            }
        } else {
            self.autoscroll_next_tick = None;
            event_loop.set_control_flow(ControlFlow::Wait);
        }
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

pub type LoadedPackage = (DocumentAst, BTreeMap<String, Vec<u8>>, ViewMode);

pub fn load_package_from_path(path: &Path) -> Result<LoadedPackage, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let default_lang = html_lang_code();
    let bytes =
        std::fs::read(path).map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
    match ext.as_str() {
        "xmind" => import_xmind_bytes(&bytes, default_lang)
            .map(|doc| (doc, BTreeMap::new(), ViewMode::MindMap))
            .map_err(|err| format!("Invalid .xmind file {}: {err}", path.display())),
        "vym" => import_vym_bytes(&bytes, default_lang)
            .map(|doc| (doc, BTreeMap::new(), ViewMode::MindMap))
            .map_err(|err| format!("Invalid .vym file {}: {err}", path.display())),
        "mm" => import_freemind_mm(&String::from_utf8_lossy(&bytes), default_lang)
            .map(|doc| (doc, BTreeMap::new(), ViewMode::MindMap))
            .map_err(|err| format!("Invalid .mm file {}: {err}", path.display())),
        "odv" => OdvPackage::read_from_bytes(&bytes)
            .map(|pkg| (pkg.document, pkg.medias, ViewMode::Document))
            .map_err(|err| format!("Invalid .odv file {}: {err}", path.display())),
        "odt" => import_odt_bytes(&bytes, default_lang)
            .map(|doc| (doc, BTreeMap::new(), ViewMode::Document))
            .map_err(|err| format!("Invalid .odt file {}: {err}", path.display())),
        "docx" => import_docx_bytes(&bytes, default_lang)
            .map(|doc| (doc, BTreeMap::new(), ViewMode::Document))
            .map_err(|err| format!("Invalid .docx file {}: {err}", path.display())),
        _ => Ok((sample_document(), BTreeMap::new(), ViewMode::Document)),
    }
}

pub fn run() -> std::process::ExitCode {
    if std::env::var_os("LANG").is_none() {
        set_locale(Locale::Fr);
    }

    let path_arg = std::env::args().nth(1);
    let document_path = resolve_document_path(path_arg.as_deref());
    let (initial_doc, initial_medias, initial_view) = if let Some(path_str) = path_arg.as_deref() {
        match load_package_from_path(Path::new(path_str)) {
            Ok(loaded) => loaded,
            Err(err) => {
                eprintln!("{err}");
                return std::process::ExitCode::FAILURE;
            }
        }
    } else {
        (sample_document(), BTreeMap::new(), ViewMode::Document)
    };

    let event_loop = create_default_event_loop();
    let event_proxy = event_loop.create_proxy();
    let (proxy, receiver) = BlitzShellProxy::new(event_proxy.clone());
    let (dialog_tx, dialog_rx) = mpsc::channel();
    let (print_tx, print_rx) = mpsc::channel();

    let font_ctx = parley::FontContext::new();
    let tokens_sheet = UserAgentStylesheet::parse(TOKENS_CSS);
    let document_sheet = parse_document_stylesheet();
    let presentation_sheet = UserAgentStylesheet::parse(PRESENTATION_CSS);
    let mindmap_sheet = UserAgentStylesheet::parse(MINDMAP_CSS);
    let epub_sheet = UserAgentStylesheet::parse(EPUB_CSS);

    let media_store = Arc::new(RwLock::new(initial_medias.clone()));
    let media_net_provider = Arc::new(OdvMediaNetProvider {
        medias: Arc::clone(&media_store),
    });

    let mut editor = EditorState::with_medias(initial_doc, initial_medias);
    editor.set_view_mode(initial_view);
    if let Ok(checker) = SpellChecker::load_system(&editor.document().language) {
        editor.set_spell_checker(Some(Arc::new(checker)));
    }
    let initial_pages = if initial_view == ViewMode::Document {
        paginate_document(editor.document(), PaperFormat::A4)
    } else {
        Vec::new()
    };
    let initial_window =
        compute_page_window(0.0, 760.0, initial_pages.len(), PaperFormat::A4, None);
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
            inspector_row: 0,
            inspector_col: 0,
            confirm_banner: None,
            path_prompt: None,
            spreadsheet_airlock: None,
            status_message: None,
            document_path: document_path.as_deref(),
            document_page_window: initial_window,
        },
    );

    let ua_stylesheets = match initial_view {
        ViewMode::MindMap => vec![
            UserAgentStylesheet::default_sheet(),
            tokens_sheet.clone(),
            mindmap_sheet.clone(),
        ],
        ViewMode::Presentation => vec![
            UserAgentStylesheet::default_sheet(),
            tokens_sheet.clone(),
            presentation_sheet.clone(),
        ],
        ViewMode::Epub => vec![
            UserAgentStylesheet::default_sheet(),
            epub_sheet.clone(),
            tokens_sheet.clone(),
        ],
        _ => vec![
            UserAgentStylesheet::default_sheet(),
            tokens_sheet.clone(),
            document_sheet.clone(),
        ],
    };

    let doc = HtmlDocument::from_html(
        &html,
        DocumentConfig {
            base_url: Some("odv://local/".to_string()),
            net_provider: Some(media_net_provider.clone()),
            font_ctx: Some(font_ctx.clone()),
            ua_stylesheets,
            html_parser_provider: Some(Arc::new(blitz_html::HtmlProvider)),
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

    let initial_sig = pagination_signature(&initial_pages);
    let initial_touched = collect_touched_blocks(&editor);
    let mut app = OdvApp {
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
        inspector_row: 0,
        inspector_col: 0,
        last_inspector_block: None,
        media_store,
        media_net_provider,
        path_prompt: None,
        spreadsheet_airlock: None,
        editor,
        modifiers: Modifiers::default(),
        cursor_pos: (0.0, 0.0),
        is_dragging: false,
        autoscroll_next_tick: None,
        is_panning: false,
        pan_last_pos: (0.0, 0.0),
        last_click: None,
        font_ctx,
        autotexts: Arc::new(AutoTextCatalog::default_catalog()),
        tokens_sheet,
        document_sheet,
        presentation_sheet,
        mindmap_sheet,
        epub_sheet,
        clipboard: PersistentClipboard::new(),
        document_path,
        confirm_banner: None,
        status_message: None,
        dom_cache: DomSyncCache {
            last_chrome_fingerprint: 0,
            last_pagination_sig: initial_sig,
            last_page_window: initial_window,
            last_touched_blocks: initial_touched,
        },
    };
    app.dom_cache.last_chrome_fingerprint = app.current_chrome_fingerprint();

    if let Err(err) = event_loop.run_app(app) {
        eprintln!("Event loop error: {err}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
