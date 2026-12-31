//! Windows CLI dispatch. The runtime and installer share the current user's
//! known folders; neither a system Python nor a shell wrapper is required.
#[path = "windows/management/agent.rs"]
mod agent;
mod auxiliary;
#[path = "windows/management/claude.rs"]
mod claude;
#[path = "windows/management/commands.rs"]
mod commands;
#[path = "setup_contract.rs"]
mod contract;
#[path = "windows/management/diagnostics.rs"]
mod diagnostics;
#[path = "windows/management/hooks.rs"]
mod hooks;
#[path = "windows/management/io.rs"]
pub(crate) mod io;
#[path = "windows/management/models.rs"]
pub(crate) mod models;
mod plugin;
pub(crate) mod runtime;
#[path = "windows/management/setup.rs"]
mod setup;
#[path = "windows/management/store.rs"]
pub(crate) mod store;
#[path = "windows/management/uninstall_data.rs"]
pub(crate) mod uninstall_data;
pub(crate) use crate::library::playback_check;
pub(crate) use crate::location::scratch::Job as AudioJob;
pub(crate) use crate::location::{logs as log_folder, runtime as runtime_folder};
#[path = "windows/management/voice_preferences.rs"]
mod voice_preferences;
use serde_json::Value;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::ExitCode,
};
pub fn profile_home() -> Result<PathBuf, String> {
    io::known(false)
}
pub fn load_config() -> Result<Value, String> {
    store::Paths::load()?.effective()
}
pub fn patch_config(v: &Value) -> Result<(), String> {
    crate::update_settings::validate_edit(v)?;
    store::Paths::load()?.save(v, None, false).map(|_| ())
}
pub fn plugin_event_unclaimed(event: &str) -> Result<bool, String> {
    plugin::unclaimed(event)
}
pub fn run(args: &[OsString], bin_dir: &Path) -> Option<ExitCode> {
    if let Some(code) = auxiliary::run(args) {
        return Some(code);
    }
    let words = args
        .iter()
        .map(|s| s.to_str())
        .collect::<Option<Vec<_>>>()?;
    if let Some(r) = commands::run(&words, bin_dir) {
        return Some(match r {
            Ok(n) => ExitCode::from(n),
            Err(e) => {
                eprintln!("Jarvis Line: {e}");
                ExitCode::FAILURE
            }
        });
    }
    runtime::run(args, bin_dir)
}
