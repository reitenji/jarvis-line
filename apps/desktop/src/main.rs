#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod runtime;
mod shell;
mod ui;
mod updater;

fn main() {
    #[cfg(feature = "visual-tests")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--render-fixtures")) {
        return ui::fixtures::render();
    }
    shell::run();
}
