use super::{
    Desktop, Form,
    Intent::*,
    controls::*,
    preferences::shorten,
    state::{Draft, Page, value_label},
};
use crate::runtime::{Action, Transfer};
use gpui::{Context, Div, PathPromptOptions, prelude::*};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Library {
    pub data: Value,
    pub profile: Draft,
    pub options: Value,
    pub filter: Value,
    pub catalog: bool,
    pub show_filters: bool,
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
    pub fn close_detail(&mut self) {
        self.detail = Value::Null;
        self.profile = Draft::default();
        self.options = Value::Null;
    }
    pub fn profile_action(&self, op: &str) -> Action {
        Action::Library(
            json!({"op":op,"id":self.detail["id"],"before":self.detail["profile"],"profile":self.profile.values}),
        )
    }
}
fn size(v: &Value) -> String {
    format!("{:.1} MB", v.as_u64().unwrap_or_default() as f64 / 1e6)
}
fn label(m: &Value) -> String {
    if m["engine"] == "kokoro" && m["managed"] == true {
        return "Kokoro v1.0".into();
    }
    format!(
        "{} · {}",
        value_label("engine", &m["engine"]),
        shorten(m["name"].as_str().unwrap_or("Model"), 30)
    )
}
fn status(m: &Value) -> &'static str {
    if m["ready"] != true {
        "Missing or incomplete"
    } else if m["active"] == true {
        "Active"
    } else if m["fallback"] == true {
        "Fallback"
    } else if m["assigned"] == true {
        "Assigned"
    } else {
        "Installed"
    }
}
impl Desktop {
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
                Some("list") => {
                    self.library.close_detail();
                    self.library.data = data;
                    self.library.filter = json!({});
                    self.dispatch(Action::Inspect, cx);
                    return;
                }
                Some("options") => {
                    self.library.profile.refresh(&data["row"]["profile"]);
                    self.library.options = data["options"].clone();
                    self.library.detail = data["row"].clone();
                    return;
                }
                Some("preview" | "verify") => {
                    self.message(data["message"].as_str().unwrap_or("Checked."), false);
                    return;
                }
                _ => {}
            }
        }
        self.library.close_detail();
        self.library.catalog = false;
        self.library.filter = json!({});
        self.dispatch(Action::Library(json!({"op":"list"})), cx);
        self.message(
            data["message"].as_str().unwrap_or("Library updated."),
            false,
        );
    }
    pub(super) fn import_voice(&mut self, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Select ONNX or ONNX + BIN".into()),
        });
        cx.spawn(async move |this,cx| {
            let result = selection.await;
            let _ = this.update(cx,|view,cx| {
                if view.page != Page::Library || view.busy() || view.overlay.is_some() || !view.library.detail.is_null() {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        let file = |ext:&str| paths.iter().find(|p|p.extension().is_some_and(|s|s==ext));
                        let action = match (file("onnx"),file("bin"),paths.len()) {
                            (Some(model),None,1) => json!({"op":"import","engine":"piper","model":model}),
                            (Some(model),Some(bank),2) => json!({"op":"import","engine":"kokoro","model":model,"bank":bank}),
                            _ => {
                                view.message("Choose one Piper ONNX, or a Kokoro ONNX and BIN together.",true);
                                cx.notify();
                                return;
                            }
                        };
                        view.overlay=Some(super::Overlay::Confirm(
                            "Link a trusted model?".into(),
                            "Only link files you trust. A local synthesis check will run before linking. The files stay where they are.".into(),
                            Action::Library(action),
                        ));
                    }
                    Ok(Ok(None)) => {}
                    _ => view.message("Unable to open the file picker.",true),
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn library_page(&self, cx: &Context<Self>) -> Div {
        let lib = &self.library;
        if !lib.detail.is_null() {
            return self.model_detail(cx);
        }
        let tab = |store, name: &'static str| {
            if lib.catalog == store {
                self.primary(cx, name, name, LibraryTab(store))
            } else {
                self.button(cx, name, name, LibraryTab(store))
            }
        };
        let mut page = col().gap_4().child(
            row()
                .flex_wrap()
                .child(tab(false, "Installed"))
                .child(tab(true, "Catalog"))
                .child(self.button(cx, "link-model", "Link files…", ImportVoice)),
        );
        if lib.visible().count() > 1 {
            let mut bar = row().flex_wrap();
            if lib.show_filters {
                for (key, title) in FILTERS {
                    let choices = self.choices(Form::Filter, key);
                    if choices.len() > 2 {
                        let value = shorten(&value_label(key, &lib.filter[key]), 18);
                        bar = bar.child(
                            self.button(
                                cx,
                                key,
                                format!("{title}: {value} ▾"),
                                ShowOptions(Form::Filter, key, title, choices),
                            )
                            .track_focus(&self.keyboard.picker_handle(Form::Filter, key, cx)),
                        );
                    }
                }
            }
            page = page.child(bar.child(self.button(
                cx,
                "filters",
                if lib.show_filters {
                    "Clear filters"
                } else {
                    "Filter…"
                },
                ToggleFilters,
            )));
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
            let mut actions = row().flex_wrap();
            let mut model = col().py_2().gap_2();
            if lib.catalog {
                let (_, url) = license(engine);
                let terms = if engine == "piper" {
                    "MIT"
                } else {
                    "Apache 2.0"
                };
                model = model.child(heading(label(m))).child(hint(format!(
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
                let kind = if m["managed"] == true {
                    "Managed"
                } else {
                    "Linked"
                };
                model = model.child(heading(label(m))).child(hint(format!(
                    "{} · {lang} · {kind} · {}",
                    status(m),
                    size(&m["size"])
                )));
                if m["ready"] == true {
                    actions = actions.child(self.button(
                        cx,
                        format!("preview-{id}"),
                        "Preview",
                        Run(Action::Library(json!({"op":"preview","id":id}))),
                    ));
                }
                actions = actions.child(self.button(
                    cx,
                    format!("manage-{id}"),
                    "Manage…",
                    Run(Action::Library(json!({"op":"options","id":id}))),
                ));
            }
            models.push(model.child(actions));
        }
        if models.is_empty() {
            models.push(hint(if lib.visible().next().is_some() {
                "No matches. Select All to clear a filter."
            } else {
                "No models installed. Choose a download from Catalog or link your own files."
            }));
        }
        page = page.child(self.block(
            if lib.catalog {
                "Available downloads"
            } else {
                "On this computer"
            },
            models,
        ));
        if !lib.catalog {
            page = page.child(hint(format!(
                "{} in model files, including linked files.",
                size(&lib.data["bytes"])
            )));
        }
        page
    }
    fn download_intent(&self, m: &Value) -> super::Intent {
        let engine = m["engine"].as_str().unwrap();
        let (description, url) = license(engine);
        Confirm(
            format!("Download {}?", label(m)),
            format!(
                "{description}. Review the license at {url} before accepting. This replaces any existing managed copy."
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
            .child(hint(format!(
                "{} · {} · {}",
                status(m),
                m["language"].as_str().unwrap_or(""),
                size(&m["size"])
            )));
        if m["ready"] == true && lib.options.is_object() {
            let fields = if engine == "piper" {
                &[("piper_length_scale", "Length scale")][..]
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
                    "Preview",
                    Run(lib.profile_action("preview")),
                ))
                .child(self.button(cx, "verify", "Verify", Run(lib.profile_action("verify"))));
            if m["active"] != true && !lib.profile.dirty() {
                actions=actions.child(self.primary(cx,"activate","Use model…",Confirm("Change active voice?".into(),format!("Use {} for speech. Check that your assistant instructions match the model language.",label(m)),lib.profile_action("activate"))));
            }
            page = page
                .child(self.block("Voice profile", profile))
                .child(actions);
        } else {
            page = page.child(hint("Model files are incomplete or incompatible."));
        }
        let managed = m["managed"] == true;
        let mut files = vec![setting(
            if managed {
                "Managed files"
            } else {
                "Linked files"
            },
            shorten(path, 45),
            self.button(cx, "reveal", "Show files", Reveal(path.into())),
        )];
        if !lib.profile.dirty() {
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
