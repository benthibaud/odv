use odv_core::ast::{BreakTarget, ListReveal, SlideTransition, ViewMode, Visibility};
use odv_core::commands::Command;
use odv_core::i18n::tr;
use odv_core::presentation::ScreenRatio;
use odv_core::typo::AutoTextCatalog;
use std::sync::Arc;
use winit::keyboard::{Key, NamedKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitGuardAction {
    Continue,
    AskConfirmation,
    CancelConfirmation,
    SaveAndExit,
    ExitNow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorField {
    DocTitle,
    DocAuthor,
    DocLanguage,
    BranchNote,
    PresenterNote,
    MediaAlt,
    MediaPaperUrl,
    TableTitle,
    TableHeader,
    TableCell,
    ListTitle,
    ListColLabel,
    ListCell,
    CalcTitle,
    CalcMetricName,
    CalcFormula,
    CalcInputValue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectorEditOp {
    InsertText(String),
    Backspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppAction {
    RequestQuit,
    CycleView,
    SwitchView(ViewMode),
    OpenDialog,
    Save,
    SaveAs,
    ExportHtml,
    ExportPdf,
    ExportEpub,
    ExportOdt,
    PrintPdf,
    Copy,
    Paste,
    ToggleInspector,
    TogglePaperOrRatio,
    SetScreenRatio(ScreenRatio),
    TogglePresenterNotes,
    ToggleSpellCheck,
    NextSlide,
    PrevSlide,
    UnfocusInspector,
    FocusInspectorField(InspectorField),
    InsertMediaDialog,
    InsertTable,
    InsertStructuredList,
    InsertCalc,
    InspectorRowPrev,
    InspectorRowNext,
    InspectorColPrev,
    InspectorColNext,
    RemoveActiveRichRow,
    RemoveActiveRichCol,
    CycleActiveListColType,
}

#[derive(Debug, Clone)]
pub enum KeyOutcome {
    Core(Command),
    App(AppAction),
    InspectorEdit(InspectorEditOp),
    Ignored,
}

#[derive(Debug, Clone)]
pub enum ChromeAction {
    Core(Command),
    App(AppAction),
    QuitGuard(QuitGuardAction),
    PromptConfirm,
    PromptCancel,
    AirlockToggle(usize),
    AirlockCycleDest(usize),
    AirlockConfirm,
    AirlockCancel,
}

pub fn evaluate_quit_request(is_dirty: bool, confirm_quit: bool) -> QuitGuardAction {
    if confirm_quit {
        QuitGuardAction::CancelConfirmation
    } else if is_dirty {
        QuitGuardAction::AskConfirmation
    } else {
        QuitGuardAction::ExitNow
    }
}

pub fn evaluate_confirm_key(key: &Key, ctrl: bool) -> QuitGuardAction {
    match key {
        Key::Named(NamedKey::Escape) => QuitGuardAction::CancelConfirmation,
        Key::Character(ch) if ctrl && ch.eq_ignore_ascii_case("s") => QuitGuardAction::SaveAndExit,
        Key::Character(ch) if !ctrl && ch.eq_ignore_ascii_case("q") => QuitGuardAction::ExitNow,
        _ => QuitGuardAction::Continue,
    }
}

pub fn translate_key(
    key: &Key,
    text: Option<&str>,
    ctrl: bool,
    shift: bool,
    active_view: ViewMode,
    focused_inspector: Option<InspectorField>,
    autotexts: &Arc<AutoTextCatalog>,
) -> KeyOutcome {
    if focused_inspector.is_some() {
        return translate_inspector_key(key, text, ctrl, shift);
    }

    match key {
        Key::Named(NamedKey::Escape) => KeyOutcome::App(AppAction::RequestQuit),
        Key::Named(NamedKey::F2) => KeyOutcome::App(AppAction::CycleView),
        Key::Named(NamedKey::F3) => {
            if active_view == ViewMode::Epub {
                KeyOutcome::Ignored
            } else {
                KeyOutcome::Core(Command::TriggerAutoText {
                    catalog: Arc::clone(autotexts),
                })
            }
        }
        Key::Named(NamedKey::F4) => {
            if active_view == ViewMode::MindMap {
                KeyOutcome::Core(Command::ToggleHeadingCollapsed)
            } else {
                KeyOutcome::Ignored
            }
        }
        Key::Named(NamedKey::F5) => KeyOutcome::App(AppAction::TogglePaperOrRatio),
        Key::Named(NamedKey::F6) => KeyOutcome::App(AppAction::TogglePresenterNotes),
        Key::Named(NamedKey::F7) => KeyOutcome::App(AppAction::ToggleSpellCheck),
        Key::Named(NamedKey::F8) => KeyOutcome::App(AppAction::ToggleInspector),
        Key::Named(NamedKey::PageDown) => KeyOutcome::App(AppAction::NextSlide),
        Key::Named(NamedKey::PageUp) => KeyOutcome::App(AppAction::PrevSlide),
        Key::Named(NamedKey::Tab) => {
            if active_view == ViewMode::MindMap {
                KeyOutcome::Core(Command::AddMindMapChild {
                    default_title: tr("Sub-branch"),
                })
            } else {
                KeyOutcome::Ignored
            }
        }
        Key::Named(NamedKey::ArrowLeft) => KeyOutcome::Core(if ctrl {
            Command::MoveWordLeft {
                extend_selection: shift,
            }
        } else {
            Command::MoveLeft {
                extend_selection: shift,
            }
        }),
        Key::Named(NamedKey::ArrowRight) => KeyOutcome::Core(if ctrl {
            Command::MoveWordRight {
                extend_selection: shift,
            }
        } else {
            Command::MoveRight {
                extend_selection: shift,
            }
        }),
        Key::Named(NamedKey::Home) => KeyOutcome::Core(Command::MoveHome {
            extend_selection: shift,
        }),
        Key::Named(NamedKey::End) => KeyOutcome::Core(Command::MoveEnd {
            extend_selection: shift,
        }),
        Key::Named(NamedKey::Delete) => {
            if active_view == ViewMode::Epub {
                KeyOutcome::Ignored
            } else {
                KeyOutcome::Core(Command::DeleteForward)
            }
        }
        Key::Named(NamedKey::ArrowUp) => {
            KeyOutcome::Core(if ctrl && active_view == ViewMode::MindMap {
                Command::MoveActiveBranch { up: true }
            } else {
                Command::MoveUp { mode: active_view }
            })
        }
        Key::Named(NamedKey::ArrowDown) => {
            KeyOutcome::Core(if ctrl && active_view == ViewMode::MindMap {
                Command::MoveActiveBranch { up: false }
            } else {
                Command::MoveDown { mode: active_view }
            })
        }
        Key::Named(NamedKey::Backspace) => {
            if active_view == ViewMode::Epub {
                KeyOutcome::Ignored
            } else {
                KeyOutcome::Core(Command::Backspace)
            }
        }
        Key::Named(NamedKey::Enter) => {
            if active_view == ViewMode::Epub {
                KeyOutcome::Ignored
            } else {
                KeyOutcome::Core(if ctrl {
                    let target = if active_view == ViewMode::Presentation {
                        BreakTarget::Screen
                    } else {
                        BreakTarget::Print
                    };
                    Command::InsertPageBreak { target }
                } else if active_view == ViewMode::MindMap {
                    Command::AddMindMapSibling {
                        default_title: tr("New branch"),
                    }
                } else {
                    Command::SplitBlock
                })
            }
        }
        Key::Character(ch) if ctrl => translate_ctrl_char(ch.as_str(), shift, active_view),
        _ => {
            if !ctrl
                && active_view != ViewMode::Epub
                && let Some(s) = text
                && !s.is_empty()
                && !s.chars().all(char::is_control)
            {
                KeyOutcome::Core(Command::InsertTextWithTypo {
                    text: s.to_string(),
                })
            } else {
                KeyOutcome::Ignored
            }
        }
    }
}

fn translate_inspector_key(key: &Key, text: Option<&str>, ctrl: bool, shift: bool) -> KeyOutcome {
    match key {
        Key::Named(NamedKey::Escape | NamedKey::Enter) => {
            KeyOutcome::App(AppAction::UnfocusInspector)
        }
        Key::Named(NamedKey::F8) => KeyOutcome::App(AppAction::ToggleInspector),
        Key::Named(NamedKey::F2) => KeyOutcome::App(AppAction::CycleView),
        Key::Named(NamedKey::Backspace) => KeyOutcome::InspectorEdit(InspectorEditOp::Backspace),
        Key::Character(ch) if ctrl => match ch.as_str() {
            "o" | "O" => KeyOutcome::App(AppAction::OpenDialog),
            "s" | "S" if shift => KeyOutcome::App(AppAction::SaveAs),
            "s" | "S" => KeyOutcome::App(AppAction::Save),
            "e" | "E" if shift => KeyOutcome::App(AppAction::ExportEpub),
            "e" | "E" => KeyOutcome::App(AppAction::ExportHtml),
            "p" | "P" if shift => KeyOutcome::App(AppAction::PrintPdf),
            "p" | "P" => KeyOutcome::App(AppAction::ExportPdf),
            "i" | "I" if shift => KeyOutcome::App(AppAction::ToggleInspector),
            "z" | "Z" => KeyOutcome::Core(Command::Undo),
            "y" | "Y" => KeyOutcome::Core(Command::Redo),
            _ => KeyOutcome::Ignored,
        },
        _ => {
            if !ctrl
                && let Some(s) = text
                && !s.is_empty()
                && !s.chars().all(char::is_control)
            {
                KeyOutcome::InspectorEdit(InspectorEditOp::InsertText(s.to_string()))
            } else {
                KeyOutcome::Ignored
            }
        }
    }
}

fn translate_ctrl_char(ch: &str, shift: bool, active_view: ViewMode) -> KeyOutcome {
    let readonly = active_view == ViewMode::Epub;
    match ch {
        "a" | "A" => KeyOutcome::Core(if shift {
            Command::SelectAllInBlock
        } else {
            Command::SelectAllDocument
        }),
        "b" | "B" => {
            if readonly {
                KeyOutcome::Ignored
            } else {
                KeyOutcome::Core(Command::ToggleStrong)
            }
        }
        "i" | "I" => {
            if shift {
                KeyOutcome::App(AppAction::ToggleInspector)
            } else if readonly {
                KeyOutcome::Ignored
            } else {
                KeyOutcome::Core(Command::ToggleEmphasis)
            }
        }
        "o" | "O" => KeyOutcome::App(AppAction::OpenDialog),
        "s" | "S" => {
            if shift {
                KeyOutcome::App(AppAction::SaveAs)
            } else {
                KeyOutcome::App(AppAction::Save)
            }
        }
        "e" | "E" => {
            if shift {
                KeyOutcome::App(AppAction::ExportEpub)
            } else {
                KeyOutcome::App(AppAction::ExportHtml)
            }
        }
        "p" | "P" => {
            if shift {
                KeyOutcome::App(AppAction::PrintPdf)
            } else {
                KeyOutcome::App(AppAction::ExportPdf)
            }
        }
        "0" => {
            if readonly {
                KeyOutcome::Ignored
            } else {
                KeyOutcome::Core(Command::SetActiveBlockHeading { level: None })
            }
        }
        "1" | "2" | "3" | "4" | "5" => {
            if readonly {
                KeyOutcome::Ignored
            } else if let Ok(lvl) = ch.parse::<u8>() {
                KeyOutcome::Core(Command::SetActiveBlockHeading { level: Some(lvl) })
            } else {
                KeyOutcome::Ignored
            }
        }
        "z" | "Z" => KeyOutcome::Core(Command::Undo),
        "y" | "Y" => KeyOutcome::Core(Command::Redo),
        "c" | "C" => KeyOutcome::App(AppAction::Copy),
        "v" | "V" => {
            if readonly {
                KeyOutcome::Ignored
            } else {
                KeyOutcome::App(AppAction::Paste)
            }
        }
        _ => KeyOutcome::Ignored,
    }
}

pub fn translate_chrome_id(id: &str) -> Option<ChromeAction> {
    let action = match id {
        "odv-btn-open" => ChromeAction::App(AppAction::OpenDialog),
        "odv-btn-save" => ChromeAction::App(AppAction::Save),
        "odv-btn-save-as" => ChromeAction::App(AppAction::SaveAs),
        "odv-btn-export-pdf" => ChromeAction::App(AppAction::ExportPdf),
        "odv-btn-print" => ChromeAction::App(AppAction::PrintPdf),
        "odv-btn-export-html" => ChromeAction::App(AppAction::ExportHtml),
        "odv-btn-export-epub" => ChromeAction::App(AppAction::ExportEpub),
        "odv-btn-export-odt" => ChromeAction::App(AppAction::ExportOdt),
        "odv-btn-view-doc" => ChromeAction::App(AppAction::SwitchView(ViewMode::Document)),
        "odv-btn-view-mm" => ChromeAction::App(AppAction::SwitchView(ViewMode::MindMap)),
        "odv-btn-view-slide" => ChromeAction::App(AppAction::SwitchView(ViewMode::Presentation)),
        "odv-btn-view-epub" => ChromeAction::App(AppAction::SwitchView(ViewMode::Epub)),
        "odv-btn-bold" => ChromeAction::Core(Command::ToggleStrong),
        "odv-btn-italic" => ChromeAction::Core(Command::ToggleEmphasis),
        "odv-btn-undo" => ChromeAction::Core(Command::Undo),
        "odv-btn-redo" => ChromeAction::Core(Command::Redo),
        "odv-btn-inspector" | "odv-insp-close" => ChromeAction::App(AppAction::ToggleInspector),
        "odv-btn-format" => ChromeAction::App(AppAction::TogglePaperOrRatio),
        "odv-ratio-16x9" => ChromeAction::App(AppAction::SetScreenRatio(ScreenRatio::Desktop16x9)),
        "odv-ratio-portrait" => {
            ChromeAction::App(AppAction::SetScreenRatio(ScreenRatio::MobilePortrait))
        }
        "odv-trans-none" => ChromeAction::Core(Command::SetSlideTransition {
            transition: SlideTransition::None,
        }),
        "odv-trans-fade" => ChromeAction::Core(Command::SetSlideTransition {
            transition: SlideTransition::Fade,
        }),
        "odv-trans-push-left" => ChromeAction::Core(Command::SetSlideTransition {
            transition: SlideTransition::PushLeft,
        }),
        "odv-trans-push-up" => ChromeAction::Core(Command::SetSlideTransition {
            transition: SlideTransition::PushUp,
        }),
        "odv-trans-zoom-in" => ChromeAction::Core(Command::SetSlideTransition {
            transition: SlideTransition::ZoomIn,
        }),
        "odv-trans-uncover" => ChromeAction::Core(Command::SetSlideTransition {
            transition: SlideTransition::Uncover,
        }),
        "odv-trans-wipe" => ChromeAction::Core(Command::SetSlideTransition {
            transition: SlideTransition::Wipe,
        }),
        "odv-reveal-all" => ChromeAction::Core(Command::SetListReveal {
            reveal: ListReveal::AllAtOnce,
        }),
        "odv-reveal-fade-step" => ChromeAction::Core(Command::SetListReveal {
            reveal: ListReveal::FadeStep,
        }),
        "odv-reveal-slide-up" => ChromeAction::Core(Command::SetListReveal {
            reveal: ListReveal::SlideUpStep,
        }),
        "odv-reveal-highlight" => ChromeAction::Core(Command::SetListReveal {
            reveal: ListReveal::HighlightStep,
        }),
        "odv-btn-notes" => ChromeAction::App(AppAction::TogglePresenterNotes),
        "odv-btn-spell" => ChromeAction::App(AppAction::ToggleSpellCheck),
        "odv-insp-title" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::DocTitle))
        }
        "odv-insp-author" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::DocAuthor))
        }
        "odv-insp-lang" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::DocLanguage))
        }
        "odv-insp-lang-fr" => ChromeAction::Core(Command::SetDocumentLanguage {
            language: "fr".to_string(),
        }),
        "odv-insp-lang-en" => ChromeAction::Core(Command::SetDocumentLanguage {
            language: "en".to_string(),
        }),
        "odv-insp-branch-note" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::BranchNote))
        }
        "odv-insp-presenter-note" => ChromeAction::App(AppAction::FocusInspectorField(
            InspectorField::PresenterNote,
        )),
        "odv-btn-insert-media" => ChromeAction::App(AppAction::InsertMediaDialog),
        "odv-btn-insert-table" => ChromeAction::App(AppAction::InsertTable),
        "odv-btn-insert-list" => ChromeAction::App(AppAction::InsertStructuredList),
        "odv-btn-insert-calc" => ChromeAction::App(AppAction::InsertCalc),
        "odv-insp-media-alt" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::MediaAlt))
        }
        "odv-insp-media-url" => ChromeAction::App(AppAction::FocusInspectorField(
            InspectorField::MediaPaperUrl,
        )),
        "odv-insp-table-title" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::TableTitle))
        }
        "odv-insp-table-header" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::TableHeader))
        }
        "odv-insp-table-cell" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::TableCell))
        }
        "odv-table-add-row" => ChromeAction::Core(Command::AddActiveTableRow),
        "odv-table-del-row" => ChromeAction::App(AppAction::RemoveActiveRichRow),
        "odv-table-add-col" => ChromeAction::Core(Command::AddActiveTableColumn),
        "odv-table-del-col" => ChromeAction::App(AppAction::RemoveActiveRichCol),
        "odv-insp-list-title" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::ListTitle))
        }
        "odv-insp-list-col-label" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::ListColLabel))
        }
        "odv-insp-list-cell" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::ListCell))
        }
        "odv-list-add-record" => ChromeAction::Core(Command::AddActiveListRecord),
        "odv-list-del-record" => ChromeAction::App(AppAction::RemoveActiveRichRow),
        "odv-list-add-col" => ChromeAction::Core(Command::AddActiveListColumn),
        "odv-list-cycle-col-type" => ChromeAction::App(AppAction::CycleActiveListColType),
        "odv-insp-calc-title" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::CalcTitle))
        }
        "odv-insp-calc-metric-name" => ChromeAction::App(AppAction::FocusInspectorField(
            InspectorField::CalcMetricName,
        )),
        "odv-insp-calc-formula" => {
            ChromeAction::App(AppAction::FocusInspectorField(InspectorField::CalcFormula))
        }
        "odv-insp-calc-value" => ChromeAction::App(AppAction::FocusInspectorField(
            InspectorField::CalcInputValue,
        )),
        "odv-calc-add-metric" => ChromeAction::Core(Command::AddActiveCalcMetric),
        "odv-calc-add-formula" => ChromeAction::Core(Command::AddActiveCalcFormulaMetric),
        "odv-calc-add-dim-item" => ChromeAction::Core(Command::AddActiveCalcDimensionItem),
        "odv-insp-row-prev" => ChromeAction::App(AppAction::InspectorRowPrev),
        "odv-insp-row-next" => ChromeAction::App(AppAction::InspectorRowNext),
        "odv-insp-col-prev" => ChromeAction::App(AppAction::InspectorColPrev),
        "odv-insp-col-next" => ChromeAction::App(AppAction::InspectorColNext),
        "odv-vis-all" => ChromeAction::Core(Command::SetActiveBlockVisibility {
            visibility: Visibility::All,
        }),
        "odv-vis-only-print" => ChromeAction::Core(Command::SetActiveBlockVisibility {
            visibility: Visibility::OnlyPrint,
        }),
        "odv-vis-only-web" => ChromeAction::Core(Command::SetActiveBlockVisibility {
            visibility: Visibility::OnlyWeb,
        }),
        "odv-vis-only-epub" => ChromeAction::Core(Command::SetActiveBlockVisibility {
            visibility: Visibility::OnlyEpub,
        }),
        "odv-vis-only-slide" => ChromeAction::Core(Command::SetActiveBlockVisibility {
            visibility: Visibility::OnlySlide,
        }),
        "odv-vis-only-mindmap" => ChromeAction::Core(Command::SetActiveBlockVisibility {
            visibility: Visibility::OnlyMindMap,
        }),
        "odv-quit-save" => ChromeAction::QuitGuard(QuitGuardAction::SaveAndExit),
        "odv-quit-discard" => ChromeAction::QuitGuard(QuitGuardAction::ExitNow),
        "odv-quit-cancel" => ChromeAction::QuitGuard(QuitGuardAction::CancelConfirmation),
        "odv-prompt-confirm" => ChromeAction::PromptConfirm,
        "odv-prompt-cancel" => ChromeAction::PromptCancel,
        "odv-airlock-import" => ChromeAction::AirlockConfirm,
        "odv-airlock-cancel" => ChromeAction::AirlockCancel,
        _ => {
            if let Some(idx_str) = id.strip_prefix("odv-airlock-toggle-")
                && let Ok(idx) = idx_str.parse::<usize>()
            {
                return Some(ChromeAction::AirlockToggle(idx));
            }
            if let Some(idx_str) = id.strip_prefix("odv-airlock-dest-")
                && let Ok(idx) = idx_str.parse::<usize>()
            {
                return Some(ChromeAction::AirlockCycleDest(idx));
            }
            return None;
        }
    };
    Some(action)
}

#[cfg(test)]
pub fn inspector_edit_to_command(
    field: InspectorField,
    current_value: &str,
    op: InspectorEditOp,
) -> Option<Command> {
    inspector_edit_to_command_at(field, current_value, op, 0, 0)
}

pub fn inspector_edit_to_command_at(
    field: InspectorField,
    current_value: &str,
    op: InspectorEditOp,
    row: usize,
    col: usize,
) -> Option<Command> {
    let mut next = current_value.to_string();
    match op {
        InspectorEditOp::InsertText(text) => next.push_str(&text),
        InspectorEditOp::Backspace => {
            next.pop()?;
        }
    }
    let cmd = match field {
        InspectorField::DocTitle => Command::SetDocumentTitle { title: next },
        InspectorField::DocAuthor => Command::SetDocumentAuthor { author: next },
        InspectorField::DocLanguage => Command::SetDocumentLanguage { language: next },
        InspectorField::BranchNote => Command::SetActiveHeadingNote {
            note: (!next.trim().is_empty()).then_some(next),
        },
        InspectorField::PresenterNote => Command::SetActiveBlockPresenterNote {
            note: (!next.trim().is_empty()).then_some(next),
        },
        InspectorField::MediaAlt => Command::SetActiveMediaAlt { alt: next },
        InspectorField::MediaPaperUrl => Command::SetActiveMediaPaperUrl {
            paper_url: (!next.trim().is_empty()).then_some(next),
        },
        InspectorField::TableTitle => Command::SetActiveTableTitle {
            title: (!next.trim().is_empty()).then_some(next),
        },
        InspectorField::TableHeader => Command::SetActiveTableHeader { col, value: next },
        InspectorField::TableCell => Command::SetActiveTableCell {
            row,
            col,
            value: next,
        },
        InspectorField::ListTitle => Command::SetActiveListTitle { title: next },
        InspectorField::ListColLabel => Command::SetActiveListColumnLabel { col, label: next },
        InspectorField::ListCell => Command::SetActiveListCell {
            record: row,
            col,
            raw_value: next,
        },
        InspectorField::CalcTitle => Command::SetActiveCalcTitle { title: next },
        InspectorField::CalcMetricName => Command::RenameActiveCalcMetric {
            metric_idx: row,
            name: next,
        },
        InspectorField::CalcFormula => Command::SetActiveCalcMetricFormula {
            metric_idx: row,
            formula: (!next.trim().is_empty()).then_some(next),
        },
        InspectorField::CalcInputValue => Command::SetActiveCalcInputValue {
            metric_idx: row,
            item_idx: col,
            raw_value: next,
        },
    };
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_file_and_inspector_shortcuts() {
        let catalog = Arc::new(AutoTextCatalog::default_catalog());

        assert!(matches!(
            translate_key(
                &Key::Character("o".into()),
                None,
                true,
                false,
                ViewMode::Document,
                None,
                &catalog
            ),
            KeyOutcome::App(AppAction::OpenDialog)
        ));
        assert!(matches!(
            translate_key(
                &Key::Character("s".into()),
                None,
                true,
                false,
                ViewMode::Document,
                None,
                &catalog
            ),
            KeyOutcome::App(AppAction::Save)
        ));
        assert!(matches!(
            translate_key(
                &Key::Character("S".into()),
                None,
                true,
                true,
                ViewMode::Document,
                None,
                &catalog
            ),
            KeyOutcome::App(AppAction::SaveAs)
        ));
        assert!(matches!(
            translate_key(
                &Key::Character("e".into()),
                None,
                true,
                false,
                ViewMode::Document,
                None,
                &catalog
            ),
            KeyOutcome::App(AppAction::ExportHtml)
        ));
        assert!(matches!(
            translate_key(
                &Key::Character("p".into()),
                None,
                true,
                false,
                ViewMode::Document,
                None,
                &catalog
            ),
            KeyOutcome::App(AppAction::ExportPdf)
        ));
        assert!(matches!(
            translate_key(
                &Key::Character("P".into()),
                None,
                true,
                true,
                ViewMode::Document,
                None,
                &catalog
            ),
            KeyOutcome::App(AppAction::PrintPdf)
        ));
        assert!(matches!(
            translate_key(
                &Key::Named(NamedKey::F8),
                None,
                false,
                false,
                ViewMode::Document,
                None,
                &catalog
            ),
            KeyOutcome::App(AppAction::ToggleInspector)
        ));
    }

    #[test]
    fn translates_chrome_ids_and_inspector_edits_to_core_commands() {
        assert!(matches!(
            translate_chrome_id("odv-vis-only-print"),
            Some(ChromeAction::Core(Command::SetActiveBlockVisibility {
                visibility: Visibility::OnlyPrint
            }))
        ));
        assert!(matches!(
            translate_chrome_id("odv-btn-inspector"),
            Some(ChromeAction::App(AppAction::ToggleInspector))
        ));
        assert!(matches!(
            translate_chrome_id("odv-btn-print"),
            Some(ChromeAction::App(AppAction::PrintPdf))
        ));
        assert!(matches!(
            translate_chrome_id("odv-insp-presenter-note"),
            Some(ChromeAction::App(AppAction::FocusInspectorField(
                InspectorField::PresenterNote
            )))
        ));

        let cmd = inspector_edit_to_command(
            InspectorField::DocAuthor,
            "Ada",
            InspectorEditOp::InsertText("!".into()),
        );
        assert!(matches!(
            cmd,
            Some(Command::SetDocumentAuthor { ref author }) if author == "Ada!"
        ));

        assert!(matches!(
            translate_chrome_id("odv-ratio-portrait"),
            Some(ChromeAction::App(AppAction::SetScreenRatio(
                ScreenRatio::MobilePortrait
            )))
        ));
        assert!(matches!(
            translate_chrome_id("odv-trans-push-up"),
            Some(ChromeAction::Core(Command::SetSlideTransition {
                transition: SlideTransition::PushUp
            }))
        ));
        assert!(matches!(
            translate_chrome_id("odv-reveal-slide-up"),
            Some(ChromeAction::Core(Command::SetListReveal {
                reveal: ListReveal::SlideUpStep
            }))
        ));
    }

    #[test]
    fn dirty_quit_guard_transitions() {
        assert_eq!(
            evaluate_quit_request(false, false),
            QuitGuardAction::ExitNow
        );
        assert_eq!(
            evaluate_quit_request(true, false),
            QuitGuardAction::AskConfirmation
        );
        assert_eq!(
            evaluate_quit_request(true, true),
            QuitGuardAction::CancelConfirmation
        );
        assert_eq!(
            evaluate_confirm_key(&Key::Named(NamedKey::Escape), false),
            QuitGuardAction::CancelConfirmation
        );
        assert_eq!(
            evaluate_confirm_key(&Key::Character("s".into()), true),
            QuitGuardAction::SaveAndExit
        );
        assert_eq!(
            evaluate_confirm_key(&Key::Character("q".into()), false),
            QuitGuardAction::ExitNow
        );
    }

    #[test]
    fn epub_view_chrome_and_readonly_key_guard() {
        let catalog = Arc::new(AutoTextCatalog::default_catalog());
        assert!(matches!(
            translate_chrome_id("odv-btn-view-epub"),
            Some(ChromeAction::App(AppAction::SwitchView(ViewMode::Epub)))
        ));
        assert!(matches!(
            translate_chrome_id("odv-btn-export-odt"),
            Some(ChromeAction::App(AppAction::ExportOdt))
        ));

        assert!(matches!(
            translate_key(
                &Key::Character("a".into()),
                Some("a"),
                false,
                false,
                ViewMode::Epub,
                None,
                &catalog,
            ),
            KeyOutcome::Ignored
        ));
        assert!(matches!(
            translate_key(
                &Key::Named(NamedKey::Backspace),
                None,
                false,
                false,
                ViewMode::Epub,
                None,
                &catalog,
            ),
            KeyOutcome::Ignored
        ));
        assert!(matches!(
            translate_key(
                &Key::Named(NamedKey::Enter),
                None,
                false,
                false,
                ViewMode::Epub,
                None,
                &catalog,
            ),
            KeyOutcome::Ignored
        ));
        assert!(matches!(
            translate_key(
                &Key::Named(NamedKey::F2),
                None,
                false,
                false,
                ViewMode::Epub,
                None,
                &catalog,
            ),
            KeyOutcome::App(AppAction::CycleView)
        ));
        assert!(matches!(
            translate_key(
                &Key::Character("s".into()),
                None,
                true,
                false,
                ViewMode::Epub,
                None,
                &catalog,
            ),
            KeyOutcome::App(AppAction::Save)
        ));
    }

    #[test]
    fn translates_rich_block_chrome_ids_and_inspector_edits() {
        assert!(matches!(
            translate_chrome_id("odv-btn-insert-media"),
            Some(ChromeAction::App(AppAction::InsertMediaDialog))
        ));
        assert!(matches!(
            translate_chrome_id("odv-btn-insert-table"),
            Some(ChromeAction::App(AppAction::InsertTable))
        ));
        assert!(matches!(
            translate_chrome_id("odv-btn-insert-list"),
            Some(ChromeAction::App(AppAction::InsertStructuredList))
        ));
        assert!(matches!(
            translate_chrome_id("odv-btn-insert-calc"),
            Some(ChromeAction::App(AppAction::InsertCalc))
        ));
        assert!(matches!(
            translate_chrome_id("odv-table-add-row"),
            Some(ChromeAction::Core(Command::AddActiveTableRow))
        ));
        assert!(matches!(
            translate_chrome_id("odv-list-cycle-col-type"),
            Some(ChromeAction::App(AppAction::CycleActiveListColType))
        ));
        assert!(matches!(
            translate_chrome_id("odv-calc-add-formula"),
            Some(ChromeAction::Core(Command::AddActiveCalcFormulaMetric))
        ));

        assert!(matches!(
            inspector_edit_to_command_at(
                InspectorField::TableCell,
                "10",
                InspectorEditOp::InsertText("5".into()),
                1,
                0
            ),
            Some(Command::SetActiveTableCell {
                row: 1,
                col: 0,
                value
            }) if value == "105"
        ));
        assert!(matches!(
            inspector_edit_to_command_at(
                InspectorField::CalcFormula,
                "A",
                InspectorEditOp::Backspace,
                2,
                0
            ),
            Some(Command::SetActiveCalcMetricFormula {
                metric_idx: 2,
                formula: None
            })
        ));
    }
}
