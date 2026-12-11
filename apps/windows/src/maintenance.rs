use crate::{runtime::Runtime, view::Locale, App};
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub fn release_label(l: Locale, tag: &str, available: bool) -> String {
    let state = if available {
        l.t("Available", "Yeni sürüm")
    } else {
        l.t("Up to date", "Güncel")
    };
    format!("{state} · {tag}")
}

#[derive(Deserialize)]
struct Release {
    latest: String,
    available: bool,
}

#[derive(Deserialize)]
struct ResultStatus {
    release: Option<Release>,
}

#[derive(Default)]
pub struct Monitor {
    last: Cell<Option<Instant>>,
    worker: RefCell<Option<(u64, JoinHandle<Option<Release>>)>>,
}
impl Monitor {
    pub fn tick(&self, app: &App) {
        let generation = app.generation.get();
        let mut worker = self.worker.borrow_mut();
        if worker.as_ref().is_some_and(|(_, job)| job.is_finished()) {
            let (started, job) = worker.take().unwrap();
            if let Ok(Some(release)) = job.join() {
                if started == generation && !app.busy.get() {
                    app.ui.update_status.set_text(&release_label(
                        app.lang,
                        &release.latest,
                        release.available,
                    ));
                }
            }
        }
        let eligible = app.online.get()
            && !app.busy.get()
            && app.ui.window.enabled()
            && app.state.borrow().as_ref().is_some_and(|s| {
                let settings = &s.inspect.current.maintenance;
                s.inspect.config_exists
                    && (settings.update_check_enabled || settings.cleanup_enabled)
            });
        if !eligible
            || worker.is_some()
            || self
                .last
                .get()
                .is_some_and(|last| last.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        self.last.set(Some(Instant::now()));
        let runtime: Runtime = app.runtime.clone();
        *worker = Some((
            generation,
            std::thread::spawn(move || {
                let output = runtime.run(&["maintenance", "tick", "--json"], None).ok()?;
                serde_json::from_str::<ResultStatus>(&output).ok()?.release
            }),
        ));
    }
}
