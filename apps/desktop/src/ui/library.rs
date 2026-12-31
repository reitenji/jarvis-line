use super::{
    Desktop, Form,
    Intent::*,
    controls::*,
    state::{Draft, Page, value_label},
};
use crate::runtime::{Action, Assistant, Transfer};
use gpui::{Context, Div, PathPromptOptions, div, prelude::*, px, rgb};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Library {
    pub data: Value,
    pub profile: Draft,
    pub options: Value,
    pub filter: Value,
    pub catalog: bool,
    pub show_filters: bool,
    pub check_previous: bool,
    pub show_previous: bool,
    pub transfer: Option<Transfer>,
    pub percent: u8,
    detail: Value,
}
const FILTERS: [(&str, &str); 3] = [
    ("engine", "Engine"),
    ("language", "Language"),
    ("name", "Model"),
];

impl Library {
    pub(super) fn transfer_summary(&self) -> Option<String> {
        if self.data["migration_problem"] == true {
            return Some("Could not verify the transfer".into());
        }
        self.data["migration_notice"].as_str()?;
        let titles = self.data["previous"]
            .as_array()?
            .iter()
            .map(|item| {
                let state = match item["status"].as_str() {
                    Some("copied") => "copied",
                    Some("replacement") => "installed",
                    Some("present" | "custom") => "already in your library",
                    Some("linked") => "kept in place",
                    Some("removed") => "previously removed",
                    _ => "needs attention",
                };
                format!("{} {state}", value_label("engine", &item["engine"]))
            })
            .collect::<Vec<_>>();
        (!titles.is_empty()).then(|| titles.join(" · "))
    }

    fn visible(&self) -> impl Iterator<Item = &Value> {
        self.data["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| {
                if self.catalog {
                    m["managed"] == true
                } else {
                    m["installed"] == true
                }
            })
    }
    pub fn rows(&self) -> impl Iterator<Item = &Value> {
        self.visible().filter(|m| {
            FILTERS
                .iter()
                .all(|&(k, _)| self.filter[k].is_null() || self.filter[k] == m[k])
        })
    }
    pub fn filters(&self, key: &str) -> Value {
        let mut list = vec![Value::Null];
        for m in self.visible() {
            if !list.contains(&m[key]) {
                list.push(m[key].clone());
            }
        }
        Value::Array(list)
    }
    pub(super) fn in_detail(&self) -> bool {
        !self.detail.is_null()
    }
    pub fn close_detail(&mut self) {
        self.detail = Value::Null;
        self.profile = Draft::default();
        self.options = Value::Null;
    }
    pub fn profile_action(&self, op: &str) -> Action {
        Action::Library(self.profile_request(op))
    }
    fn profile_request(&self, op: &str) -> Value {
        json!({"op":op,"id":self.detail["id"],"before":self.detail["profile"],"profile":self.profile.values})
    }
}
fn size(v: &Value) -> String {
    format!("{:.1} MB", v.as_u64().unwrap_or_default() as f64 / 1e6)
}
fn model_summary(m: &Value) -> String {
    let kind = if m["managed"] == true {
        "Official"
    } else if m["origin"] == "copy" {
        "Copy"
    } else {
        "Linked"
    };
    let mut summary = format!(
        "{} · {} · {kind}",
        status(m),
        model_language(m).unwrap_or("Language unknown")
    );
    if m["size"].as_u64().is_some_and(|n| n > 0) {
        summary.push_str(&format!(" · {}", size(&m["size"])));
    }
    summary
}
pub(super) fn label(m: &Value) -> String {
    if m["engine"] == "kokoro" && m["managed"] == true {
        return "Kokoro v1.0".into();
    }
    format!(
        "{} · {}",
        value_label("engine", &m["engine"]),
        m["name"].as_str().unwrap_or("Model")
    )
}
fn status(m: &Value) -> &'static str {
    if m["ready"] != true {
        match m["status"].as_str() {
            Some("changed") => "Files changed",
            Some("incompatible") => "Incompatible",
            Some("unavailable") => "Unavailable",
            _ => "Missing or incomplete",
        }
    } else if m["active"] == true {
        "Default"
    } else if m["fallback"] == true {
        "Fallback"
    } else {
        "Installed"
    }
}

pub(super) fn model_language(model: &Value) -> Option<&str> {
    model["language"]
        .as_str()
        .filter(|s| !s.eq_ignore_ascii_case("unknown") && crate::speech_profiles::valid_language(s))
}

pub(super) fn model_matches_voice(model: &Value, voice: &Value) -> bool {
    if voice["tts"] != model["engine"] || model["model"].as_str().is_none_or(str::is_empty) {
        return false;
    }
    match model["engine"].as_str() {
        Some("piper") => voice["piper_model_path"] == model["model"],
        Some("kokoro") => {
            voice["model_path"] == model["model"]
                && model["bank"].as_str().is_some_and(|s| !s.is_empty())
                && voice["voices_path"] == model["bank"]
        }
        _ => false,
    }
}
fn assigned_profiles(model: &Value, cfg: &Value) -> Vec<String> {
    let mut owners = Vec::new();
    for agent in super::profiles::assistants() {
        let mut langs = cfg["speech_profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|profile| {
                profile["agent"] == agent.id() && model_matches_voice(model, &profile["voice"])
            })
            .filter_map(|profile| profile["language"].as_str())
            .collect::<Vec<_>>();
        langs.sort_unstable();
        langs.dedup();
        if !langs.is_empty() {
            owners.push(format!("{} ({})", agent.label(), langs.join(", ")));
        } else if model["engine"] == "piper"
            && model["model"].is_string()
            && cfg[format!("{}_piper_model", agent.id())] == model["model"]
        {
            owners.push(format!("{} (legacy)", agent.label()));
        }
    }
    owners
}
fn assigned_to_current(model: &Value, cfg: &Value, agent: Assistant) -> bool {
    let profile = crate::speech_profiles::selected(cfg, agent.id());
    model_matches_voice(model, &profile["voice"])
}

#[test]
fn assignment_labels_require_the_exact_model_and_companion_not_just_the_engine() {
    let model = json!({"engine":"kokoro","model":"/a.onnx","bank":"/a.bin"});
    let cfg = json!({"line_language":"English","speech_profiles":[
        {"agent":"codex","language":"English","pinned":true,"voice":{"tts":"kokoro","model_path":"/a.onnx","voices_path":"/a.bin"}},
        {"agent":"claude","language":"English","voice":{"tts":"kokoro","model_path":"/a.onnx","voices_path":"/b.bin"}}
    ]});
    assert_eq!(assigned_profiles(&model, &cfg), ["Codex (English)"]);
    assert!(assigned_to_current(&model, &cfg, Assistant::Codex));
    assert!(!assigned_to_current(&model, &cfg, Assistant::Claude));
    assert!(!model_matches_voice(
        &json!({"engine":"kokoro"}),
        &json!({"tts":"kokoro"})
    ));
}

fn review_previous(item: &Value) -> Option<Action> {
    let mut req = item["pair"].clone();
    if item["status"] != "verified"
        || !req["previous_proof"].is_string()
        || !req["model"].is_string()
        || req["engine"] != item["engine"]
    {
        return None;
    }
    req["op"] = "review".into();
    req["intent"] = "import".into();
    Some(Action::Library(req))
}

#[test]
fn only_a_verified_previous_pair_can_start_a_read_only_review() {
    let mut item = json!({"engine":"piper","status":"verified","pair":{"engine":"piper","model":"sample.onnx","previous_proof":"pin"}});
    let Action::Library(req) = review_previous(&item).unwrap() else {
        panic!()
    };
    assert_eq!(req["op"], "review");
    assert_eq!(req["intent"], "import");
    assert_eq!(req["previous_proof"], "pin");
    for state in [
        "incomplete",
        "mismatch",
        "bank_mismatch",
        "replacement",
        "unknown",
    ] {
        item["status"] = state.into();
        assert!(review_previous(&item).is_none());
    }
    item["status"] = "verified".into();
    item["pair"]["previous_proof"] = Value::Null;
    assert!(review_previous(&item).is_none());
}
impl Desktop {
    pub(super) fn transfer_request(&mut self) -> Option<Action> {
        if !self.library.check_previous
            || self.quick
            || !self.online
            || self.error
            || self.info["config_exists"] != true
            || self.pending.is_some()
            || self.queued.is_some()
            || self.library.profile.dirty()
            || self.info["status"]["speaking"] == true
        {
            return None;
        }
        self.library.check_previous = false;
        Some(Action::Library(
            json!({"op":"migrate_previous","startup":true}),
        ))
    }

    pub(super) fn start_download(&mut self, id: &str, cx: &mut Context<Self>) -> Transfer {
        let (tx, rx) = async_channel::unbounded();
        let job = Transfer::new(id, tx);
        self.library.transfer = Some(job.clone());
        self.library.percent = 0;
        cx.spawn(async move |this, cx| {
            while let Ok(n) = rx.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.library.percent = n;
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        job
    }
    pub(super) fn library_received(&mut self, action: Action, data: Value, cx: &mut Context<Self>) {
        if let Action::Library(req) = &action {
            match req["op"].as_str() {
                Some("review") => {
                    let (op, title, description) = match req["intent"].as_str() {
                        Some("copy") => (
                            "copy",
                            "Copy this voice?",
                            "A private copy will work without the originals. Existing copies will be reused.",
                        ),
                        Some("import") => (
                            "import",
                            "Link these voice files?",
                            "The files stay where they are. Keep them available for playback.",
                        ),
                        Some("relink") => (
                            "relink",
                            "Relink this voice?",
                            "Only the original pair will be accepted. Assigned assistants will follow this link.",
                        ),
                        _ => return self.message("Choose how to add this model.", true),
                    };
                    if !data["proof"].is_string() || !data["bytes"].is_u64() {
                        return self.message("Unable to check both files.", true);
                    }
                    let mut action = req.clone();
                    action["op"] = op.into();
                    action["proof"] = data["proof"].clone();
                    self.overlay = Some(super::Overlay::Confirm(
                        title.into(),
                        format!(
                            "{} · {}. {description} Only use trusted files. A silent test will run first.",
                            value_label("engine", &req["engine"]),
                            size(&data["bytes"])
                        ),
                        Action::Library(action),
                    ));
                    return;
                }
                Some("migrate_previous") if req["startup"] == true => {
                    let changed = data["previous"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|r| r["status"] == "copied"));
                    for field in [
                        "previous",
                        "migration_notice",
                        "voices_root",
                        "migration_version",
                        "migration_problem",
                    ] {
                        self.library.data[field] = data[field].clone();
                    }
                    if changed {
                        self.dispatch(Action::Inspect, cx);
                    }
                    return;
                }
                Some("list" | "migrate_previous" | "ack_previous") => {
                    if req["op"] == "ack_previous" {
                        self.library.show_previous = false;
                    }
                    self.library.close_detail();
                    self.library.data = data;
                    if req["op"] == "list" {
                        self.library.filter = json!({});
                    }
                    self.dispatch(Action::Inspect, cx);
                    return;
                }
                Some("options") => {
                    self.library.profile.refresh(&data["row"]["profile"]);
                    self.library.options = data["options"].clone();
                    self.library.detail = data["row"].clone();
                    return;
                }
                Some("verify") => {
                    self.message(
                        data["message"].as_str().unwrap_or("Checked.").to_owned(),
                        false,
                    );
                    return;
                }
                _ => {}
            }
        }
        self.library.close_detail();
        self.library.catalog = false;
        self.library.filter = json!({});
        self.dispatch(
            Action::Library(json!({"op":"list","include_previous":true})),
            cx,
        );
        self.message(
            data["message"]
                .as_str()
                .unwrap_or("Library updated.")
                .to_owned(),
            false,
        );
    }
    pub(super) fn import_voice(&mut self, op: &'static str, cx: &mut Context<Self>) {
        let id = self.library.detail["id"].clone();
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Select ONNX or ONNX + BIN".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = selection.await;
            let _ = this.update(cx, |view, cx| {
                if view.page != Page::Library
                    || view.busy()
                    || view.overlay.is_some()
                    || view.library.detail["id"] != id
                    || view.library.profile.dirty()
                {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        let file = |ext: &str| {
                            paths
                                .iter()
                                .find(|p| p.extension().is_some_and(|s| s == ext))
                        };
                        let mut action = match (file("onnx"), file("bin"), paths.len()) {
                            (Some(model), None, 1) => {
                                json!({"op":"review","engine":"piper","model":model})
                            }
                            (Some(model), Some(bank), 2) => {
                                json!({"op":"review","engine":"kokoro","model":model,"bank":bank})
                            }
                            _ => {
                                view.message(
                                    "Choose one Piper ONNX, or a Kokoro ONNX and BIN together.",
                                    true,
                                );
                                cx.notify();
                                return;
                            }
                        };
                        action["intent"] = op.into();
                        action["id"] = id;
                        view.dispatch(Action::Library(action), cx);
                    }
                    Ok(Ok(None)) => {}
                    _ => view.message("Unable to open the file picker.", true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn previous_voices(&self, cx: &Context<Self>) -> Option<Div> {
        let data = &self.library.data;
        if data["migration_problem"] == true {
            return Some(self.block(
                "Voices from an earlier version",
                vec![setting(
                    "Could not verify the transfer",
                    "Check access to the Voices folder and retry. The originals are safe.",
                    self.button(
                        cx,
                        "retry-previous",
                        "Retry transfer",
                        Run(Action::Library(json!({"op":"migrate_previous"}))),
                    ),
                )],
            ));
        }
        let previous = data["previous"].as_array().filter(|p| !p.is_empty())?;
        let notice = data["migration_notice"].as_str();
        let root = data["voices_root"].as_str().unwrap_or("Voices");
        let read_only = previous.iter().any(|row| row["status"] == "storage");
        if notice.is_none() && !self.library.show_previous && data["migration_version"] == 1 {
            return Some(row().child(self.button(
                cx,
                "show-previous",
                "Earlier versions",
                TogglePrevious,
            )));
        }
        let mut rows = vec![];
        let mut retry = false;
        let mut downloads = false;
        for item in previous {
            let engine = value_label("engine", &item["engine"]);
            let name = item["directory"].as_str().unwrap_or_default();
            let from = format!("~/.jarvis-line/tts/{name}");
            let status = item["status"].as_str().unwrap_or_default();
            let (result, action) = match status {
                "copied" => ("Copied", ""),
                "present" => ("Already installed", ""),
                "custom" => ("Already in My voices", "Using your existing private copy."),
                "linked" => (
                    "Kept in place",
                    "An existing voice or profile uses these files.",
                ),
                "removed" => (
                    "Removed from My voices",
                    "Use Downloads to install it again.",
                ),
                "verified" => (
                    "Ready to review",
                    "Check the source before linking these files.",
                ),
                "bank_mismatch" => ("Voice bank mismatch", "Get a matching pair in Downloads."),
                "replacement" => ("Verified bank installed", ""),
                "incomplete" => (
                    "Incomplete pair",
                    "Check both files and their permissions, then retry.",
                ),
                "unsafe" => (
                    "Could not verify ownership",
                    "Check the folder and its permissions.",
                ),
                "conflict" => (
                    "Destination in use",
                    "Check the existing model in My voices. No files were replaced.",
                ),
                "storage" => (
                    "Previous settings in use",
                    "Finish the settings transfer before copying voices.",
                ),
                "no_space" => ("Not enough space", "Free up disk space and retry."),
                "retry" => ("Copy interrupted", "Check the files and retry."),
                "pending" => ("Ready to copy", "Retry to copy both verified files."),
                _ => ("Files do not match", "Use Downloads for a verified pair."),
            };
            let mut detail = if matches!(status, "copied" | "present") {
                format!("From {from}\nTo {root}/{engine}/models")
            } else if status == "replacement" {
                format!("Old bank kept in {from}\nVerified pair in {root}/{engine}/models")
            } else if status == "custom" {
                format!("Kept in {from}\nExisting copy in {root}/Custom")
            } else {
                format!("Kept in {from}\n{action}")
            };
            if item["referenced"] == true && status != "linked" {
                detail.push(if status == "replacement" { '\n' } else { ' ' });
                detail.push_str("Saved paths are unchanged.");
            }
            retry |= matches!(
                status,
                "retry" | "pending" | "no_space" | "incomplete" | "conflict" | "unsafe"
            );
            downloads |= matches!(status, "bank_mismatch" | "mismatch" | "removed");
            let control = row().when_some(review_previous(item), |r, action| {
                r.child(self.button(cx, format!("review-{name}"), "Review link…", Run(action)))
            });
            rows.push(setting(format!("{engine} · {result}"), detail, control));
        }
        let mut actions = row().flex_wrap().gap(px(6.));
        if retry {
            actions = actions.child(self.button(
                cx,
                "retry-previous",
                "Retry transfer",
                Run(Action::Library(json!({"op":"migrate_previous"}))),
            ));
        }
        if downloads {
            actions =
                actions.child(self.button(cx, "previous-downloads", "View downloads", OpenCatalog));
        }
        if let Some(id) = notice.filter(|_| !read_only) {
            actions = actions.child(self.button(
                cx,
                "ack-previous",
                "Got it",
                Run(Action::Library(json!({"op":"ack_previous","notice":id}))),
            ));
        } else if notice.is_none() && data["migration_version"] == 1 {
            actions =
                actions.child(self.button(cx, "hide-previous", "Hide details", TogglePrevious));
        }
        rows.push(
            col()
                .py_2()
                .gap_2()
                .child(hint(
                    "Older versions can use the originals. Voice choices are unchanged.",
                ))
                .child(actions),
        );
        Some(self.block("Voices from an earlier version", rows))
    }

    pub(super) fn library_page(&self, cx: &Context<Self>) -> Div {
        let lib = &self.library;
        if lib.in_detail() {
            return self.model_detail(cx);
        }
        let p = self.palette;
        let tab = |store, name: &'static str| {
            let on = lib.catalog == store;
            self.button(cx, name, name, LibraryTab(store))
                .bg(rgb(p.bg))
                .rounded_none()
                .border_0()
                .border_b_2()
                .border_color(rgb(if on { p.accent } else { p.line }))
                .text_color(rgb(if on { p.accent } else { p.muted }))
                .font_weight(gpui::FontWeight::SEMIBOLD)
        };
        let filters = lib.visible().count() > 1 || lib.show_filters;
        let mut page = col().gap_3().child(
            row()
                .flex_wrap()
                .child(
                    tab(false, "My voices")
                        .aria_selected(!lib.catalog)
                        .gap_1()
                        .child(super::icons::navigation(
                            Page::Speech,
                            if lib.catalog { p.muted } else { p.accent },
                        )),
                )
                .child(
                    tab(true, "Downloads")
                        .aria_selected(lib.catalog)
                        .gap_1()
                        .child(super::icons::navigation(
                            Page::Updates,
                            if lib.catalog { p.accent } else { p.muted },
                        )),
                )
                .child(div().flex_1())
                .when(filters, |r| {
                    r.child(self.button(
                        cx,
                        "filters",
                        if lib.show_filters {
                            "Clear filters"
                        } else {
                            "Filter…"
                        },
                        ToggleFilters,
                    ))
                }),
        );
        if !lib.catalog
            && let Some(previous) = self.previous_voices(cx)
        {
            page = page.child(previous);
        }
        if !lib.data["items"].is_array() {
            return page.child(if self.error {
                self.state_note(
                    "Voice library unavailable",
                    "Choose Refresh to list the local model files again.",
                )
            } else {
                self.state_note(
                    "Checking local voices…",
                    "Reading installed models and linked files.",
                )
            });
        }
        if lib.catalog {
            page = page.child(hint(
                "Review the license before downloading. Assign a voice under My voices.",
            ));
        }
        if !lib.catalog {
            let target = self.assistant();
            let voice = self.saved_voice_label(target);
            page = page.child(
                col()
                    .gap_2()
                    .child(
                        row()
                            .flex_wrap()
                            .gap_3()
                            .child(heading("Assign to"))
                            .child(self.speech_tabs(cx)),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(hint("Saved voice").text_color(rgb(p.muted)).opacity(1.))
                            .child(
                                div()
                                    .debug_selector(|| "library-voice-label".into())
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .when(self.compact, |v| {
                                        v.text_size(px(14.)).line_height(px(18.))
                                    })
                                    .child(voice),
                            ),
                    ),
            );
        }
        if lib.show_filters {
            let mut bar = row().flex_wrap();
            for (key, title) in FILTERS {
                let choices = self.choices(Form::Filter, key);
                if choices.len() > 2 {
                    let value = value_label(key, &lib.filter[key]);
                    bar = bar.child(
                        self.button(
                            cx,
                            key,
                            format!("{title}: {value} ▾"),
                            ShowOptions(Form::Filter, key, title, choices),
                        )
                        .max_w(gpui::px(225.))
                        .overflow_hidden()
                        .track_focus(&self.keyboard.picker_handle(Form::Filter, key, cx)),
                    );
                }
            }
            page = page.child(bar);
        }
        let mut models = vec![];
        let mut rows: Vec<_> = lib.rows().collect();
        if lib.catalog {
            rows.sort_by_key(|m| m["installed"] == true);
        }
        for m in rows {
            let id = m["id"].as_str().unwrap();
            let engine = m["engine"].as_str().unwrap();
            let lang = m["language"].as_str().unwrap_or("");
            let mut actions = row().flex_wrap().gap(px(6.));
            let mut model = col()
                .min_w_0()
                .flex_1()
                .gap(px(4.))
                .child(heading(label(m)));
            if lib.catalog {
                let (_, url) = license(engine);
                let terms = if engine == "piper" {
                    "MIT"
                } else {
                    "Apache 2.0"
                };
                model = model.child(hint(format!(
                    "{lang} · {terms} · {}",
                    size(&m["download_bytes"])
                )));
                actions =
                    actions.child(self.button(cx, format!("source-{id}"), "Source", Link(url)));
                if m["installable"] == true {
                    actions = actions.child(self.primary(
                        cx,
                        format!("download-{id}"),
                        "Download…",
                        self.download_intent(m),
                    ));
                } else if m["installed"] == true {
                    actions = actions.child(hint(status(m)));
                } else {
                    actions = actions.child(hint("Location unavailable"));
                }
            } else {
                model = model.child(hint(model_summary(m)));
                let owners = assigned_profiles(m, &self.info["current"]);
                if !owners.is_empty() {
                    model = model.child(hint(format!("Assigned to {}", owners.join(" · "))));
                } else if m["assigned"] == true {
                    model =
                        model.child(hint("Referenced by a saved voice profile or shared files."));
                }
                if m["ready"] == true {
                    let target = self.assistant();
                    let current = assigned_to_current(m, &self.info["current"], target);
                    if current {
                        actions = actions.child(self.button(
                            cx,
                            format!("assign-{id}"),
                            format!("Edit {} voice", target.label()),
                            OpenAssistant(target, false),
                        ));
                    } else {
                        let preferred =
                            crate::speech_profiles::language(&self.info["current"], target.id());
                        if let Some(lang) =
                            model_language(m).filter(|l| !l.eq_ignore_ascii_case(preferred))
                        {
                            model = model.child(hint(format!("Changes {}’s spoken language from {preferred} to {lang} when you apply.", target.label())));
                        } else if model_language(m).is_none() {
                            model = model.child(hint(format!(
                                "Language unknown. Check this voice in {preferred} before applying."
                            )));
                        }
                        actions = actions.child(
                            self.primary(
                                cx,
                                format!("assign-{id}"),
                                format!("Use for {}…", target.label()),
                                AssignVoice(m.clone()),
                            )
                            .aria_label(gpui::SharedString::from(format!(
                                "Use for {}… · {}",
                                target.label(),
                                label(m)
                            ))),
                        );
                    }
                    let selector = format!("library-sample-{id}");
                    let preview = if self.preview_gate().is_some() {
                        "View sample"
                    } else {
                        "Preview…"
                    };
                    actions = actions.child(
                        self.button(
                            cx,
                            format!("preview-{id}"),
                            preview,
                            TestModel(json!({"op":"preview","id":id,"before":m["profile"]})),
                        )
                        .when(preview == "Preview…", |b| {
                            b.gap_1()
                                .child(super::icons::quick(super::icons::Quick::Play, p.accent))
                        })
                        .aria_label(gpui::SharedString::from(format!(
                            "{} · {}",
                            preview,
                            label(m)
                        )))
                        .debug_selector(move || selector.clone()),
                    );
                }
                let manage = if m["ready"] == true {
                    "Manage…"
                } else if m["managed"] == true {
                    model = model.child(hint(
                        "Unavailable. Check the files before downloading a replacement.",
                    ));
                    "Repair options…"
                } else if m["origin"] == "linked" && m["pair_id"].is_string() {
                    model = model.child(hint(
                        "Silent until you relink the original model and companion file.",
                    ));
                    "Restore link…"
                } else {
                    model = model.child(hint(
                        "Playback is blocked. Check the files or add a verified pair.",
                    ));
                    "Check files…"
                };
                actions = actions.child(
                    self.button(
                        cx,
                        format!("manage-{id}"),
                        manage,
                        Run(Action::Library(json!({"op":"options","id":id}))),
                    )
                    .aria_label(gpui::SharedString::from(format!("{manage} {}", label(m)))),
                );
            }
            let selector = format!("model-{id}");
            let model = row()
                .items_start()
                .gap_3()
                .py(px(if self.compact { 10. } else { 16. }))
                .border_t_1()
                .border_color(rgb(p.line))
                .child(super::signal::source(engine, self.palette.dark()))
                .child(model.child(actions.mt_1()));
            models.push(model.debug_selector(move || selector));
        }
        if models.is_empty() {
            models.push(if lib.visible().next().is_some() {
                self.state_note("No matches", "Choose Clear filters to show all voices.")
            } else if lib.catalog {
                self.state_note(
                    "No downloads listed",
                    "Choose Refresh to check the catalog again.",
                )
            } else {
                self.state_note(
                    "No local models added",
                    "You can use a system voice, browse Downloads or add your own files below.",
                )
            });
        }
        page = page.child(
            self.flow
                .show(super::flow::Part::Models, col().children(models)),
        );
        if !lib.catalog && lib.visible().next().is_some() {
            page = page.child(hint(format!(
                "{} including linked files",
                size(&lib.data["bytes"])
            )));
        }
        if !lib.catalog {
            let target = self.assistant();
            page = page.child(setting(
                "System voices",
                "",
                self.button(
                    cx,
                    "system-voices",
                    format!("Open {} settings", target.label()),
                    OpenAssistant(target, false),
                ),
            ));
            page = page.child(self.block(
                "Add local files",
                vec![
                    hint("Piper .onnx + .onnx.json  ·  Kokoro .onnx + .bin").py_2(),
                    setting(
                        "Link originals",
                        "Relink if you move the files.",
                        self.button(cx, "link-model", "Link files…", ImportVoice("import")),
                    ),
                    setting(
                        "Keep a private copy",
                        "Uses disk space. Works without the originals.",
                        self.button(cx, "copy-model", "Copy files…", ImportVoice("copy")),
                    ),
                ],
            ));
        }
        page.child(row().child(self.button(
            cx,
            "manage-models",
            "Engine settings",
            Navigate(Page::Models),
        )))
    }
    fn download_intent(&self, m: &Value) -> super::Intent {
        let engine = m["engine"].as_str().unwrap();
        let (description, url) = license(engine);
        Confirm(
            format!("Download {}?", label(m)),
            format!(
                "{description}. Review the license at {url} before accepting. Only the official download will be replaced."
            ),
            Action::Download(engine.into()),
        )
    }
    fn model_detail(&self, cx: &Context<Self>) -> Div {
        let lib = &self.library;
        let m = &lib.detail;
        let engine = m["engine"].as_str().unwrap();
        let path = m["model"].as_str().unwrap();
        let mut page = col()
            .gap_4()
            .child(
                row()
                    .flex_wrap()
                    .child(self.button(cx, "models-back", "Back", LibraryBack))
                    .child(heading(label(m))),
            )
            .child(hint(model_summary(m)));
        if m["ready"] == true && lib.options.is_object() {
            let fields = if engine == "piper" {
                &[("piper_length_scale", "Speech length")][..]
            } else {
                &[("voice", "Voice"), ("lang", "Language"), ("speed", "Speed")][..]
            };
            let profile = fields
                .iter()
                .map(|&(key, title)| self.picker(cx, Form::Profile, key, title))
                .collect();
            let mut actions = row()
                .flex_wrap()
                .child(self.button(
                    cx,
                    "model-test",
                    self.test_label(),
                    TestModel(lib.profile_request("preview")),
                ))
                .child(self.button(cx, "verify", "Verify", Run(lib.profile_action("verify"))));
            if m["active"] != true && !lib.profile.dirty() {
                actions = actions.child(self.primary(
                    cx,
                    "activate",
                    "Set as default…",
                    Confirm(
                        "Change the default engine?".into(),
                        format!(
                            "Use {} for manual playback and assistants without a saved voice.",
                            label(m)
                        ),
                        lib.profile_action("activate"),
                    ),
                ));
            }
            page = page
                .child(self.block("Voice profile", profile))
                .child(actions);
        } else {
            page = page.child(hint(match m["status"].as_str() {
                Some("unavailable") => {
                    "The files are missing or inaccessible. This voice will stay silent."
                }
                Some("changed") => "The files no longer match the saved pair. Playback is blocked.",
                _ => "Model files are incomplete or incompatible.",
            }));
        }
        let managed = m["managed"] == true;
        let copy = m["origin"] == "copy";
        let mut files = vec![setting(
            if managed {
                "Official files"
            } else if copy {
                "Copied files"
            } else {
                "Linked files"
            },
            path,
            row().when(m["status"] != "unavailable", |r| {
                r.child(self.button(cx, "reveal", "Show files", Reveal(path.into())))
            }),
        )];
        if !lib.profile.dirty() {
            if !managed && !copy && m["ready"] != true && m["pair_id"].is_string() {
                files.push(setting(
                    "Restore link",
                    "Choose the original pair at its current location.",
                    self.button(cx, "relink", "Relink…", ImportVoice("relink")),
                ));
            }
            if managed {
                files.push(setting(
                    "Repair",
                    "Download a verified replacement.",
                    self.button(cx, "repair", "Repair…", self.download_intent(m)),
                ));
            }
            if m["removable"] == true {
                let (title, body, action) = if managed {
                    (
                        "Remove",
                        format!("Delete {} of managed files?", size(&m["size"])),
                        Action::RemoveVoice(engine.into()),
                    )
                } else if copy {
                    (
                        "Delete copy",
                        format!(
                            "Remove {} from this library. The original files stay on disk.",
                            size(&m["size"])
                        ),
                        Action::Library(
                            json!({"op":"delete_copy","id":m["id"],"pair_id":m["pair_id"]}),
                        ),
                    )
                } else {
                    (
                        "Unlink",
                        "The original files will stay on disk.".into(),
                        Action::Library(json!({"op":"forget","id":m["id"]})),
                    )
                };
                files.push(setting(
                    title,
                    body.clone(),
                    self.button(
                        cx,
                        "remove",
                        format!("{title}…"),
                        Confirm(format!("{title} {}?", label(m)), body, action),
                    ),
                ));
            } else {
                files.push(hint("In-use or unverified files cannot be removed."));
            }
        }
        page.child(self.block("Storage", files))
    }
}
