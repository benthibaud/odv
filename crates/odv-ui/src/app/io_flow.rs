use crate::chrome::ConfirmBannerKind;
use crate::dialogs::{
    DialogKind, DialogOutcome, DialogRequest, spawn_dialog, suggested_export_name,
    write_bytes_atomic,
};
use crate::input::{InspectorField, QuitGuardAction};
use odv_core::ast::ViewMode;
use odv_core::commands::Command;
use odv_core::document_view::PaperFormat;
use odv_core::editor::EditorState;
use odv_core::i18n::tr;
use odv_core::odt::export_odt_bytes_with_medias;
use odv_core::pdf::{export_document_pdf_with_medias, export_presentation_pdf};
use odv_core::presentation::{ScreenRatio, export_standalone_html};
use odv_core::projection::epub::export_epub_bytes;
use odv_core::spell::SpellChecker;
use odv_core::spreadsheet_import::inspect_spreadsheet_bytes;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use super::{
    AirlockCandidateState, AirlockDestKind, OdvApp, PathPromptState, PendingAfterSave,
    SpreadsheetAirlockState, load_package_from_path, resolve_document_path,
};

impl OdvApp {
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

    pub(super) fn request_save(&mut self, window_id: WindowId, force_save_as: bool) -> bool {
        if !force_save_as && let Some(path) = self.document_path.clone() {
            let ok = self.save_to_path(&path);
            self.sync_dom(window_id);
            return ok;
        }
        self.open_dialog(window_id, DialogKind::SaveOdv);
        false
    }

    pub(super) fn open_dialog(&mut self, window_id: WindowId, kind: DialogKind) {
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
            DialogKind::InsertMedia => (tr("Insert image"), String::new()),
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
            DialogKind::ExportOdt => (
                tr("Export ODT"),
                suggested_export_name(self.document_path.as_deref(), "document", "odt"),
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

    pub(super) fn handle_dialog_outcome(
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

    pub(super) fn apply_selected_path(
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
                match load_package_from_path(&path) {
                    Ok((doc, medias, view)) => {
                        let next_path = resolve_document_path(path.to_str());
                        let mut editor = EditorState::with_medias(doc, medias);
                        editor.set_view_mode(view);
                        if let Ok(checker) = SpellChecker::load_system(&editor.document().language)
                        {
                            editor.set_spell_checker(Some(Arc::new(checker)));
                        }
                        self.editor = editor;
                        self.sync_media_store();
                        self.document_path = next_path;
                        self.active_view = view;
                        self.active_slide = 0;
                        self.focused_inspector = None;
                        self.inspector_row = 0;
                        self.inspector_col = 0;
                        self.last_inspector_block = None;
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
            DialogKind::InsertMedia => match std::fs::read(&path) {
                Ok(bytes) => {
                    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("media");
                    let media_id = self.editor.next_media_id(stem);
                    match self.editor.attach_media_bytes(&media_id, &bytes) {
                        Ok(_) => {
                            self.sync_media_store();
                            self.inspector_open = true;
                            self.focused_inspector = Some(InspectorField::MediaAlt);
                            let alt = path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or(&media_id)
                                .to_string();
                            self.status_message = Some(tr("Media inserted"));
                            self.dispatch_command(
                                window_id,
                                Command::InsertMedia {
                                    media_id,
                                    alt,
                                    paper_url: None,
                                },
                            );
                        }
                        Err(err) => {
                            self.status_message = Some(format!("{}: {err}", tr("Media error")));
                            self.sync_dom(window_id);
                        }
                    }
                }
                Err(err) => {
                    self.status_message = Some(format!("{}: {err}", tr("Media error")));
                    self.sync_dom(window_id);
                }
            },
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
                    export_document_pdf_with_medias(
                        self.editor.document(),
                        self.paper_format,
                        self.editor.medias(),
                    )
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
            DialogKind::ExportOdt => {
                match export_odt_bytes_with_medias(
                    self.editor.document(),
                    &BTreeMap::new(),
                    self.editor.medias(),
                ) {
                    Ok(odt_bytes) => match write_bytes_atomic(&path, &odt_bytes) {
                        Ok(()) => {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("export.odt");
                            self.status_message = Some(format!("{}: {name}", tr("Exported ODT")));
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

    pub(super) fn request_open_flow(&mut self, window_id: WindowId) {
        if self.editor.is_dirty() {
            self.confirm_banner = Some(ConfirmBannerKind::Open);
            self.sync_dom(window_id);
        } else {
            self.open_dialog(window_id, DialogKind::OpenDocument);
        }
    }

    pub(super) fn apply_quit_action(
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
}
