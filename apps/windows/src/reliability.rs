use crate::{
    theme::{self, ButtonKind, Page, Palette, BG, GOLD, MUTED, TEXT},
    view::{self, Locale},
};
use native_windows_gui as nwg;
use serde::Deserialize;
use std::{cell::Cell, collections::HashMap, rc::Rc};

#[derive(Deserialize)]
pub struct Report {
    health: String,
    recommendations: Vec<Recommendation>,
    deliveries: Vec<Delivery>,
    queue: Queue,
}
#[derive(Deserialize)]
struct Recommendation {
    title: String,
    detail: String,
    action: String,
}
#[derive(Deserialize)]
struct Delivery {
    phase: String,
    state: String,
    backend: Option<String>,
}
#[derive(Deserialize)]
struct Queue {
    active: u64,
    stale: u64,
    expired: u64,
}

#[derive(Deserialize)]
pub struct Storage {
    eligible_files: u64,
    eligible_bytes: u64,
    removed_files: u64,
    removed_bytes: u64,
    already_running: bool,
}
impl Storage {
    pub fn review(&self, owner: &nwg::Window, cleaned: bool, l: Locale) -> bool {
        let title = l.t("Storage and cleanup", "Depolama ve temizlik");
        let question = !cleaned && !self.already_running && self.eligible_files > 0;
        let message = if self.already_running {
            l.t("Cleanup is already running.", "Temizlik işlemi sürüyor.")
                .into()
        } else if cleaned {
            format!(
                "{} {} ({:.1} KiB).",
                self.removed_files,
                l.t("files removed", "dosya silindi"),
                self.removed_bytes as f64 / 1024.
            )
        } else if question {
            format!(
                "{} {} ({:.1} KiB).\n\n{}",
                self.eligible_files,
                l.t(
                    "rotated log files older than seven days",
                    "yedi günden eski arşivlenmiş günlük dosyası"
                ),
                self.eligible_bytes as f64 / 1024.,
                l.t(
                    "Clean these files now?",
                    "Bu dosyalar şimdi temizlensin mi?"
                )
            )
        } else {
            l.t(
                "There are no rotated log files older than seven days to clean.",
                "Temizlenecek yedi günden eski arşivlenmiş günlük yok.",
            )
            .into()
        };
        if question {
            return nwg::modal_message(
                owner,
                &nwg::MessageParams {
                    title,
                    content: &message,
                    buttons: nwg::MessageButtons::YesNo,
                    icons: nwg::MessageIcons::Question,
                },
            ) == nwg::MessageChoice::Yes;
        }
        nwg::modal_info_message(owner, title, &message);
        false
    }
}

pub struct Center {
    pub window: nwg::Window,
    health: nwg::Label,
    recommendations: nwg::Label,
    deliveries: nwg::Label,
    _headings: Vec<nwg::Label>,
    buttons: Vec<(&'static str, nwg::Button)>,
    _fonts: Vec<nwg::Font>,
    handler: Option<nwg::RawEventHandler>,
    lang: Locale,
}
impl Center {
    pub fn new(parent: &nwg::Window, l: Locale) -> Result<Self, nwg::NwgError> {
        let mut window = nwg::Window::default();
        nwg::Window::builder()
            .parent(Some(parent))
            .title(l.t("Reliability Center", "Durum merkezi"))
            .flags(nwg::WindowFlags::WINDOW)
            .size((theme::compact(730), theme::compact(674)))
            .center(true)
            .build(&mut window)?;
        let body = view::font("Segoe UI", 17, 400)?;
        let strong = view::font("Segoe UI", 19, 600)?;
        let mut palette = Palette {
            page: Rc::new(Cell::new(Page::Reliability)),
            labels: HashMap::new(),
            buttons: HashMap::new(),
            glyph_font: strong.handle,
        };
        let mut label = |text, rect, font, color| {
            let control = view::label(&window, text, rect, font)?;
            palette
                .labels
                .insert(control.handle.hwnd().unwrap(), (color, BG));
            Ok::<_, nwg::NwgError>(control)
        };
        let headings = vec![
            label(
                l.t("Runtime and queue", "Çalışma zamanı ve kuyruk"),
                [25, 16, 595, 30],
                &strong,
                GOLD,
            )?,
            label(
                l.t("Recommendations", "Öneriler"),
                [25, 100, 670, 30],
                &strong,
                GOLD,
            )?,
            label(
                l.t("Recent deliveries", "Son bildirimler"),
                [25, 287, 670, 30],
                &strong,
                GOLD,
            )?,
            label(l.t("Files", "Dosyalar"), [25, 526, 670, 30], &strong, GOLD)?,
        ];
        let health = label("…", [25, 52, 670, 42], &body, TEXT)?;
        let recommendations = label("…", [25, 137, 670, 86], &body, TEXT)?;
        let deliveries = label("…", [25, 325, 670, 190], &body, MUTED)?;
        let mut buttons = Vec::new();
        for (key, name, bounds) in [
            (
                "restart-runtime",
                l.t("Restart runtime", "Yeniden başlat"),
                [25, 232, 202, 40],
            ),
            (
                "prune-expired",
                l.t("Remove expired", "Süresi dolanları sil"),
                [239, 232, 213, 40],
            ),
            (
                "test-tts",
                l.t("Test voice", "Sesi dene"),
                [464, 232, 140, 40],
            ),
            (
                "watcher-file",
                l.t("Watcher log", "İzleyici günlüğü"),
                [25, 565, 198, 40],
            ),
            (
                "worker-file",
                l.t("Worker log", "Ses işleyici günlüğü"),
                [236, 565, 198, 40],
            ),
            (
                "config-file",
                l.t("Config", "Yapılandırma"),
                [447, 565, 148, 40],
            ),
            ("refresh", l.t("Refresh", "Yenile"), [565, 617, 124, 39]),
        ] {
            let b = view::button(&window, name, bounds, &body)?;
            palette
                .buttons
                .insert(b.handle.hwnd().unwrap(), ButtonKind::Action);
            buttons.push((key, b));
        }
        let handler = theme::bind_assistant(&window, palette)?;
        Ok(Self {
            window,
            health,
            recommendations,
            deliveries,
            _headings: headings,
            buttons,
            _fonts: vec![body, strong],
            handler: Some(handler),
            lang: l,
        })
    }
    pub fn button(&self, h: nwg::ControlHandle) -> Option<&'static str> {
        self.buttons
            .iter()
            .find(|(_, b)| b.handle == h)
            .map(|(key, _)| *key)
    }
    pub fn loading(&self) {
        self.health
            .set_text(self.lang.t("Reading runtime status…", "Durum okunuyor…"));
        self.recommendations.set_text("");
        self.deliveries.set_text("");
        for (_, b) in &self.buttons {
            b.set_enabled(false);
        }
    }
    pub fn failed(&self) {
        self.health
            .set_text(self.lang.t("Status unavailable", "Durum okunamadı"));
        for (key, b) in &self.buttons {
            b.set_enabled(*key == "refresh" || key.ends_with("-file"));
        }
    }
    pub fn display(&self, report: &Report) {
        let q = &report.queue;
        let l = self.lang;
        let state = match report.health.as_str() {
            "healthy" => l.t("Healthy", "Sağlıklı"),
            "degraded" => l.t("Needs attention", "İnceleme gerekli"),
            _ => l.t("Action required", "İşlem gerekli"),
        };
        self.health.set_text(&format!(
            "{state}   ·   {} {}   ·   {} {}   ·   {} {}",
            q.active,
            l.t("active", "etkin"),
            q.expired,
            l.t("expired", "süresi dolmuş"),
            q.stale,
            l.t("stale", "beklemiş")
        ));
        let recommendations = report
            .recommendations
            .iter()
            .map(|r| format!("{} · {}", r.title, r.detail))
            .collect::<Vec<_>>();
        let guidance = recommendations.join("\r\n");
        self.recommendations.set_text(if guidance.is_empty() {
            l.t(
                "No recovery actions needed.",
                "Kurtarma işlemine gerek yok.",
            )
        } else {
            &guidance
        });
        let history = report
            .deliveries
            .iter()
            .take(8)
            .map(|row| {
                let backend = row.backend.as_deref().unwrap_or("");
                [row.phase.as_str(), row.state.as_str(), backend]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        self.deliveries.set_text(if history.is_empty() {
            l.t("No recent deliveries.", "Yakın zamanda bildirim yok.")
        } else {
            &history
        });
        for (key, b) in &self.buttons {
            b.set_enabled(
                *key != "prune-expired" || report.recommendations.iter().any(|r| r.action == *key),
            );
        }
    }
}
impl Drop for Center {
    fn drop(&mut self) {
        if let Some(h) = self.handler.take() {
            let _ = nwg::unbind_raw_event_handler(&h);
        }
    }
}
