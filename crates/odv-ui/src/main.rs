mod app;
mod chrome;
mod clipboard;
mod dialogs;
mod input;
mod print;

fn main() -> std::process::ExitCode {
    app::run()
}
