mod controls;
mod delivery;
#[cfg(feature = "visual-tests")]
pub(crate) mod fixtures;
mod flow;
mod frame;
mod icons;
mod keyboard;
mod library;
mod motion;
mod notice;
mod pages;
mod preferences;
mod preview;
mod profiles;
mod setup;
mod signal;
mod state;
mod theme;

use crate::{
    runtime::{self, Action, Assistant},
    shell,
};
use gpui::{ClipboardItem, Context, PathPromptOptions, Window, prelude::*};
use serde_json::{Value, json};
pub(crate) use state::Page;
use state::{Draft, setup_defaults, setup_request};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Form {
    Speaker,
    Filter,
    Profile,
    Settings,
    Voice,
    Setup,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ProfileSection {
    #[default]
    Voice,
    Events,
    Style,
    Instructions,
}

#[derive(Debug, Clone)]
enum Intent {
    Snooze(u32),
    QuickSpeech(Assistant, bool),
    Silence,
    Project(usize, preferences::ProjectEdit),
    Browse(preferences::Choice),
    Export,
    Import,
    Navigate(Page),
    LibraryTab(bool),
    LibraryTarget(Assistant),
    TogglePrevious,
    ToggleFilters,
    ToggleAdvanced,
    Section(ProfileSection),
    ToggleHistory,
    ToggleManual,
    ConnectionDetails(Assistant),
    LibraryBack,
    ImportVoice(&'static str),
    Reveal(std::path::PathBuf),
    CancelDownload,
    Run(Action),
    Select(Form, &'static str, Value),
    BackToLanguage,
    OpenPicker(Form, &'static str, &'static str),
    ShowOptions(Form, &'static str, &'static str, Vec<Value>),
    Cancel,
    Save,
    Revert,
    Confirm(String, String, Action),
    Approve,
    AcceptLicense,
    FinishSetup,
    CopySetup,
    CopyError,
    TestDefault,
    TestAssistant(Assistant),
    TestDraft(Value, String, Value, Value),
    TestModel(Value),
    PlaySample,
    PlayChime(usize),
    ResetSample,
    ChooseFile(bool),
    OpenCatalog,
    OpenAssistant(Assistant, bool),
    AssignVoice(Value),
    ResetProfile,
    PasteInstructions,
    PasteLanguage(Form),
    PasteCommand,
    Link(&'static str),
    Taskbar,
    #[cfg(target_os = "macos")]
    Ducking,
    #[cfg(target_os = "macos")]
    ConfirmDucking,
    #[cfg(target_os = "macos")]
    CancelDucking,
    Settings,
    Close,
    Minimize,
    Zoom,
    Quit,
}
enum Overlay {
    Sample(Box<preview::Sample>),
    Options(keyboard::Picker),
    Confirm(String, String, Action),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Readiness {
    Connecting,
    Offline,
    Unknown,
    AwaitingSession,
    Stopped,
    SpeechOff,
    Paused,
    AssistantsMuted,
    Listening,
}

#[derive(Default)]
pub struct Desktop {
    #[cfg(target_os = "macos")]
    pub(crate) ducking: crate::ducking::Session,
    pub(crate) shortcut_busy: bool,
    quick: bool,
    palette: theme::Palette,
    animate_wave: bool,
    glide: Option<motion::Glide>,
    flow: flow::Flow,
    nav_y: std::rc::Rc<std::cell::Cell<[f32; Page::NAV.len()]>>,
    playback: Option<crate::playback_marker::Playback>,
    compact: bool,
    width_room: f32,
    height_room: f32,
    short: bool,
    reflow: bool,
    page: Page,
    settings_origin: Page,
    info: Value,
    prefs: Draft,
    integrations: Draft,
    library: library::Library,
    voices: Value,
    voice: Draft,
    setup: Value,
    accepted_license: bool,
    diagnostic: Value,
    storage: Value,
    speaker: Value,
    section: ProfileSection,
    history_expanded: bool,
    manual_options: bool,
    profile_voices: Value,
    hook_review: Value,
    checking_setup: bool,
    connection_details: Option<Assistant>,
    pub(crate) devices: Value,
    release: Value,
    overlay: Option<Overlay>,
    keyboard: keyboard::Keyboard,
    pending: Option<Action>,
    queued: Option<Action>,
    notice: String,
    private_notice: bool,
    error: bool,
    error_copy: String,
    copied: bool,
    inspect_failed: bool,
    inspected_ms: Option<u64>,
    online: bool,
}
impl Desktop {
    #[cfg(target_os = "macos")]
    pub(crate) fn inspecting(&self) -> bool {
        self.pending == Some(Action::Inspect)
    }
    pub(crate) fn sync_panel_context(&mut self, settings: &Desktop) {
        // Reserve space from saved settings, never inherit liveness or pending edits.
        if self.quick && self.info.is_null() && settings.snapshot_fresh(crate::runtime::millis()) {
            self.info["current"] = settings.info["current"].clone();
            self.info["status"] = settings.info["status"].clone();
            self.info["status"]["speaking"] = false.into();
            self.info["status"]["queue_jobs"] = 0.into();
            self.prefs.refresh(&self.info["current"]);
        }
        self.devices.clone_from(&settings.devices);
        self.hook_review.clone_from(&settings.hook_review);
    }
    pub(crate) fn sync_snapshot(&mut self, data: Value, cx: &mut Context<Self>) {
        if data.is_null() {
            self.online = false;
            self.inspect_failed = true;
            self.inspected_ms = None;
        } else if self.pending.is_none() {
            self.received(Action::Inspect, data, cx);
        }
        cx.notify();
    }
    pub(crate) fn speaking_marker(&self) -> Option<std::path::PathBuf> {
        self.info["runtime_dir"]
            .as_str()
            .map(std::path::Path::new)
            .filter(|path| path.is_absolute())
            .map(|path| path.join(".jarvis-speaking"))
    }
    pub(crate) fn set_playback(
        &mut self,
        playback: Option<crate::playback_marker::Playback>,
        cx: &mut Context<Self>,
    ) {
        if self.online && (self.playback != playback || self.speaking() != playback.is_some()) {
            self.playback = playback;
            self.info["status"]["speaking"] = playback.is_some().into();
            cx.notify();
        }
    }
    pub fn new(quick: bool, cx: &mut Context<Self>) -> Self {
        let mut app = Self {
            quick,
            speaker: json!("codex"),
            ..Default::default()
        };
        app.library.check_previous =
            cfg!(unix) && !std::env::args_os().any(|arg| arg == "--runtime");
        app.dispatch(Action::Inspect, cx);
        app
    }
    fn running(&self) -> bool {
        let watcher = &self.info["status"]["watcher"];
        watcher["ok"] == true && watcher["stopped"] != true
    }
    fn waiting_for_session(&self) -> bool {
        let watcher = &self.info["status"]["watcher"];
        watcher["ok"] == false && watcher["stopped"] == false && watcher["waiting"] == true
    }
    fn snapshot_fresh(&self, now: u64) -> bool {
        self.online
            && !self.inspect_failed
            && self.info["status"]["watcher"]["ok"].is_boolean()
            && self.info["current"]["speech_enabled"].is_boolean()
            && self.info["current"]["speak_mode"].is_string()
            && self
                .inspected_ms
                .and_then(|stamp| now.checked_sub(stamp))
                .is_some_and(|age| age <= 90_000)
    }
    fn speech_off(&self) -> bool {
        self.info["current"]["speech_enabled"] == false
            || self.info["current"]["speak_mode"] == "off"
    }
    fn readiness(&self, now: u64) -> Readiness {
        use Readiness::*;
        if !self.online || self.inspect_failed {
            if self.pending.is_some() && !self.inspect_failed {
                Connecting
            } else {
                Offline
            }
        } else if !self.snapshot_fresh(now) {
            Unknown
        } else if self.waiting_for_session() {
            AwaitingSession
        } else if !self.running() {
            Stopped
        } else if self.speech_off() {
            SpeechOff
        } else if self.info["current"]["snooze_until_ms"]
            .as_u64()
            .unwrap_or(0)
            > now
        {
            Paused
        } else if self.assistants_muted() {
            AssistantsMuted
        } else {
            Listening
        }
    }
    fn status(&self) -> &'static str {
        use Readiness::*;
        match self.readiness(runtime::millis()) {
            Connecting => "Connecting",
            Offline => "Offline",
            Unknown => "Status unknown",
            AwaitingSession => "Waiting for session",
            Stopped => "Stopped",
            SpeechOff => "Speech off",
            Paused => "Paused",
            AssistantsMuted => "Assistants muted",
            Listening => "Listening",
        }
    }
    // Keep this shared between Overview and the compact tray. Listening is
    // process state, not proof of a working voice or a delivered chat.
    fn readiness_copy(&self, state: Readiness) -> (&'static str, &'static str) {
        use Readiness::*;
        match state {
            AwaitingSession => (
                "Waiting for a session",
                "A connected assistant can start the listener when a session begins.",
            ),
            Stopped => (
                "Listening stopped",
                if self.pending_listening_changes().is_some() {
                    "Apply or revert your changes before starting the listener."
                } else if self.info["current"]["speech_enabled"] == false {
                    notice::SPEECH_OFF
                } else {
                    "Start listening to receive new assistant updates."
                },
            ),
            SpeechOff => ("Listening · speech off", notice::SPEECH_OFF),
            Paused => (
                "Listening · snoozed",
                "Speech is paused. Skipped updates stay silent.",
            ),
            AssistantsMuted => (
                "Listening · assistants muted",
                "Enable updates for an assistant to hear its eligible replies.",
            ),
            Listening => (
                "Listening for updates",
                "Each assistant's connection, voice and event rules determine what will play.",
            ),
            Connecting => (
                "Checking runtime",
                "Waiting for the current listener and speech settings.",
            ),
            Offline | Unknown => (
                "Status not verified",
                "Refresh to confirm the current listener and speech state.",
            ),
        }
    }
    fn pending_listening_changes(&self) -> Option<Page> {
        if self.library.profile.dirty() {
            Some(Page::Library)
        } else if self.voice.dirty() {
            Some(Page::Models)
        } else if self.prefs.dirty() {
            Some(if self.pending_scope() == ["Settings"] {
                Page::Settings
            } else {
                Page::Speech
            })
        } else {
            None
        }
    }
    fn listener_action(&self) -> (&'static str, Intent) {
        if !self.snapshot_fresh(runtime::millis()) {
            ("Refresh", Intent::Run(Action::Inspect))
        } else if self.running() || self.waiting_for_session() {
            ("Stop listening", Intent::Run(Action::Listen(false)))
        } else if let Some(page) = self.pending_listening_changes() {
            ("Review changes", Intent::Navigate(page))
        } else {
            ("Start listening", Intent::Run(Action::Listen(true)))
        }
    }
    pub(crate) fn open_from_tray(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            // The tray must not discard a sample edit or a confirmation in Settings.
            return;
        }
        self.show_page(page, cx);
        cx.notify();
    }
    fn assistant_enabled(&self, id: &str) -> Option<bool> {
        self.info["status"]["assistant_updates"][id]
            .as_bool()
            .or_else(|| self.info["current"][format!("integration_{id}_enabled")].as_bool())
            .or_else(|| self.integrations.before[id]["enabled"].as_bool())
    }
    fn assistants_muted(&self) -> bool {
        self.assistant_enabled("codex") == Some(false)
            && self.assistant_enabled("claude") == Some(false)
            && self.assistant_enabled("antigravity") != Some(true)
    }
    fn listener_status(&self) -> &'static str {
        if !self.snapshot_fresh(runtime::millis()) {
            "Unknown"
        } else if self.running() {
            "Waiting for a session"
        } else if self.waiting_for_session() {
            "Waiting for session"
        } else {
            "Stopped"
        }
    }
    fn worker_status(&self) -> &'static str {
        let worker = &self.info["status"]["audio_worker"];
        if self.speaking() {
            "Playing"
        } else if worker["running"] == true {
            "Running"
        } else if worker["idle_ok"] == true {
            "Idle"
        } else if worker["running"] == false {
            "Stopped"
        } else {
            "Unknown"
        }
    }
    fn queue_status(&self) -> String {
        match self.info["status"]["queue_jobs"].as_u64() {
            None => "Unknown".into(),
            Some(0) => "Empty".into(),
            Some(n) => format!("{n} pending"),
        }
    }
    fn refresh_activity(&self, settings_open: bool) -> bool {
        self.page == Page::Reliability
            && !self.quick
            && settings_open
            && self.queued.is_none()
            && self.overlay.is_none()
    }
    fn busy(&self) -> bool {
        self.queued.is_some()
            || !matches!(
                self.pending,
                None | Some(Action::Inspect | Action::Maintenance | Action::Diagnostics)
            )
    }
    // Only a sidebar read can be superseded. Never replace queued writes,
    // previews, or operations that require a confirmation.
    fn can_switch_during_load(&self, page: Page) -> bool {
        fn page_read(action: &Action) -> bool {
            matches!(
                action,
                Action::ProfileVoices | Action::Devices | Action::Integrations | Action::Inspect
            ) || matches!(action, Action::Library(req) if req["op"] == "list")
        }
        self.overlay.is_none()
            && (Page::NAV.contains(&self.page) || self.page.parent() == Page::Settings)
            && (Page::NAV.contains(&page) || page.parent() == Page::Settings)
            && self.pending.as_ref().is_some_and(|a| {
                page_read(a) || matches!(a, Action::Maintenance | Action::Diagnostics)
            })
            && self.queued.as_ref().is_none_or(page_read)
    }
    // Overview can open local views during a page read. Never defer a user action.
    fn overview_read(&self) -> bool {
        self.page == Page::General
            && self.queued.is_none()
            && self.can_switch_during_load(Page::General)
    }
    fn allowed_during_load(&self, event: &Intent) -> bool {
        match event {
            Intent::Navigate(page) => self.can_switch_during_load(*page),
            Intent::OpenAssistant(..) | Intent::TestAssistant(_) | Intent::TestDefault => {
                self.overview_read()
            }
            Intent::Select(Form::Speaker, key, _) if key.starts_with("notify/") => {
                matches!(&self.pending,Some(Action::PreviewVoice(r)) if r["op"]=="preview_chime")
            }
            Intent::ResetSample => self.sample().is_some(),
            _ => false,
        }
    }
    fn refresh_action(&self) -> Action {
        if !self.online {
            return Action::Inspect;
        }
        match self.page {
            Page::Sound | Page::Advanced => Action::Devices,
            Page::Speech | Page::Setup => Action::ProfileVoices,
            Page::Models => Action::VoiceOptions,
            Page::Library => Action::Library(json!({"op":"list","include_previous":true})),
            Page::Storage => Action::Storage(false),
            _ => Action::Inspect,
        }
    }
    pub(crate) fn editing_settings(&self) -> bool {
        self.pending_listening_changes().is_some() || self.busy() || self.overlay.is_some()
    }

    fn quick_can_save(&self, cx: &gpui::App) -> bool {
        self.quick
            && self.snapshot_fresh(runtime::millis())
            && self.info["config_exists"] == true
            && !shell::settings_editing(cx)
    }

    fn quick_assistant(&self, agent: Assistant) -> Option<bool> {
        let id = agent.id();
        let status = &self.info["status"];
        if status[format!("{id}_hook_error")] == true
            || !(status[format!("{id}_hook_installed")] == true
                || status["speech_hooks"][id]["current_session"] == true)
        {
            return None;
        }
        self.assistant_enabled(id)
    }

    fn quick_change(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        if !self.quick_can_save(cx) {
            self.message("Check Settings and finish any pending changes first.", true);
            return;
        }
        let old = &self.info["current"][key];
        if *old == value {
            return;
        }
        let save = Action::Save(json!({"before":{(key):old},"changes":{(key):value}}));
        if key == "integration_claude_enabled" && value == true {
            self.overlay = Some(Overlay::Confirm(
                "Enable Claude Code?".into(),
                "Allow speech from local Claude Code sessions. No hooks will be installed.".into(),
                save,
            ));
        } else {
            self.dispatch(save, cx);
        }
    }

    fn claude_opt_in(&self) -> bool {
        self.prefs.before["integration_claude_enabled"] != true
            && self.prefs.values["integration_claude_enabled"] == true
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
            if self.prefs.dirty() || self.voice.dirty() {
                self.message("Apply or revert your changes before starting setup.", true);
                return;
            }
            self.begin_setup();
        }
        let switching = self.can_switch_during_load(page);
        self.library.close_detail();
        if page.parent() == Page::Settings && self.page.parent() != Page::Settings {
            self.settings_origin = self.page.parent();
        }
        #[cfg(target_os = "macos")]
        self.ducking.cancel_review();
        self.page = page;
        let action = self.refresh_action();
        let needs_read = action != Action::Inspect || page == Page::Reliability;
        if switching {
            // Keep the running read. Only the final destination needs a follow-up.
            self.queued = (needs_read && self.pending.as_ref() != Some(&action)).then_some(action);
        } else if needs_read {
            self.dispatch(action, cx);
        }
    }
    fn form(&self, form: Form) -> &Value {
        match form {
            Form::Speaker => {
                crate::speech_profiles::selected(&self.prefs.values, self.assistant().id())
            }
            Form::Settings => &self.prefs.values,
            Form::Voice => &self.voice.values,
            Form::Filter => &self.library.filter,
            Form::Profile => &self.library.profile.values,
            Form::Setup => &self.setup,
        }
    }
    fn select(&mut self, form: Form, key: &str, value: Value) {
        self.overlay = None;
        if matches!(
            (form, key),
            (Form::Setup, "line_language") | (Form::Speaker, "profile_language")
        ) && !value.as_str().is_some_and(|name| {
            crate::speech_profiles::valid_language(name)
                && name.chars().any(char::is_alphabetic)
                && !(name.len() <= 3 && name.is_ascii())
        }) {
            self.message("Use a full language name, such as Welsh or Turkish.", true);
            return;
        }
        if form == Form::Settings
            && matches!(key, "tts" | "line_language")
            && self.form(form)[key] != value
        {
            if self.voice.dirty() {
                self.message(
                    "Apply or revert your changes in Engine settings first.",
                    true,
                );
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
        // Older versions had two independent global mute flags. Only an explicit
        // unmute can release both. Toggling back must restore both original values.
        if form == Form::Settings
            && key == "speech_enabled"
            && self.prefs.before["speak_mode"] == "off"
        {
            let cfg = &mut self.prefs.values;
            if value == true {
                cfg["speech_enabled"] = true.into();
                cfg["speak_mode"] = "final_only".into();
            } else {
                for k in ["speech_enabled", "speak_mode"] {
                    cfg[k] = self.prefs.before[k].clone();
                }
            }
            self.message("", false);
            return;
        }
        let target = match form {
            Form::Speaker => return self.edit_profile(key, value),
            Form::Settings => &mut self.prefs.values,
            Form::Voice => &mut self.voice.values,
            Form::Filter => &mut self.library.filter,
            Form::Profile => &mut self.library.profile.values,
            Form::Setup => return self.select_setup(key, value),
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
        // Closing or accepting a picker must not play a preview queued behind an inspection.
        if matches!(event, Cancel | Select(..))
            && matches!(&self.queued,Some(Action::PreviewVoice(r)) if r["op"]=="preview_chime")
        {
            self.queued = None;
        }
        match event {
            Close => {
                shell::close(window, cx);
                return;
            }
            Settings => {
                shell::settings(cx);
                return;
            }
            Navigate(page) if self.quick => {
                shell::settings_page(page, cx);
                return;
            }
            Minimize => {
                if !shell::shows_taskbar(cx) && shell::has_tray(cx) {
                    shell::close(window,cx);
                } else {
                    window.minimize_window();
                }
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
            CopyError => {
                if self.error && !self.error_copy.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.error_copy.clone()));
                    self.copied = true;
                }
            }
            Snooze(minutes) => self.interrupt(Some(minutes), cx),
            Cancel => {
                // Keep playback errors available to Copy error after closing the preview.
                if !(self.manual_sample_open() && self.error) {
                    self.message("", false);
                }
                self.overlay = None;
            }
            BackToLanguage => {
                let Some(Overlay::Options(p)) = &self.overlay else {return};
                if p.event_language().is_none() {return;}
                // The in-progress language is only a cursor, never a saved selection.
                let options = self.choices(p.form,p.key);
                if let Some(list) = keyboard::Picker::new(self, p.form,p.key,p.name,options,&p.options[0]) {
                    self.overlay=Some(Overlay::Options(list));
                    if let Some(focus)=self.keyboard.dialog(){window.focus(&focus,cx);}
                }
            }
            Link(url) => cx.open_url(url),
            #[cfg(target_os = "macos")]
            Ducking => {
                let was_on = self.ducking.requested();
                self.ducking.toggle();
                if was_on && !crate::ducking::remember(false) {
                    self.message("Ducking stopped but could resume at launch. Could not save this change.", true);
                }
            }
            #[cfg(target_os = "macos")]
            CancelDucking => self.ducking.cancel_review(),
            #[cfg(target_os = "macos")]
            ConfirmDucking => {
                if self.online && !self.quick && self.page == Page::Sound
                    && let Some(marker) = self.speaking_marker()
                    && let Some(task) = self.ducking.confirm()
                {
                    if !crate::ducking::remember(true) {
                        self.message("Could not save ducking. Enabled for this session only.", true);
                    }
                    let output = self.info["current"]["output_device"].as_str().unwrap_or_default();
                    crate::ducking::start(task, marker, output.to_owned());
                } else {
                    self.ducking.cancel_review();
                    self.message("Refresh the speech runtime before enabling ducking.", true);
                }
            }
            CancelDownload => {
                if let Some(transfer) = &self.library.transfer {
                    transfer.cancel();
                }
            }
            _ if self.busy() && !self.allowed_during_load(&event) => return,
            Navigate(page) => {
                self.section = ProfileSection::Voice;
                if page == Page::Library {
                    self.library.catalog = false;
                }
                self.show_page(page, cx);
            }
            Browse(kind) => self.browse(kind, cx),
            Project(index, edit) => self.edit_project(index, edit),
            Export => self.export(cx),
            Import => self.browse(preferences::Choice::Import, cx),
            Taskbar => {
                if let Err(e) = shell::set_taskbar(!shell::shows_taskbar(cx), window, cx) {
                    self.message(e, true);
                }
            }
            TestDefault if self.quick => shell::preview(cx),
            TestDefault => self.review_default(cx),
            TestAssistant(agent) => self.review_sample(json!({"op":"preview_saved","assistant":agent.id()}),cx),
            TestDraft(voice, language, volume, boost) => self.review_sample(json!({"op":"preview_voice","voice":voice,"language":language,"volume_percent":volume,"voice_boost":boost}),cx),
            TestModel(request) => self.review_sample(request,cx),
            PlayChime(index) => {
                if self.chime_gate().is_some() {return;}
                let Some(Overlay::Options(picker))=&mut self.overlay else {return};
                let Some(tone)=picker.tone(index) else {return};
                picker.cursor=index;
                if let Some(handle)=self.keyboard.dialog(){window.focus(&handle,cx);}
                self.dispatch(Action::PreviewVoice(json!({"op":"preview_chime","tone":tone,
                    "reviewed_output":self.info["current"]["output_device"]})),cx);
            }
            PlaySample => self.play_sample(cx),
            ResetSample => self.reset_sample(window,cx),
            Run(a) => self.dispatch(a, cx),
            ToggleAdvanced => {
                self.setup["advanced"] = (self.setup["advanced"] != true).into();
            }
            ToggleManual => self.manual_options = !self.manual_options,
            Section(section) => {
                self.connection_details = None;
                self.section = section;
                self.keyboard.content.set_offset(Default::default());
            }
            ToggleHistory => self.history_expanded = !self.history_expanded,
            ConnectionDetails(agent) => {
                self.connection_details = (self.connection_details != Some(agent)).then_some(agent)
            }
            ToggleFilters => {
                self.library.show_filters = !self.library.show_filters;
                self.library.filter = json!({});
            }
            TogglePrevious => self.library.show_previous = !self.library.show_previous,
            LibraryTarget(agent) => {
                self.speaker = agent.id().into();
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
            ImportVoice(op) => self.import_voice(op, cx),
            Reveal(path) => cx.reveal_path(&path),
            QuickSpeech(agent, enabled) => {
                if self.quick && self.quick_assistant(agent) == Some(!enabled) {
                    let key = format!("integration_{}_enabled", agent.id());
                    self.quick_change(&key, enabled.into(), cx);
                }
            }
            Select(Form::Settings, "output_device", choice) if self.quick => {
                self.overlay = None;
                if choice["id"].is_string() && self.output_options().contains(&choice) {
                    self.quick_change("output_device", choice["id"].clone(), cx);
                } else {
                    self.message("Output changed. Choose again.", true);
                }
            }
            Select(Form::Speaker,key,mode) if key.starts_with("notify/") && (mode=="chime" || mode=="both") => {
                let name = if mode=="chime" {"Chime only"} else {"Chime and read aloud"};
                let options=crate::speech_profiles::TONES.iter().map(|tone|json!(format!("{}:{tone}",mode.as_str().unwrap()))).collect();
                return self.handle(ShowOptions(Form::Speaker,key,name,options),window,cx);
            }
            Select(Form::Speaker,key,language) if key.starts_with("event/") && language.is_string() => {
                let options = self.event_voices(&key[6..],&language);
                if options.is_empty() {
                    self.overlay=None;
                    self.message("No matching voice installed. Add one in Voice Library or system settings.",true);
                }else{
                    let title = match &self.overlay {
                        Some(Overlay::Options(picker)) if picker.key == key => picker.name,
                        _ => "Choose voice",
                    };
                    return self.handle(ShowOptions(Form::Speaker,key,title,options),window,cx);
                }
            }
            Select(form, key, value) => self.select(
                form,
                key,
                if key == "output_device" && value.is_object() {
                    value["id"].clone()
                } else {
                    value
                },
            ),
            OpenPicker(form,key,name) => {
                let options = self.choices(form,key);
                return self.handle(ShowOptions(form,key,name,options), window, cx);
            }
            ShowOptions(form, key, name, options) => {
                let alert=self.notification_selected(key,&options);
                let current = alert.as_ref().unwrap_or_else(||self.field(form,key));
                if let Some(picker) = keyboard::Picker::new(self, form, key, name, options, current) {
                    self.overlay = Some(Overlay::Options(picker));
                }
            }
            Confirm(_, _, Action::InstallUpdate(_))
                if self.prefs.dirty() || self.voice.dirty() =>
            {
                self.message(
                    "Apply or revert all outstanding changes before installing.",
                    true,
                );
            }
            Confirm(_, _, Action::Connect(..)) if self.prefs.dirty() => {
                self.message("Apply or revert your changes first.", true);
            }
            Confirm(title, body, action) => {
                self.overlay = Some(Overlay::Confirm(title, body, action))
            }
            Approve if self.quick && (!self.quick_can_save(cx) || self.quick_assistant(Assistant::Claude) != Some(false)) => {
                self.overlay = None;
                self.message("Review current settings before enabling speech.", true);
            }
            Approve => {
                if let Some(Overlay::Confirm(_, _, a)) = self.overlay.take() {
                    self.dispatch(a, cx)
                }
            }
            Save if self.claude_opt_in() && !matches!(self.page,Page::Library|Page::Models) => {
                self.overlay = Some(Overlay::Confirm(
                    "Enable Claude Code?".into(),
                    "Allow speech from local Claude Code sessions and apply pending settings. No hooks will be installed.".into(),
                    Action::Save(self.prefs.patch()),
                ));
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
                if self.page == Page::Library {
                    self.library.profile.revert()
                } else if self.page == Page::Models {
                    self.voice.revert()
                } else {
                    self.prefs.revert()
                }
                self.message("Changes reverted.", false);
            }
            AcceptLicense => self.accepted_license = !self.accepted_license,
            FinishSetup if !self.accepted_license && self.missing_model().is_some() => {
                self.keyboard.scroll("end");
                window.focus(&self.keyboard.picker_handle(Form::Setup,"license",cx),cx);
            }
            FinishSetup => {
                match setup_request(&self.setup, self.missing_model(), self.accepted_license).map(|mut request|{
                    // The desktop reviews the sample after saving. The CLI must not play a second test.
                    request["test_voice"]=false.into();
                    request
                }) {
                    Ok(data) if data["install_claude_hook"] == true => {
                        self.overlay=Some(Overlay::Confirm(
                            "Connect Claude Code?".into(),
                            "Register hooks for this account and allow Jarvis Line to read local sessions in ~/.claude/projects for spoken updates. Your CLAUDE.md file stays unchanged.".into(),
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
                cx.write_to_clipboard(ClipboardItem::new_string(self.setup_instructions()));
                self.message("Instructions copied.", false);
            }
            ChooseFile(project) => self.pick(project, cx),
            OpenAssistant(agent, instructions) => {
                if agent!=self.assistant(){ self.connection_details=None; }
                self.speaker = agent.id().into();
                if instructions {
                    self.connection_details = None;
                    self.section = ProfileSection::Instructions;
                } else if self.page != Page::Speech {
                    self.section = ProfileSection::Voice;
                }
                self.keyboard
                    .content
                    .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
                if self.page != Page::Speech {
                    self.show_page(Page::Speech, cx);
                }
            }
            AssignVoice(model) => {
                if let Some(voice) = runtime::library_voice(&model) {
                    let language = library::model_language(&model)
                        .unwrap_or_else(|| {
                            crate::speech_profiles::language(
                                &self.prefs.values,
                                self.assistant().id(),
                            )
                        });
                    self.edit_profile("profile_language", language.into());
                    if !self.error {
                        self.edit_profile("voice", voice);
                    }
                    if !self.error {
                        self.section = ProfileSection::Voice;
                        self.show_page(Page::Speech, cx);
                    }
                }
            }
            OpenCatalog => {
                self.library.catalog = true;
                self.library.show_filters = false;
                self.show_page(Page::Library, cx);
            }
            ResetProfile => self.edit_profile("reset", Value::Null),
            PasteLanguage(form) => {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|c| c.text())
                    .unwrap_or_default();
                let key = if form == Form::Setup {
                    "line_language"
                } else {
                    "profile_language"
                };
                self.select(form, key, text.trim().into());
            }
            PasteInstructions => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.edit_profile("instructions", text.trim().into());
                } else {
                    self.message("Copy a short direction for the spoken line first.", true);
                }
            }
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
        if action == Listen(true)
            && let Some(page) = self.pending_listening_changes()
        {
            self.message(
                format!(
                    "Apply or revert changes in {} before starting.",
                    page.name()
                ),
                true,
            );
            cx.notify();
            return;
        }
        if self.pending.is_some() {
            if action == Inspect {
                // Age displayed snapshots even if the previous request is still in flight.
                cx.notify();
            }
            if matches!(action, Inspect | Maintenance | Diagnostics) {
                return;
            }
            if matches!(self.pending, Some(Inspect | Maintenance | Diagnostics))
                && self.queued.is_none()
            {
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
        if !matches!(action, Inspect | Maintenance | Diagnostics) {
            self.message("", false);
        }
        if matches!(&action,Library(req) if matches!(req["op"].as_str(),Some("list"|"ack_previous"|"migrate_previous")))
            && self.library.profile.dirty()
        {
            self.message("Apply or revert your voice profile first.", true);
            return;
        }
        self.pending = Some(action.clone());
        let transfer = if let Download(id) = &action {
            Some(self.start_download(id, cx))
        } else {
            None
        };
        // Read outputs only while a window needs them, never on the audio thread.
        let check_outputs = action == Inspect
            && (self.quick
                || self.info.is_null()
                || shell::settings_open(cx)
                || shell::panel_open(cx));
        let work = cx.background_spawn(async move {
            let result = if let Some(job) = transfer {
                job.run()
            } else {
                runtime::execute(action.clone())
            };
            let outputs = (check_outputs && result.is_ok()).then(|| {
                runtime::execute(Devices)
                    .ok()
                    .map(|mut d| d["devices"].take())
                    .unwrap_or_default()
            });
            (action, result, outputs)
        });
        // A tray popup can disappear while the CLI is still working. Keep its
        // state through the follow-up inspection so the native menu stays in sync.
        let owner = cx.entity();
        cx.spawn(async move |_, cx| {
            let (action, result, outputs) = work.await;
            owner.update(cx, |view, cx| {
                view.pending = None;
                if let Some(devices) = outputs {
                    view.devices = devices;
                }
                if matches!(action, Download(_)) {
                    view.library.transfer = None;
                }
                match result {
                    Ok(value) => view.received(action, value, cx),
                    Err(e) if matches!(action, Download(_)) && e == "Download cancelled." => {
                        view.message(e, false)
                    }
                    Err(_) if action == Diagnostics => view.diagnostic = Value::Null,
                    Err(e) => {
                        if action == CheckUpdate {
                            view.release = Value::Null;
                        }
                        if action == Devices {
                            view.devices = Value::Null;
                        }
                        if action == Integrations && view.page == Page::Complete {
                            view.dispatch(Inspect, cx);
                        }
                        if action == Inspect {
                            view.online = false;
                            view.inspect_failed = true;
                            view.diagnostic = Value::Null;
                            if matches!(&view.queued,Some(PreviewVoice(r)) if r["op"]=="preview_chime"){view.queued=None;}
                            if !view.manual_sample_open() {
                                view.overlay = None;
                            }
                            if !view.quick {
                                shell::sync_panel(&Value::Null, view, cx);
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
                } else if let Some(check) = view.transfer_request() {
                    view.dispatch(check, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn received(&mut self, action: Action, data: Value, cx: &mut Context<Self>) {
        use Action::*;
        if !matches!(action, Inspect | Maintenance | Diagnostics) {
            shell::clear_runtime_error(cx);
        }
        match action {
            Inspect => {
                let first = self.info.is_null();
                if self.inspect_failed {
                    self.inspect_failed = false;
                    self.message("Runtime reconnected.", false);
                }
                let review = self.checking_setup
                    && self.page == Page::Complete
                    && self.setup["test_voice"] == true;
                self.online = true;
                self.inspected_ms = Some(runtime::millis());
                self.checking_setup = false;
                self.prefs.refresh(&data["current"]);
                let speaking = self.speaking()
                    && self.speaking_marker().is_some()
                    && self.info["runtime_dir"] == data["runtime_dir"];
                if !speaking {
                    self.playback = None;
                }
                #[cfg(target_os = "macos")]
                if self.ducking.enabled()
                    && (self.info["runtime_dir"] != data["runtime_dir"]
                        || self.info["current"]["output_device"]
                            != data["current"]["output_device"])
                {
                    self.ducking.stop_processing();
                }
                self.info = data;
                #[cfg(target_os = "macos")]
                if first
                    && !self.quick
                    && self.info["config_exists"] == true
                    && let Some(marker) = self.speaking_marker()
                    && let Some(task) = self.ducking.restore(crate::ducking::remembered())
                {
                    let output = self.info["current"]["output_device"]
                        .as_str()
                        .unwrap_or_default();
                    crate::ducking::start(task, marker, output.to_owned());
                }
                if self.error
                    && self.notice == notice::SPEECH_OFF
                    && self.info["current"]["speech_enabled"] == true
                {
                    self.message("", false);
                }
                self.info["status"]["speaking"] = speaking.into();
                if review {
                    self.review_sample(json!({"op":"preview_saved","assistant":self.speaker}), cx);
                }
                if !self.quick {
                    shell::sync_panel(&self.info, self, cx);
                    shell::set_listening(
                        self.snapshot_fresh(runtime::millis())
                            .then(|| self.running() || self.waiting_for_session()),
                        cx,
                    );
                }
                if self.refresh_activity(shell::settings_open(cx)) {
                    // Reuse the visible window's 10-second inspection. Never poll
                    // history from the tray or when Settings has been closed.
                    self.dispatch(Diagnostics, cx);
                } else if first && !self.quick {
                    if self.info["config_exists"] == false {
                        self.show_page(Page::Setup, cx);
                    } else if self.info["status"]["resume_update"] == true
                        && !std::env::args_os().any(|arg| arg == "--runtime")
                    {
                        self.dispatch(ResumeUpdate, cx);
                    } else {
                        // Read the saved assistant switches separately from the listener.
                        self.dispatch(Integrations, cx);
                    }
                }
            }
            Interrupt(_) | ResumeUpdate => self.dispatch(Inspect, cx),
            InstallUpdate(_) => shell::quit(cx),
            ProfileVoices => {
                self.profile_voices = data;
                if self.page == Page::Setup && self.setup["voice"].is_null() {
                    self.choose_setup_voice();
                }
                self.dispatch(Inspect, cx);
            }
            Devices => {
                self.devices = data["devices"].clone();
                self.dispatch(Inspect, cx)
            }
            CheckUpdate => {
                self.release = data;
                if self.release["latest"].is_string() {
                    self.release["checked_ms"] = runtime::millis().into();
                }
                self.message("Release check complete.", false);
            }
            Maintenance => {
                if data["release"]["latest"].is_string() {
                    self.release = data["release"].clone();
                    self.release["checked_ms"] = runtime::millis().into();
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
            CheckHooks => {
                self.hook_review = data;
                self.dispatch(Inspect, cx);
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
            PreviewVoice(r) if r["op"] == "preview_chime" => {}
            PreviewVoice(_) => self.message(
                "Preview finished. Assistant delivery is checked separately.",
                false,
            ),
            Setup(_) => {
                self.integrations = Draft::default();
                self.speaker = self.setup["agent_target"].clone();
                self.hook_review = Value::Null;
                self.checking_setup = true;
                self.connection_details = None;
                self.page = Page::Complete;
                self.prefs = Draft::default();
                self.accepted_license = false;
                self.dispatch(Integrations, cx);
                self.message("Voice saved.", false);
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
            Integrations | Connect(..) => {
                self.integrations.refresh(&data);
                if matches!(action, Connect(Assistant::Codex, _)) {
                    self.hook_review = Value::Null;
                }
                match action {
                    Connect(Assistant::Codex, true) => {
                        self.message("Review the two commands in Codex /hooks.", false)
                    }
                    Connect(Assistant::Claude, true) => self.message(
                        "Claude Code connected. Updated hooks load at session start.",
                        false,
                    ),
                    Connect(Assistant::Antigravity, true) => self.message(
                        "Antigravity connected. Updated hooks load at session start.",
                        false,
                    ),
                    Connect(agent, false) => self.message(
                        format!("{} direct hooks disconnected.", agent.label()),
                        false,
                    ),
                    _ => {}
                }
                if matches!(action, Connect(..))
                    || matches!(self.page, Page::Complete | Page::Speech)
                {
                    self.dispatch(Inspect, cx);
                }
            }
            Save(_) | Listen(_) => {
                if let Save(request) = &action
                    && !self.quick
                {
                    self.prefs.saved(request);
                }
                if !self.quick {
                    self.message(
                        match action {
                            Listen(true) => "Listening started.",
                            Listen(false) => "Listening stopped.",
                            _ => "Settings saved.",
                        },
                        false,
                    );
                } else {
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
            page: Page::Speech,
            ..Default::default()
        };
        assert_eq!(app.refresh_action(), Action::ProfileVoices);
        app.online = false;
        assert_eq!(app.refresh_action(), Action::Inspect);
    }
    #[test]
    fn enabling_claude_requires_confirmation() {
        let mut app = Desktop::default();
        app.prefs
            .refresh(&json!({"integration_claude_enabled":false}));
        assert!(!app.claude_opt_in());
        app.prefs.values["integration_claude_enabled"] = json!(true);
        assert!(app.claude_opt_in());
    }
}
