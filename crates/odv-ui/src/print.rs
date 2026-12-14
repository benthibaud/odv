use std::sync::mpsc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrintOutcome {
    Submitted(String),
    Failed(String),
}

pub fn build_print_job(title: &str, printer: Option<String>) -> craft_print::Job {
    let job_title = if title.trim().is_empty() {
        "Open Document View".to_string()
    } else {
        title.trim().to_string()
    };
    craft_print::Job {
        printer,
        copies: 1,
        collate: true,
        scaling: craft_print::Scaling::Exact,
        title: job_title,
        ..craft_print::Job::default()
    }
}

pub fn spawn_print_job(
    pdf_bytes: Vec<u8>,
    job: craft_print::Job,
    tx: mpsc::Sender<PrintOutcome>,
    wake: impl FnOnce() + Send + 'static,
) {
    let thread_tx = tx.clone();
    let spawn_res = std::thread::Builder::new()
        .name("odv-print".to_string())
        .spawn(move || {
            let outcome = if craft_print::backend().is_none() {
                PrintOutcome::Failed("No print spooler available".to_string())
            } else {
                match craft_print::submit(&pdf_bytes, &job) {
                    Ok(receipt) => PrintOutcome::Submitted(receipt),
                    Err(err) => PrintOutcome::Failed(err.to_string()),
                }
            };
            let _ = thread_tx.send(outcome);
            wake();
        });

    if let Err(err) = spawn_res {
        let _ = tx.send(PrintOutcome::Failed(err.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_cups_print_job_with_exact_scaling() {
        let job = build_print_job("  Rapport Annuel  ", Some("Office_Printer".into()));
        assert_eq!(job.title, "Rapport Annuel");
        assert_eq!(job.printer.as_deref(), Some("Office_Printer"));
        assert_eq!(job.copies, 1);
        assert!(job.collate);
        assert_eq!(job.scaling, craft_print::Scaling::Exact);

        let fallback = build_print_job("   ", None);
        assert_eq!(fallback.title, "Open Document View");
    }

    #[test]
    fn command_preview_uses_cups_lp_on_unix() {
        let job = build_print_job("Doc ODV", None);
        let args =
            craft_print::command_preview(&job).expect("command preview must succeed on Linux");
        if cfg!(all(unix, not(target_arch = "wasm32"))) {
            assert_eq!(args.first().map(String::as_str), Some("lp"));
            assert!(args.windows(2).any(|w| w == ["-t", "Doc ODV"]));
            assert!(args.iter().any(|a| a == "print-scaling=none"));
        }
    }
}
