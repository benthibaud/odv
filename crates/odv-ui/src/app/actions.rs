use crate::dialogs::{DialogKind, normalize_selected_path};
use crate::input::{AppAction, ChromeAction, InspectorField, evaluate_quit_request};
use crate::print::{build_print_job, spawn_print_job};
use odv_core::ast::{BlockNode, NodeId, ViewMode};
use odv_core::commands::{Command, CommandOutcome, CommandRejection};
use odv_core::document_view::PaperFormat;
use odv_core::i18n::tr;
use odv_core::model::calc::Coord;
use odv_core::pdf::{export_document_pdf_with_medias, export_presentation_pdf};
use odv_core::presentation::{ScreenRatio, build_slides};
use odv_core::spreadsheet_import::{
    CalcPromotionConfig, ImportDestination, TableImportSelection, build_blocks_for_selections,
};
use std::path::PathBuf;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use super::{AirlockDestKind, OdvApp, next_view_mode};

impl OdvApp {
    pub(super) fn primary_window_id(&self) -> Option<WindowId> {
        self.inner.windows.keys().next().copied()
    }

    pub(super) fn reset_inspector_coords_if_block_changed(&mut self) {
        let active = self.editor.cursor().map(|c| c.block_id);
        if active != self.last_inspector_block {
            self.last_inspector_block = active;
            self.inspector_row = 0;
            self.inspector_col = 0;
            if let Some(field) = self.focused_inspector
                && !matches!(
                    field,
                    InspectorField::DocTitle
                        | InspectorField::DocAuthor
                        | InspectorField::DocLanguage
                )
            {
                self.focused_inspector = None;
            }
        }
    }

    pub(super) fn clamped_inspector_coords(&self) -> (usize, usize) {
        let Some(cur) = self.editor.cursor() else {
            return (0, 0);
        };
        let Some(blk) = self
            .editor
            .document()
            .blocks
            .iter()
            .find(|b| b.id() == cur.block_id)
        else {
            return (0, 0);
        };
        match blk {
            BlockNode::Table { headers, rows, .. } => {
                let r = if rows.is_empty() {
                    0
                } else {
                    self.inspector_row.min(rows.len() - 1)
                };
                let c_len = headers.len().max(rows.first().map_or(0, Vec::len));
                let c = if c_len == 0 {
                    0
                } else {
                    self.inspector_col.min(c_len - 1)
                };
                (r, c)
            }
            BlockNode::StructuredList { list, .. } => {
                let r = if list.records.is_empty() {
                    0
                } else {
                    self.inspector_row.min(list.records.len() - 1)
                };
                let c = if list.columns.is_empty() {
                    0
                } else {
                    self.inspector_col.min(list.columns.len() - 1)
                };
                (r, c)
            }
            BlockNode::Calc { model, .. } => {
                let r = if model.metrics.is_empty() {
                    0
                } else {
                    self.inspector_row.min(model.metrics.len() - 1)
                };
                let c_len = model.dimensions.first().map_or(0, |d| d.items.len());
                let c = if c_len == 0 {
                    0
                } else {
                    self.inspector_col.min(c_len - 1)
                };
                (r, c)
            }
            _ => (0, 0),
        }
    }

    pub(super) fn dispatch_command(
        &mut self,
        window_id: WindowId,
        command: Command,
    ) -> CommandOutcome {
        let outcome = self.editor.apply(command);
        self.reset_inspector_coords_if_block_changed();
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

    pub(super) fn inspector_field_value(&self, field: InspectorField) -> String {
        let doc = self.editor.document();
        let active = self
            .editor
            .cursor()
            .and_then(|c| doc.blocks.iter().find(|b| b.id() == c.block_id));
        let (row, col) = self.clamped_inspector_coords();
        match field {
            InspectorField::DocTitle => doc.title.clone(),
            InspectorField::DocAuthor => doc.author.clone(),
            InspectorField::DocLanguage => doc.language.clone(),
            InspectorField::BranchNote => {
                active.and_then(BlockNode::note).unwrap_or("").to_string()
            }
            InspectorField::PresenterNote => self
                .editor
                .cursor()
                .and_then(|c| doc.presenter_note(c.block_id))
                .unwrap_or("")
                .to_string(),
            InspectorField::MediaAlt => match active {
                Some(BlockNode::Media { alt, .. }) => alt.clone(),
                _ => String::new(),
            },
            InspectorField::MediaPaperUrl => match active {
                Some(BlockNode::Media { paper_url, .. }) => {
                    paper_url.as_deref().unwrap_or("").to_string()
                }
                _ => String::new(),
            },
            InspectorField::TableTitle => match active {
                Some(BlockNode::Table { title, .. }) => title.as_deref().unwrap_or("").to_string(),
                _ => String::new(),
            },
            InspectorField::TableHeader => match active {
                Some(BlockNode::Table { headers, .. }) => {
                    headers.get(col).cloned().unwrap_or_default()
                }
                _ => String::new(),
            },
            InspectorField::TableCell => match active {
                Some(BlockNode::Table { rows, .. }) => rows
                    .get(row)
                    .and_then(|r| r.get(col))
                    .cloned()
                    .unwrap_or_default(),
                _ => String::new(),
            },
            InspectorField::ListTitle => match active {
                Some(BlockNode::StructuredList { list, .. }) => list.title.clone(),
                _ => String::new(),
            },
            InspectorField::ListColLabel => match active {
                Some(BlockNode::StructuredList { list, .. }) => list
                    .columns
                    .get(col)
                    .map(|c| c.label.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            },
            InspectorField::ListCell => match active {
                Some(BlockNode::StructuredList { list, .. }) => list
                    .columns
                    .get(col)
                    .and_then(|c| list.records.get(row).map(|r| r.get(&c.id).as_text()))
                    .unwrap_or_default(),
                _ => String::new(),
            },
            InspectorField::CalcTitle => match active {
                Some(BlockNode::Calc { model, .. }) => model.title.clone(),
                _ => String::new(),
            },
            InspectorField::CalcMetricName => match active {
                Some(BlockNode::Calc { model, .. }) => model
                    .metrics
                    .get(row)
                    .map(|m| m.name.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            },
            InspectorField::CalcFormula => match active {
                Some(BlockNode::Calc { model, .. }) => model
                    .metrics
                    .get(row)
                    .and_then(|m| m.formula.clone())
                    .unwrap_or_default(),
                _ => String::new(),
            },
            InspectorField::CalcInputValue => match active {
                Some(BlockNode::Calc { model, .. }) => {
                    let Some(metric) = model.metrics.get(row) else {
                        return String::new();
                    };
                    let coord = if let Some(dim_name) = metric.dimensions.first()
                        && let Some(dim) = model.dimensions.iter().find(|d| &d.name == dim_name)
                        && let Some(item_name) = dim.items.get(col)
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
                _ => String::new(),
            },
        }
    }

    pub(super) fn apply_app_action(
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
                self.active_view = next_view_mode(self.active_view);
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
            AppAction::ExportOdt => self.open_dialog(window_id, DialogKind::ExportOdt),
            AppAction::PrintPdf => {
                if !self.print_pending {
                    let pdf_bytes = if self.active_view == ViewMode::Presentation {
                        export_presentation_pdf(self.editor.document(), self.screen_ratio)
                    } else {
                        export_document_pdf_with_medias(
                            self.editor.document(),
                            self.paper_format,
                            self.editor.medias(),
                        )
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
                    let slides = build_slides(self.editor.document());
                    if self.active_slide + 1 < slides.len() {
                        self.active_slide += 1;
                        if let Some(block_id) = slides[self.active_slide].first_block_id() {
                            self.editor.apply(Command::SetCursorAt {
                                block_id,
                                offset: 0,
                                extend_selection: false,
                            });
                        }
                        self.sync_dom(window_id);
                    }
                }
            }
            AppAction::PrevSlide => {
                if self.active_view == ViewMode::Presentation && self.active_slide > 0 {
                    let slides = build_slides(self.editor.document());
                    self.active_slide -= 1;
                    if let Some(slide) = slides.get(self.active_slide)
                        && let Some(block_id) = slide.first_block_id()
                    {
                        self.editor.apply(Command::SetCursorAt {
                            block_id,
                            offset: 0,
                            extend_selection: false,
                        });
                    }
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
            AppAction::InsertMediaDialog => {
                if self.active_view != ViewMode::Epub {
                    self.open_dialog(window_id, DialogKind::InsertMedia);
                }
            }
            AppAction::InsertTable => {
                if self.active_view != ViewMode::Epub {
                    self.inspector_open = true;
                    self.inspector_row = 0;
                    self.inspector_col = 0;
                    self.focused_inspector = Some(InspectorField::TableTitle);
                    self.dispatch_command(
                        window_id,
                        Command::InsertDefaultTable { title: tr("Table") },
                    );
                }
            }
            AppAction::InsertStructuredList => {
                if self.active_view != ViewMode::Epub {
                    self.inspector_open = true;
                    self.inspector_row = 0;
                    self.inspector_col = 0;
                    self.focused_inspector = Some(InspectorField::ListTitle);
                    self.dispatch_command(
                        window_id,
                        Command::InsertDefaultStructuredList {
                            title: tr("Structured List"),
                        },
                    );
                }
            }
            AppAction::InsertCalc => {
                if self.active_view != ViewMode::Epub {
                    self.inspector_open = true;
                    self.inspector_row = 0;
                    self.inspector_col = 0;
                    self.focused_inspector = Some(InspectorField::CalcTitle);
                    self.dispatch_command(
                        window_id,
                        Command::InsertDefaultCalc {
                            title: tr("Calculation"),
                        },
                    );
                }
            }
            AppAction::InspectorRowPrev => {
                let (row, col) = self.clamped_inspector_coords();
                self.inspector_row = row.saturating_sub(1);
                self.inspector_col = col;
                self.sync_dom(window_id);
            }
            AppAction::InspectorRowNext => {
                let (row, col) = self.clamped_inspector_coords();
                self.inspector_row = row + 1;
                self.inspector_col = col;
                let clamped = self.clamped_inspector_coords();
                self.inspector_row = clamped.0;
                self.sync_dom(window_id);
            }
            AppAction::InspectorColPrev => {
                let (row, col) = self.clamped_inspector_coords();
                self.inspector_row = row;
                self.inspector_col = col.saturating_sub(1);
                self.sync_dom(window_id);
            }
            AppAction::InspectorColNext => {
                let (row, col) = self.clamped_inspector_coords();
                self.inspector_row = row;
                self.inspector_col = col + 1;
                let clamped = self.clamped_inspector_coords();
                self.inspector_col = clamped.1;
                self.sync_dom(window_id);
            }
            AppAction::RemoveActiveRichRow => {
                let (row, _) = self.clamped_inspector_coords();
                let active = self.editor.cursor().and_then(|c| {
                    self.editor
                        .document()
                        .blocks
                        .iter()
                        .find(|b| b.id() == c.block_id)
                });
                let cmd = match active {
                    Some(BlockNode::Table { .. }) => {
                        Some(Command::RemoveActiveTableRow { index: row })
                    }
                    Some(BlockNode::StructuredList { .. }) => {
                        Some(Command::RemoveActiveListRecord { index: row })
                    }
                    _ => None,
                };
                if let Some(cmd) = cmd {
                    self.dispatch_command(window_id, cmd);
                    let clamped = self.clamped_inspector_coords();
                    self.inspector_row = clamped.0;
                    self.sync_dom(window_id);
                }
            }
            AppAction::RemoveActiveRichCol => {
                let (_, col) = self.clamped_inspector_coords();
                self.dispatch_command(window_id, Command::RemoveActiveTableColumn { index: col });
                let clamped = self.clamped_inspector_coords();
                self.inspector_col = clamped.1;
                self.sync_dom(window_id);
            }
            AppAction::CycleActiveListColType => {
                let (_, col) = self.clamped_inspector_coords();
                self.dispatch_command(window_id, Command::CycleActiveListColumnType { col });
            }
        }
    }

    pub(super) fn apply_chrome_action(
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
}
