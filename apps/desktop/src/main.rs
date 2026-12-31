#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../../../native/src/desktop_settings.rs"]
mod desktop_settings;
#[cfg(target_os = "macos")]
mod ducking;
#[path = "../../../native/src/playback_marker.rs"]
mod playback_marker;
mod runtime;
mod shell;
#[path = "../../../native/src/speech_profiles.rs"]
mod speech_profiles;
mod ui;
mod updater;

fn main() {
    #[cfg(feature = "visual-tests")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--render-fixtures")) {
        return ui::fixtures::render();
    }
    shell::run();
}
