mod controls;
#[cfg(feature = "visual-tests")]
pub(crate) mod fixtures;
mod frame;
mod icons;
mod keyboard;
mod library;
mod motion;
mod pages;
mod preferences;
mod state;
mod theme;

use crate::{
    runtime::{self, Action, Assistant},
    shell,
};
use gpui::{ClipboardItem, Context, PathPromptOptions, Window, prelude::*};
use serde_json::{Value, json};
use state::{Draft, Page, setup_defaults, setup_request};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Form {
    Filter,
    Profile,
    Settings,
    Voice,
    Integrations,
    Setup,
}
#[derive(Debug, Clone)]
enum Intent {
    Snooze(u32),
    Silence,
    Project(usize, preferences::ProjectEdit),
    Browse(preferences::Choice),
    Export,
    Import,
    Navigate(Page),
    LibraryTab(bool),
    ToggleFilters,
    LibraryBack,
    ImportVoice,
    Reveal(std::path::PathBuf),
    CancelDownload,
    Run(Action),
    Select(Form, &'static str, Value),
    ShowOptions(Form, &'static str, &'static str, Vec<Value>),
    Cancel,
    Save,
    Revert,
    Confirm(String, String, Action),
    Approve,
    AcceptLicense,
    FinishSetup,
    CopySetup,
    ChooseFile(bool),
    PasteCommand,
    Link(&'static str),
    Taskbar,
    Settings,
    Close,
    Zoom,
    Quit,
}
enum Overlay {
    Options(keyboard::Picker),
    Confirm(String, String, Action),
}
#[derive(Default)]
pub struct Desktop {
    pub(crate) shortcut_busy: bool,
    quick: bool,
    palette: theme::Palette,
    animate_wave: bool,
    page: Page,
    info: Value,
    prefs: Draft,
    integrations: Draft,
    library: library::Library,
    voices: Value,
    voice: Draft,
    setup: Value,
    instructions: String,
    accepted_license: bool,
    diagnostic: Value,
    storage: Value,
    devices: Value,
    release: Value,
    overlay: Option<Overlay>,
    keyboard: keyboard::Keyboard,
    pending: Option<Action>,
    queued: Option<Action>,
    notice: String,
    error: bool,
    inspect_failed: bool,
    online: bool,
}
impl Desktop {
    pub(crate) fn sync_snapshot(&mut self, data: Value, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            self.received(Action::Inspect, data, cx);
            cx.notify();
        }
    }
    pub(crate) fn set_speaking(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.online && (self.info["status"]["speaking"] == true) != active {
            self.info["status"]["speaking"] = active.into();
            cx.notify();
        }
    }
    pub fn new(quick: bool, cx: &mut Context<Self>) -> Self {
        let mut app = Self {
            quick,
            ..Default::default()
        };
        app.dispatch(Action::Inspect, cx);
        app
    }
    fn running(&self) -> bool {
        self.info["status"]["watcher"]["ok"] == true
    }
    fn status(&self) -> &'static str {
        if !self.online {
            if self.pending.is_some() {
                "Connecting"
            } else {
                "Offline"
            }
        } else if self.info["current"]["snooze_until_ms"]
            .as_u64()
            .unwrap_or(0)
            > runtime::millis()
        {
            "Paused"
        } else if self.running() {
            "Listening"
        } else {
            "Stopped"
        }
    }
    fn busy(&self) -> bool {
        self.queued.is_some()
            || !matches!(
                self.pending,
                None | Some(Action::Inspect | Action::Maintenance)
            )
    }
    fn refresh_action(&self) -> Action {
        if !self.online {
            return Action::Inspect;
        }
        match self.page {
            Page::Integrations => Action::Integrations,
            Page::Voice => Action::Devices,
            Page::Models => Action::VoiceOptions,
            Page::Library => Action::Library(json!({"op":"list"})),
            Page::Storage => Action::Storage(false),
            Page::Reliability => Action::Diagnostics,
            _ => Action::Inspect,
        }
    }
    fn claude_opt_in(&self) -> bool {
        self.integrations.before["claude"]["enabled"] != true
            && self.integrations.values["claude"]["enabled"] == true
    }
    pub(crate) fn message(&mut self, msg: impl Into<String>, error: bool) {
        self.notice = msg.into();
        self.error = error;
    }
    fn missing_model(&self) -> Option<&'static str> {
        let model = match self.setup["tts"].as_str()? {
            "piper" => "piper",
            "kokoro" => "kokoro",
            _ => return None,
        };
        self.info["backend_options"]
            .as_array()?
            .iter()
            .find(|v| v["id"] == model && v["requires_install"] == true && v["ready"] != true)
            .map(|_| model)
    }
    fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.overlay = None;
        self.message("", false);
        if self.library.profile.dirty() {
            self.message("Apply or revert your voice profile first.", true);
            return;
        }
        if page == Page::Library && (self.prefs.dirty() || self.voice.dirty()) {
            self.message(
                "Apply or revert your changes before opening the library.",
                true,
            );
            return;
        }
        if matches!(page, Page::Models | Page::Library) && self.info["config_exists"] != true {
            self.message(
                "Complete Setup Assistant before managing voice packages.",
                true,
            );
            return;
        }
        if page == Page::Models
            && ["tts", "line_language"]
                .iter()
                .any(|&key| self.prefs.values[key] != self.info["current"][key])
        {
            self.message(
                "Apply or revert your engine and language changes first.",
                true,
            );
            return;
        }
        if page == Page::Setup && self.page != Page::Review {
            if self.prefs.dirty() || self.integrations.dirty() || self.voice.dirty() {
                self.message("Apply or revert your changes before starting setup.", true);
                return;
            }
            self.setup = setup_defaults(&self.info["current"]);
            self.accepted_license = false;
        }
        self.library.close_detail();
        self.page = page;
        let action = self.refresh_action();
        if action != Action::Inspect {
            self.dispatch(action, cx);
        }
    }
    fn form(&self, form: Form) -> &Value {
        match form {
            Form::Settings => &self.prefs.values,
            Form::Voice => &self.voice.values,
            Form::Filter => &self.library.filter,
            Form::Profile => &self.library.profile.values,
            Form::Integrations => &self.integrations.values,
            Form::Setup => &self.setup,
        }
    }
    fn select(&mut self, form: Form, key: &str, value: Value) {
        self.overlay = None;
        if matches!(form, Form::Settings | Form::Setup)
            && matches!(key, "tts" | "line_language")
            && self.form(form)[key] != value
        {
            if self.voice.dirty() {
                self.message("Apply or revert your changes in Voice options first.", true);
                return;
            }
            if (key == "line_language"
                && value != "English"
                && runtime::local_voice(&self.form(form)["tts"]))
                || (key == "tts"
                    && runtime::local_voice(&value)
                    && self.form(form)["line_language"] != "English")
            {
                self.message(
                    "These local packages are English only. Select a system or custom voice first.",
                    true,
                );
                return;
            }
        }
        let target = match form {
            Form::Settings => &mut self.prefs.values,
            Form::Voice => &mut self.voice.values,
            Form::Filter => &mut self.library.filter,
            Form::Profile => &mut self.library.profile.values,
            Form::Integrations => &mut self.integrations.values,
            Form::Setup => {
                if key == "agent_target" && self.setup[key] != value {
                    for assistant in [Assistant::Codex, Assistant::Claude, Assistant::Antigravity] {
                        self.setup[assistant.hook_key()] = false.into();
                    }
                }
                if key == "tts" || key == "line_language" {
                    self.accepted_license = false;
                }
                &mut self.setup
            }
        };
        if let Some((name, field)) = key.split_once('/') {
            target[name][field] = value;
        } else {
            target[key] = value;
        }
        self.message("", false);
    }
    fn pick(&mut self, project: bool, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: !project,
            directories: project,
            multiple: false,
            prompt: Some(
                if project {
                    "Choose project"
                } else {
                    "Choose executable"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = selection.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        if project {
                            this.setup["project_path"] = json!(paths[0]);
                        } else {
                            this.prefs.values["command_editor"] =
                                json!(json!([paths[0], "{text}"]).to_string());
                        }
                    }
                    Ok(Ok(_)) => return,
                    _ => this.message("Could not open the system file picker. Try again.", true),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn handle(&mut self, event: Intent, window: &mut Window, cx: &mut Context<Self>) {
        use Intent::*;
        let had_overlay = self.overlay.is_some();
        match event {
            Close => {
                shell::close(window, cx);
                return;
            }
            Settings => {
                shell::settings(cx);
                return;
            }
            Zoom => {
                window.zoom_window();
                return;
            }
            Quit => {
                shell::quit(cx);
                return;
            }
            Silence => self.interrupt(None, cx),
            Snooze(minutes) => self.interrupt(Some(minutes), cx),
            Cancel => {
                self.overlay = None;
                self.message("", false)
            }
            Link(url) => cx.open_url(url),
            CancelDownload => {
                if let Some(transfer) = &self.library.transfer {
                    transfer.cancel();
                }
            }
            _ if self.busy() => {
                return;
            }
            Navigate(page) => self.show_page(page, cx),
            Browse(kind) => self.browse(kind, cx),
            Project(index, edit) => self.edit_project(index, edit),
            Export => self.export(cx),
            Import => self.browse(preferences::Choice::Import, cx),
            Taskbar => {
                if let Err(e) = shell::set_taskbar(!shell::shows_taskbar(cx), window, cx) {
                    self.message(e, true);
                }
            }
            Run(a) => self.dispatch(a, cx),
            ToggleFilters => {
                self.library.show_filters = !self.library.show_filters;
                self.library.filter = json!({});
            }
            LibraryTab(store) => {
                self.library.show_filters = false;
                self.library.catalog = store;
                self.library.filter = json!({});
                self.message("", false);
            }
            LibraryBack => {
                if self.library.profile.dirty() {
                    self.message("Apply or revert profile changes first.", true);
                } else {
                    self.library.close_detail();
                    self.message("", false);
                }
            }
            ImportVoice => self.import_voice(cx),
            Reveal(path) => cx.reveal_path(&path),
            Select(form, key, value) => self.select(
                form,
                key,
                if key == "output_device" && value.is_object() {
                    value["id"].clone()
                } else {
                    value
                },
            ),
            ShowOptions(form, key, name, options) => {
                let current = controls::get(self.form(form), key);
                let current = if key == "output_device" {
                    options
                        .iter()
                        .find(|v| &v["id"] == current)
                        .unwrap_or(current)
                } else {
                    current
                }
                .clone();
                if let Some(picker) = keyboard::Picker::new(form, key, name, options, &current) {
                    self.overlay = Some(Overlay::Options(picker));
                }
            }
            Confirm(_, _, Action::InstallUpdate(_))
                if self.prefs.dirty() || self.integrations.dirty() || self.voice.dirty() =>
            {
                self.message(
                    "Apply or revert all outstanding changes before installing.",
                    true,
                );
            }
            Confirm(_, _, Action::Connect(..)) if self.integrations.dirty() => {
                self.message("Apply or revert your integration changes first.", true);
            }
            Confirm(title, body, action) => {
                self.overlay = Some(Overlay::Confirm(title, body, action))
            }
            Approve => {
                if let Some(Overlay::Confirm(_, _, a)) = self.overlay.take() {
                    self.dispatch(a, cx)
                }
            }
            Save if self.page == Page::Integrations => {
                let action = Action::SaveIntegrations(self.integrations.patch());
                if self.claude_opt_in() {
                    self.overlay = Some(Overlay::Confirm(
                        "Enable Claude Code?".into(),
                        "Allow Jarvis Line to speak eligible updates from local Claude Code sessions. This setting does not install hooks.".into(),
                        action,
                    ));
                } else {
                    self.dispatch(action, cx);
                }
            }
            Save if self.page == Page::Library => {
                if self.library.profile.dirty() {
                    self.dispatch(self.library.profile_action("settings"), cx);
                }
            }
            Save if self.page == Page::Models => {
                let mut data = self.voice.patch();
                data["tts"] = self.voices["tts"].clone();
                self.dispatch(Action::SaveVoice(data), cx)
            }
            Save => self.dispatch(Action::Save(self.prefs.patch()), cx),
            Revert => {
                if self.page == Page::Integrations {
                    self.integrations.revert()
                } else if self.page == Page::Library {
                    self.library.profile.revert()
                } else if self.page == Page::Models {
                    self.voice.revert()
                } else {
                    self.prefs.revert()
                }
                self.message("Changes reverted.", false);
            }
            AcceptLicense => self.accepted_license = !self.accepted_license,
            FinishSetup => {
                match setup_request(&self.setup, self.missing_model(), self.accepted_license) {
                    Ok(data) if data["install_claude_hook"] == true => {
                        self.overlay=Some(Overlay::Confirm(
                            "Connect Claude Code?".into(),
                            "Register hooks for this account and allow Jarvis Line to read local sessions in ~/.claude/projects for spoken updates. The instruction scope only determines where to paste CLAUDE.md instructions.".into(),
                            Action::Setup(data),
                        ));
                    }
                    Ok(data) if data["install_antigravity_hook"] == true => {
                        self.overlay=Some(Overlay::Confirm(
                            "Connect Antigravity?".into(),
                            "Add Jarvis hooks for this account and allow Jarvis Line to read the newest reply from local Antigravity conversation logs in ~/.gemini for spoken updates.".into(),
                            Action::Setup(data),
                        ));
                    }
                    Ok(data) => self.dispatch(Action::Setup(data), cx),
                    Err(e) => self.message(e, true),
                }
            }
            CopySetup => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.instructions.clone()));
                self.message("Instructions copied.", false);
            }
            ChooseFile(project) => self.pick(project, cx),
            PasteCommand => {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|c| c.text())
                    .unwrap_or_default();
                match serde_json::from_str::<Vec<String>>(&text){
                    Ok(args) if args.first().is_some_and(|s|std::path::Path::new(s).is_absolute()) && args.iter().skip(1).any(|s|s.contains("{text}") || s.contains("{text_json}"))=>{
                        self.select(Form::Settings,"command_editor",json!(json!(args).to_string()));
                    }
                    _=>self.message("Paste a JSON array with an absolute executable path and a {text} argument.",true),
                }
            }
        }
        if had_overlay != self.overlay.is_some() {
            self.keyboard
                .changed_overlay(self.overlay.is_some(), window, cx);
        }
        cx.notify();
    }
    pub fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        use Action::*;
        if self.pending.is_some() {
            if matches!(action, Inspect | Maintenance) {
                return;
            }
            if matches!(self.pending, Some(Inspect | Maintenance)) && self.queued.is_none() {
                self.queued = Some(action);
                cx.notify();
                return;
            }
            self.message("Please wait for the current operation.", true);
            cx.notify();
            return;
        }
        if matches!(action, Maintenance) && (!self.online || self.info["config_exists"] != true) {
            return;
        }
        if !matches!(action, Inspect | Maintenance) {
            self.message("", false);
        }
        if matches!(&action,Library(req) if req["op"]=="list") && self.library.profile.dirty() {
            self.message("Apply or revert your voice profile first.", true);
            return;
        }
        self.pending = Some(action.clone());
        let transfer = if let Download(id) = &action {
            Some(self.start_download(id, cx))
        } else {
            None
        };
        let work = cx.background_spawn(async move {
            let result = if let Some(job) = transfer {
                job.run()
            } else {
                runtime::execute(action.clone())
            };
            (action, result)
        });
        // A tray popup can disappear while the CLI is still working. Keep its
        // state through the follow-up inspection so the native menu stays in sync.
        let owner = cx.entity();
        cx.spawn(async move |_, cx| {
            let (action, result) = work.await;
            owner.update(cx, |view, cx| {
                view.pending = None;
                if matches!(action, Download(_)) {
                    view.library.transfer = None;
                }
                match result {
                    Ok(value) => view.received(action, value, cx),
                    Err(e) if matches!(action, Download(_)) && e == "Download cancelled." => {
                        view.message(e, false)
                    }
                    Err(e) => {
                        if action == Inspect {
                            view.online = false;
                            view.inspect_failed = true;
                            view.overlay = None;
                            if !view.quick {
                                shell::set_listening(None, cx);
                            }
                        }
                        if !view.quick || action != Inspect {
                            shell::report_runtime_error(&action, cx);
                        }
                        view.message(e, true);
                    }
                }
                if let Some(next) = view.queued.take() {
                    view.dispatch(next, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn received(&mut self, action: Action, data: Value, cx: &mut Context<Self>) {
        use Action::*;
        if !matches!(action, Inspect | Maintenance) {
            shell::clear_runtime_error(cx);
        }
        match action {
            Inspect => {
                let first = self.info.is_null();
                if self.inspect_failed {
                    self.inspect_failed = false;
                    self.message("Runtime reconnected.", false);
                }
                self.online = true;
                self.prefs.refresh(&data["current"]);
                let speaking = self.info["status"]["speaking"] == true;
                self.info = data;
                self.info["status"]["speaking"] = speaking.into();
                if !self.quick {
                    shell::sync_panel(&self.info, cx);
                }
                if !self.quick {
                    shell::set_listening(Some(self.running()), cx);
                }
                if first && !self.quick {
                    if self.info["config_exists"] == false {
                        self.show_page(Page::Setup, cx);
                    } else if self.info["status"]["resume_update"] == true
                        && !std::env::args_os().any(|arg| arg == "--runtime")
                    {
                        self.dispatch(ResumeUpdate, cx);
                    } else {
                        // The sidebar lists every assistant's hooks, not only Codex.
                        self.dispatch(Integrations, cx);
                    }
                }
            }
            Interrupt(_) | ResumeUpdate => self.dispatch(Inspect, cx),
            InstallUpdate(_) => shell::quit(cx),
            Devices => {
                self.devices = data["devices"].clone();
                self.dispatch(Inspect, cx)
            }
            CheckUpdate => {
                self.release = data;
                self.message("Release check complete.", false);
            }
            Maintenance => {
                if data["release"]["latest"].is_string() {
                    self.release = data["release"].clone();
                }
            }
            Storage(clean) => {
                self.storage = data;
                if clean {
                    self.message("Cleanup complete.", false);
                    self.dispatch(Storage(false), cx);
                }
            }
            Diagnostics | Recover(_) => {
                self.diagnostic = data;
                if matches!(action, Recover(_)) {
                    self.message("Recovery complete.", false);
                    if self.quick {
                        shell::refresh_tray(cx);
                    }
                    self.dispatch(Inspect, cx);
                }
            }
            Instructions(..) | PluginSetup => {
                if let Some(text) = data.as_str().filter(|s| !s.is_empty()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    self.message(
                        if action == PluginSetup {
                            "Setup commands copied."
                        } else {
                            "Instructions copied."
                        },
                        false,
                    );
                } else {
                    self.message("No text returned.", true);
                }
            }
            File(_) => {
                if let Some(path) = data.as_str() {
                    cx.open_with_system(std::path::Path::new(path));
                }
            }
            TestVoice => self.message("Voice test finished.", false),
            Setup(_) => {
                self.integrations = Draft::default();
                self.instructions = data["instruction"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                self.page = Page::Complete;
                self.prefs = Draft::default();
                self.accepted_license = false;
                self.message("Setup complete.", false);
                self.dispatch(Inspect, cx);
            }
            Library(_) | Download(_) | RemoveVoice(_) => self.library_received(action, data, cx),
            VoiceOptions | SaveVoice(_) => {
                if self.voices["tts"] != data["tts"] {
                    if self.voice.dirty() {
                        self.message(
                            "The engine changed elsewhere. Previous voice edits were not applied.",
                            true,
                        );
                    }
                    self.voice = Draft::default();
                }
                if let SaveVoice(request) = &action {
                    self.voice.saved(request);
                }
                self.voice.refresh(&data["values"]);
                self.voices = data;
                if action != VoiceOptions {
                    self.message("Voice options updated.", false);
                }
                // The package list tracks ownership, while inspection checks
                // whether external and managed models are actually usable.
                self.dispatch(Inspect, cx);
            }
            Integrations | SaveIntegrations(_) | Connect(..) => {
                if let SaveIntegrations(request) = &action {
                    self.integrations.saved(request);
                }
                self.integrations.refresh(&data);
                match action {
                    Connect(Assistant::Codex, true) => {
                        self.message("Review the two commands in Codex /hooks.", false)
                    }
                    Connect(Assistant::Claude, true) => self.message(
                        "Claude Code connected. Start a new session to load the hooks.",
                        false,
                    ),
                    Connect(Assistant::Antigravity, true) => self.message(
                        "Antigravity connected. Start a new conversation to load the hooks.",
                        false,
                    ),
                    Connect(agent, false) => self.message(
                        format!("{} direct hooks disconnected.", agent.label()),
                        false,
                    ),
                    SaveIntegrations(_) => self.message("Integration preferences saved.", false),
                    _ => {}
                }
                if matches!(action, Connect(..)) {
                    self.dispatch(Inspect, cx);
                }
            }
            Save(_) | Listen(_) => {
                if let Save(request) = &action {
                    self.prefs.saved(request);
                }
                self.message(
                    match action {
                        Listen(true) => "Listening started.",
                        Listen(false) => "Listening stopped.",
                        _ => "Settings saved.",
                    },
                    false,
                );
                if self.quick {
                    shell::refresh_tray(cx);
                }
                self.dispatch(Inspect, cx)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queued_save_blocks_more_mutations_but_a_poll_does_not() {
        let mut app = Desktop {
            pending: Some(Action::Inspect),
            ..Default::default()
        };
        assert!(!app.busy());
        app.queued = Some(Action::Save(json!({})));
        assert!(app.busy());
    }
    #[test]
    fn library_filters_do_not_edit_the_active_voice() {
        let mut app = Desktop::default();
        app.prefs
            .refresh(&json!({"tts":"piper","line_language":"English"}));
        app.library.data = json!({"items":[{"installed":true,"engine":"piper","language":"English"},{"installed":true,"engine":"piper","language":"Turkish"},{"installed":false,"engine":"kokoro","language":"English","managed":true}]});
        app.select(Form::Filter, "language", json!("Turkish"));
        assert_eq!(app.library.rows().count(), 1);
        assert!(!app.prefs.dirty());
        app.select(Form::Filter, "language", Value::Null);
        assert_eq!(app.library.rows().count(), 2);
    }
    #[test]
    fn local_engines_follow_the_language_of_each_form() {
        let mut app = Desktop {
            info: json!({"backend_options":[{"id":"system","available":true},{"id":"piper","available":true,"ready":true},{"id":"kokoro","requires_install":true}]}),
            ..Default::default()
        };
        app.prefs
            .refresh(&json!({"tts":"system","line_language":"Turkish"}));
        app.setup = json!({"tts":"system","line_language":"English"});
        assert_eq!(app.choices(Form::Settings, "tts"), [json!("system")]);
        assert_eq!(app.choices(Form::Setup, "tts").len(), 3);
        app.select(Form::Settings, "line_language", json!("English"));
        assert_eq!(
            app.choices(Form::Settings, "tts"),
            [json!("system"), json!("piper")]
        );
        app.select(Form::Settings, "tts", json!("piper"));
        app.select(Form::Settings, "line_language", json!("French"));
        assert_ne!(app.prefs.values["line_language"], "French");
        assert!(app.error);
    }
    #[test]
    fn refresh_reads_the_settings_of_the_open_page() {
        let mut app = Desktop {
            online: true,
            page: Page::Integrations,
            ..Default::default()
        };
        assert_eq!(app.refresh_action(), Action::Integrations);
        app.online = false;
        assert_eq!(app.refresh_action(), Action::Inspect);
    }
    #[test]
    fn enabling_claude_requires_confirmation() {
        let mut app = Desktop::default();
        app.integrations
            .refresh(&json!({"claude":{"enabled":false},"codex":{"enabled":true}}));
        assert!(!app.claude_opt_in());
        app.integrations.values["claude"]["enabled"] = json!(true);
        assert!(app.claude_opt_in());
    }
}
