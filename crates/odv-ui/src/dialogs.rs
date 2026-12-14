// Evaluation of `storytold/craft-libs` (`craft-dialogs`, crates/dialogs):
// `craft-dialogs` wraps `rfd` using `xdg-portal` (D-Bus `org.freedesktop.portal.FileChooser`).
// On lightweight X11 / antiX environments where `xdg-desktop-portal` is absent, `xdg-portal`
// fails or cancels silently, while enabling `rfd`'s `gtk3` feature would link `libgtk-3.so`
// into `odv-ui` (violating ARCHITECTURE.md §1.3 & §3: zero GTK/Qt dynamic dependencies).
//
// Therefore `odv-ui` implements an asynchronous out-of-process dialog runner (`std::thread::spawn`
// + `std::sync::mpsc` + `winit::event_loop::EventLoopProxy::wake_up()`) that invokes `zenity`,
// `kdialog`, or `yad` when available on `PATH`, and cleanly falls back to an inline non-blocking
// path prompt inside Blitz when none is installed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    OpenDocument,
    InsertMedia,
    SaveOdv,
    ExportPdf,
    ExportHtml,
    ExportEpub,
    ExportOdt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogRequest {
    pub kind: DialogKind,
    pub title: String,
    pub default_name: String,
    pub initial_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DialogOutcome {
    Selected { kind: DialogKind, path: PathBuf },
    Cancelled,
    Unavailable(DialogRequest),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogBackend {
    Zenity,
    Kdialog,
    Yad,
}

pub fn ensure_extension(path: PathBuf, ext: &str) -> PathBuf {
    let has_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|cur| cur.eq_ignore_ascii_case(ext));
    if has_ext {
        path
    } else {
        path.with_extension(ext)
    }
}

pub fn suggested_export_name(document_path: Option<&Path>, suffix: &str, ext: &str) -> String {
    let stem = document_path
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("document");
    format!("{stem}_{suffix}.{ext}")
}

pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let write_res = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Ok(dir) = std::fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub fn spawn_dialog<F>(request: DialogRequest, tx: mpsc::Sender<DialogOutcome>, wake_up: F)
where
    F: FnOnce() + Send + 'static,
{
    std::thread::spawn(move || {
        let outcome = run_blocking_dialog(request);
        let _ = tx.send(outcome);
        wake_up();
    });
}

fn run_blocking_dialog(request: DialogRequest) -> DialogOutcome {
    let Some(backend) = detect_backend() else {
        return DialogOutcome::Unavailable(request);
    };

    let (bin, args) = match backend {
        DialogBackend::Zenity => ("zenity", build_zenity_args(&request)),
        DialogBackend::Kdialog => ("kdialog", build_kdialog_args(&request)),
        DialogBackend::Yad => ("yad", build_yad_args(&request)),
    };

    let output = match Command::new(bin).args(&args).output() {
        Ok(out) => out,
        Err(_) => return DialogOutcome::Unavailable(request),
    };

    if !output.status.success() {
        return DialogOutcome::Cancelled;
    }

    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        return DialogOutcome::Cancelled;
    }

    let path = normalize_selected_path(request.kind, PathBuf::from(raw));
    DialogOutcome::Selected {
        kind: request.kind,
        path,
    }
}

pub fn normalize_selected_path(kind: DialogKind, path: PathBuf) -> PathBuf {
    match kind {
        DialogKind::OpenDocument | DialogKind::InsertMedia => path,
        DialogKind::SaveOdv => ensure_extension(path, "odv"),
        DialogKind::ExportPdf => ensure_extension(path, "pdf"),
        DialogKind::ExportHtml => ensure_extension(path, "html"),
        DialogKind::ExportEpub => ensure_extension(path, "epub"),
        DialogKind::ExportOdt => ensure_extension(path, "odt"),
    }
}

fn detect_backend() -> Option<DialogBackend> {
    if binary_exists("zenity") {
        Some(DialogBackend::Zenity)
    } else if binary_exists("kdialog") {
        Some(DialogBackend::Kdialog)
    } else if binary_exists("yad") {
        Some(DialogBackend::Yad)
    } else {
        None
    }
}

fn binary_exists(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(name).is_file())
}

fn suggested_path_arg(request: &DialogRequest) -> String {
    match &request.initial_dir {
        Some(dir) if !request.default_name.is_empty() => {
            dir.join(&request.default_name).display().to_string()
        }
        Some(dir) => format!("{}/", dir.display()),
        None => request.default_name.clone(),
    }
}

pub fn build_zenity_args(request: &DialogRequest) -> Vec<String> {
    let mut args = vec![
        "--file-selection".to_string(),
        format!("--title={}", request.title),
    ];
    match request.kind {
        DialogKind::OpenDocument => {
            args.push(
                "--file-filter=Documents (*.odv *.odt *.docx *.xlsx *.ods *.xmind *.mm *.vym) | *.odv *.odt *.docx *.xlsx *.ods *.xmind *.mm *.vym"
                    .to_string(),
            );
        }
        DialogKind::InsertMedia => {
            args.push(
                "--file-filter=Images (*.png *.jpg *.jpeg *.avif) | *.png *.jpg *.jpeg *.avif"
                    .to_string(),
            );
        }
        DialogKind::SaveOdv => {
            args.push("--save".to_string());
            args.push("--confirm-overwrite".to_string());
            args.push("--file-filter=Open Document View (*.odv) | *.odv".to_string());
        }
        DialogKind::ExportPdf => {
            args.push("--save".to_string());
            args.push("--confirm-overwrite".to_string());
            args.push("--file-filter=PDF (*.pdf) | *.pdf".to_string());
        }
        DialogKind::ExportHtml => {
            args.push("--save".to_string());
            args.push("--confirm-overwrite".to_string());
            args.push("--file-filter=HTML (*.html) | *.html".to_string());
        }
        DialogKind::ExportEpub => {
            args.push("--save".to_string());
            args.push("--confirm-overwrite".to_string());
            args.push("--file-filter=ePub 3 (*.epub) | *.epub".to_string());
        }
        DialogKind::ExportOdt => {
            args.push("--save".to_string());
            args.push("--confirm-overwrite".to_string());
            args.push("--file-filter=OpenDocument Text (*.odt) | *.odt".to_string());
        }
    }
    let filename = suggested_path_arg(request);
    if !filename.is_empty() {
        args.push(format!("--filename={filename}"));
    }
    args
}

pub fn build_kdialog_args(request: &DialogRequest) -> Vec<String> {
    let mode = match request.kind {
        DialogKind::OpenDocument | DialogKind::InsertMedia => "--getopenfilename",
        DialogKind::SaveOdv
        | DialogKind::ExportPdf
        | DialogKind::ExportHtml
        | DialogKind::ExportEpub
        | DialogKind::ExportOdt => "--getsavefilename",
    };
    let start = suggested_path_arg(request);
    let filter = match request.kind {
        DialogKind::OpenDocument => "*.odv *.odt *.docx *.xlsx *.ods *.xmind *.mm *.vym",
        DialogKind::InsertMedia => "*.png *.jpg *.jpeg *.avif",
        DialogKind::SaveOdv => "*.odv",
        DialogKind::ExportPdf => "*.pdf",
        DialogKind::ExportHtml => "*.html",
        DialogKind::ExportEpub => "*.epub",
        DialogKind::ExportOdt => "*.odt",
    };
    vec![
        "--title".to_string(),
        request.title.clone(),
        mode.to_string(),
        if start.is_empty() {
            ".".to_string()
        } else {
            start
        },
        filter.to_string(),
    ]
}

pub fn build_yad_args(request: &DialogRequest) -> Vec<String> {
    let mut args = vec!["--file".to_string(), format!("--title={}", request.title)];
    if !matches!(
        request.kind,
        DialogKind::OpenDocument | DialogKind::InsertMedia
    ) {
        args.push("--save".to_string());
        args.push("--confirm-overwrite".to_string());
    }
    let filename = suggested_path_arg(request);
    if !filename.is_empty() {
        args.push(format!("--filename={filename}"));
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensures_extensions_and_builds_backend_args() {
        assert_eq!(
            ensure_extension(PathBuf::from("/tmp/notes"), "odv"),
            PathBuf::from("/tmp/notes.odv")
        );
        assert_eq!(
            ensure_extension(PathBuf::from("/tmp/notes.ODV"), "odv"),
            PathBuf::from("/tmp/notes.ODV")
        );
        assert_eq!(
            suggested_export_name(Some(Path::new("/tmp/rapport.odv")), "a4", "pdf"),
            "rapport_a4.pdf"
        );

        let req = DialogRequest {
            kind: DialogKind::SaveOdv,
            title: "Save document".to_string(),
            default_name: "mon_doc.odv".to_string(),
            initial_dir: Some(PathBuf::from("/tmp")),
        };
        let z = build_zenity_args(&req);
        assert!(z.contains(&"--save".to_string()));
        assert!(z.contains(&"--filename=/tmp/mon_doc.odv".to_string()));

        let k = build_kdialog_args(&req);
        assert!(k.contains(&"--getsavefilename".to_string()));

        let y = build_yad_args(&req);
        assert!(y.contains(&"--save".to_string()));

        assert_eq!(
            normalize_selected_path(DialogKind::ExportEpub, PathBuf::from("/tmp/livre")),
            PathBuf::from("/tmp/livre.epub")
        );
        let epub_req = DialogRequest {
            kind: DialogKind::ExportEpub,
            title: "Export ePub".to_string(),
            default_name: "livre_book.epub".to_string(),
            initial_dir: Some(PathBuf::from("/tmp")),
        };
        let epub_z = build_zenity_args(&epub_req);
        assert!(epub_z.contains(&"--file-filter=ePub 3 (*.epub) | *.epub".to_string()));
        let epub_k = build_kdialog_args(&epub_req);
        assert!(epub_k.contains(&"--getsavefilename".to_string()));
        assert!(epub_k.contains(&"*.epub".to_string()));

        assert_eq!(
            normalize_selected_path(DialogKind::ExportOdt, PathBuf::from("/tmp/rapport")),
            PathBuf::from("/tmp/rapport.odt")
        );
        let odt_req = DialogRequest {
            kind: DialogKind::ExportOdt,
            title: "Export ODT".to_string(),
            default_name: "rapport_document.odt".to_string(),
            initial_dir: Some(PathBuf::from("/tmp")),
        };
        let odt_z = build_zenity_args(&odt_req);
        assert!(odt_z.contains(&"--save".to_string()));
        assert!(odt_z.contains(&"--file-filter=OpenDocument Text (*.odt) | *.odt".to_string()));
        let odt_k = build_kdialog_args(&odt_req);
        assert!(odt_k.contains(&"--getsavefilename".to_string()));
        assert!(odt_k.contains(&"*.odt".to_string()));

        assert_eq!(
            normalize_selected_path(DialogKind::InsertMedia, PathBuf::from("/tmp/photo.png")),
            PathBuf::from("/tmp/photo.png")
        );
        let media_req = DialogRequest {
            kind: DialogKind::InsertMedia,
            title: "Insert image".to_string(),
            default_name: String::new(),
            initial_dir: Some(PathBuf::from("/tmp")),
        };
        let media_z = build_zenity_args(&media_req);
        assert!(!media_z.contains(&"--save".to_string()));
        assert!(
            media_z
                .iter()
                .any(|a| a.contains("*.png") && a.contains("*.avif"))
        );
        let media_k = build_kdialog_args(&media_req);
        assert!(media_k.contains(&"--getopenfilename".to_string()));
        let media_y = build_yad_args(&media_req);
        assert!(!media_y.contains(&"--save".to_string()));
    }
}
