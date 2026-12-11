mod controls;
#[cfg(feature = "visual-tests")]
pub(crate) mod fixtures;
mod frame;
mod pages;
mod state;

use crate::{
    runtime::{self, Action},
    shell,
};
use gpui::{ClipboardItem, Context, PathPromptOptions, Window, prelude::*};
use serde_json::{Value, json};
use state::{Draft, Page, setup_defaults, setup_request};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Form {
    Settings,
    Voice,
    Setup,
}
#[derive(Debug, Clone)]
enum Intent {
    Navigate(Page),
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
    Releases,
    Link(&'static str),
    Taskbar,
    Settings,
    Close,
    Zoom,
    Quit,
}
enum Overlay {
    Options(Form, &'static str, &'static str, Vec<Value>),
    Confirm(String, String, Action),
}
#[derive(Default)]
pub struct Desktop {
    quick: bool,
    page: Page,
    info: Value,
    prefs: Draft,
    voices: Value,
    voice: Draft,
    setup: Value,
    instructions: String,
    accepted_license: bool,
    diagnostic: Value,
    storage: Value,
    release: Value,
    overlay: Option<Overlay>,
    pending: Option<Action>,
    queued: Option<Action>,
    notice: String,
    error: bool,
    online: bool,
}
impl Desktop {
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
        } else if self.running() {
            "Listening"
        } else {
            "Stopped"
        }
    }
    fn message(&mut self, msg: impl Into<String>, error: bool) {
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
        if page == Page::Setup && self.page != Page::Review {
            if self.prefs.dirty() {
                self.message("Apply or revert your changes before starting setup.", true);
                return;
            }
            self.setup = setup_defaults(&self.info["current"]);
            self.accepted_license = false;
        }
        self.page = page;
        match page {
            Page::Reliability => self.dispatch(Action::Diagnostics, cx),
            Page::Models => self.dispatch(Action::VoiceOptions, cx),
            Page::Storage => self.dispatch(Action::Storage(false), cx),
            _ => {}
        }
    }
    fn form(&self, form: Form) -> &Value {
        match form {
            Form::Settings => &self.prefs.values,
            Form::Voice => &self.voice.values,
            Form::Setup => &self.setup,
        }
    }
    fn select(&mut self, form: Form, key: &str, value: Value) {
        let target = match form {
            Form::Settings => &mut self.prefs.values,
            Form::Voice => &mut self.voice.values,
            Form::Setup => {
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
        self.overlay = None;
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
            if let Ok(Ok(Some(paths))) = selection.await
                && let Some(path) = paths.first()
            {
                let _ = this.update(cx, |this, cx| {
                    if project {
                        this.setup["project_path"] = json!(path);
                    } else {
                        this.prefs.values["command_editor"] =
                            json!(json!([path, "{text}"]).to_string());
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn handle(&mut self, event: Intent, window: &mut Window, cx: &mut Context<Self>) {
        use Intent::*;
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
            Cancel => {
                self.overlay = None;
                self.message("", false)
            }
            Releases => cx.open_url("https://github.com/reitenji/jarvis-line/releases"),
            Link(url) => cx.open_url(url),
            _ if self.pending.is_some()
                && !matches!(self.pending, Some(Action::Inspect | Action::Maintenance)) =>
            {
                return;
            }
            Navigate(page) => self.show_page(page, cx),
            Taskbar => {
                if let Err(e) = shell::set_taskbar(!shell::shows_taskbar(cx), window, cx) {
                    self.message(e, true);
                }
            }
            Run(a) => self.dispatch(a, cx),
            Select(form, key, value) => self.select(form, key, value),
            ShowOptions(form, key, name, options) => {
                self.overlay = Some(Overlay::Options(form, key, name, options))
            }
            Confirm(title, body, action) => {
                self.overlay = Some(Overlay::Confirm(title, body, action))
            }
            Approve => {
                if let Some(Overlay::Confirm(_, _, a)) = self.overlay.take() {
                    self.dispatch(a, cx)
                }
            }
            Save if self.page == Page::Models => {
                let mut data = self.voice.patch();
                data["tts"] = self.voices["tts"].clone();
                self.dispatch(Action::SaveVoice(data), cx)
            }
            Save => self.dispatch(Action::Save(self.prefs.patch()), cx),
            Revert => {
                if self.page == Page::Models {
                    self.voice.revert()
                } else {
                    self.prefs.revert()
                }
                self.message("Changes reverted.", false);
            }
            AcceptLicense => self.accepted_license = !self.accepted_license,
            FinishSetup => {
                match setup_request(&self.setup, self.missing_model(), self.accepted_license) {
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
        self.pending = Some(action.clone());
        let work = cx.background_spawn(async move {
            let result = runtime::execute(action.clone());
            (action, result)
        });
        // A tray popup can disappear while the CLI is still working. Keep its
        // state through the follow-up inspection so the native menu stays in sync.
        let owner = cx.entity();
        cx.spawn(async move |_, cx| {
            let (action, result) = work.await;
            owner.update(cx, |view, cx| {
                view.pending = None;
                match result {
                    Ok(value) => view.received(action, value, cx),
                    Err(e) => {
                        if action == Inspect {
                            view.online = false;
                        }
                        if action != Maintenance {
                            view.message(e, true);
                        }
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
        match action {
            Inspect => {
                let first = self.info.is_null();
                self.online = true;
                self.prefs.refresh(&data["current"]);
                self.info = data;
                shell::set_listening(self.running(), cx);
                if first && !self.quick && self.info["config_exists"] == false {
                    self.show_page(Page::Setup, cx);
                }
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
                    self.dispatch(Inspect, cx);
                }
            }
            Instructions(_) | PluginSetup => {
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
            VoiceOptions | Download(_) | RemoveVoice(_) | SaveVoice(_) => {
                if matches!(action, SaveVoice(_)) {
                    self.voice = Draft::default();
                }
                self.voice.refresh(&data["values"]);
                self.voices = data;
                if action != VoiceOptions {
                    self.message("Voice options updated.", false);
                    self.dispatch(Inspect, cx);
                }
            }
            Save(_) | Listen(_) | Connect(_) => {
                if matches!(action, Save(_)) {
                    self.prefs = Draft::default();
                }
                self.message(
                    match action {
                        Connect(true) => "Review the two commands in Codex /hooks.",
                        Connect(false) => "Direct hooks disconnected.",
                        Listen(true) => "Listening started.",
                        Listen(false) => "Listening stopped.",
                        _ => "Settings saved.",
                    },
                    false,
                );
                self.dispatch(Inspect, cx)
            }
        }
    }
}
