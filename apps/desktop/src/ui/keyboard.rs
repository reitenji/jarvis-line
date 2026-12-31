//! Local shortcuts, initial focus and single-selection list boxes.
use super::{Desktop, Form, Intent, Overlay, state::Page};
use gpui::{Context, Div, FocusHandle, KeyDownEvent, ScrollHandle, Window, prelude::*, px};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

gpui::actions!(jarvis, [RevealControl]);

// Tab can focus a clipped control. Reveal its label or switch thumb with
// enough room for the outline, without changing scroll during mouse use.
pub(super) fn revealable(el: Div, cx: &Context<Desktop>) -> Div {
    let bounds = Rc::new(Cell::new(None));
    let painted = bounds.clone();
    el.on_children_prepainted(move |children, _, _| painted.set(children.first().copied()))
        .on_action(cx.listener(move |view, _: &RevealControl, window, cx| {
            if let Some(control) = bounds.get()
                && view
                    .keyboard
                    .region
                    .as_ref()
                    .is_some_and(|r| r.contains_focused(window, cx))
            {
                let scroll = &view.keyboard.content;
                let visible = scroll.bounds();
                let target = control.dilate(px(14.));
                let mut offset = scroll.offset();
                let aligned = offset.y + (visible.top() - target.top());
                // Reveal the first section heading even when its control is still visible.
                if offset.y < px(0.) && aligned > px(-64.) {
                    offset.y = px(0.);
                } else if target.top() < visible.top() {
                    offset.y = aligned;
                } else if target.bottom() > visible.bottom() {
                    offset.y -= target.bottom() - visible.bottom();
                } else {
                    return;
                }
                scroll.set_offset(offset);
                cx.notify();
            }
        }))
}

#[derive(Default)]
pub(super) struct Keyboard {
    pub(super) content: ScrollHandle,
    pub(super) sheet: ScrollHandle,
    first_nav: Option<FocusHandle>,
    pub(super) output_focused: bool,
    title_window: Option<gpui::WindowId>,
    library_list: Option<ScrollHandle>,
    region: Option<FocusHandle>,
    page: Option<Page>,
    root: Option<FocusHandle>,
    dialog: Option<FocusHandle>,
    previous: Option<FocusHandle>,
    pub(super) other_dialog_button: Option<FocusHandle>,
    pickers: RefCell<HashMap<(Form, &'static str), FocusHandle>>,
}

impl Keyboard {
    pub(super) fn first_nav(&self) -> Option<&FocusHandle> {
        self.first_nav.as_ref()
    }
    pub(super) fn region(&mut self, cx: &Context<Desktop>) -> FocusHandle {
        self.region.get_or_insert_with(|| cx.focus_handle()).clone()
    }
    pub(super) fn picker_handle(
        &self,
        form: Form,
        key: &'static str,
        cx: &Context<Desktop>,
    ) -> FocusHandle {
        self.pickers
            .borrow_mut()
            .entry((form, key))
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }
    pub(super) fn language_back(&self, cx: &Context<Desktop>) -> FocusHandle {
        self.picker_handle(Form::Speaker, "back-to-language", cx)
    }
    pub(super) fn root(
        &mut self,
        page: Page,
        quick: bool,
        model_detail: bool,
        overlay: bool,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> FocusHandle {
        if overlay && self.dialog.is_none() {
            // A review opened from the tray has no window until this draw.
            self.changed_overlay(true, window, cx);
        }
        if !overlay && self.dialog.is_some() {
            // The runtime can close an overlay when the connection drops.
            self.changed_overlay(false, window, cx);
        }
        let page_changed = self.page.replace(page) != Some(page);
        let id = window.window_handle().window_id();
        if page_changed || self.title_window != Some(id) {
            self.title_window = Some(id);
            let name = if quick { "Quick controls" } else { page.name() };
            window.set_window_title(&format!("{name} — Jarvis Line"));
        }
        if quick {
            self.output_focused = self
                .picker_handle(Form::Settings, "output_device", cx)
                .is_focused(window);
        } else {
            self.first_nav
                .get_or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        if page_changed {
            self.content = ScrollHandle::new();
            self.library_list = None;
        }
        // A detail view has its own scroll extent. Keep the filtered list intact.
        if model_detail {
            if self.library_list.is_none() {
                self.library_list = Some(std::mem::take(&mut self.content));
            }
        } else if let Some(list) = self.library_list.take() {
            self.content = list;
        }
        let root = self.root.get_or_insert_with(|| cx.focus_handle());
        if page_changed || window.focused(cx).is_none() {
            window.focus(self.dialog.as_ref().unwrap_or(root), cx);
        }
        root.clone()
    }
    pub(super) fn changed_overlay(
        &mut self,
        opened: bool,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) {
        self.sheet = ScrollHandle::new();
        if opened {
            self.previous = window.focused(cx);
            let focus = cx.focus_handle().tab_stop(true);
            window.focus(&focus, cx);
            self.dialog = Some(focus);
            self.other_dialog_button = Some(cx.focus_handle().tab_stop(true));
        } else {
            self.dialog = None;
            self.other_dialog_button = None;
            let previous = self.previous.take();
            // A button with a generated handle may no longer exist on return.
            if let Some(handle) = previous
                .as_ref()
                .filter(|h| self.pickers.borrow().values().any(|item| item == *h))
                .or(self.root.as_ref())
            {
                window.focus(handle, cx);
            }
        }
    }
    pub(super) fn dialog(&self) -> Option<FocusHandle> {
        self.dialog.clone()
    }
    // Capture once before GPUI can map horizontal input to vertical scrolling
    // or apply the same wheel event to a scrollable parent.
    pub(super) fn settings_scroll(
        &self,
        overlay: Option<&Overlay>,
        activity: bool,
    ) -> impl IntoElement + use<> {
        use gpui::{DispatchPhase, ScrollDelta, ScrollEvent, ScrollSource};
        let modal = overlay.is_some();
        let surface = if modal { &self.sheet } else { &self.content }.clone();
        let list = match overlay {
            Some(Overlay::Options(picker)) => Some(picker.scroll.clone()),
            _ => None,
        };
        gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let view = window.current_view();
                window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.source != ScrollSource::Pointer {
                        return;
                    }
                    if !surface.bounds().contains(&event.position) {
                        if modal {
                            cx.stop_propagation();
                        }
                        return;
                    }
                    let target = list
                        .as_ref()
                        .filter(|l| l.bounds().contains(&event.position))
                        .unwrap_or(&surface);
                    cx.stop_propagation();
                    let (gain, line, cap, fraction) = if list.is_some() {
                        (0.8, 28., 52., 0.24)
                    } else if modal {
                        (0.2, 10., 16., 0.1)
                    } else if activity {
                        (1., 32., 64., 0.2)
                    } else {
                        (0.5, 16., 24., 0.1)
                    };
                    let step = match event.delta {
                        ScrollDelta::Pixels(d) => {
                            if d.x.abs() > d.y.abs() {
                                return;
                            }
                            // Preserve fine positioning, soften the accelerated part of a swipe.
                            let y = f32::from(d.y);
                            let fine = y.clamp(-4., 4.);
                            px(fine + (y - fine) * gain)
                        }
                        ScrollDelta::Lines(d) => px(line * d.y),
                    };
                    let limit = px(cap).min(target.bounds().size.height * fraction);
                    let mut offset = target.offset();
                    let y = (offset.y + step.clamp(-limit, limit))
                        .clamp(-target.max_offset().y, px(0.));
                    if y != offset.y {
                        offset.y = y;
                        target.set_offset(offset);
                        cx.notify(view);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
    pub(super) fn scroll(&self, key: &str) -> bool {
        let scroll = &self.content;
        let mut offset = scroll.offset();
        let step = scroll.bounds().size.height * 0.85;
        let bottom = -scroll.max_offset().y;
        offset.y = match key {
            "home" => gpui::px(0.),
            "end" => bottom,
            "pageup" => offset.y + step,
            "pagedown" => offset.y - step,
            _ => return false,
        }
        .clamp(bottom, gpui::px(0.));
        scroll.set_offset(offset);
        true
    }
}

pub(super) struct Picker {
    pub form: Form,
    pub key: &'static str,
    pub name: &'static str,
    pub options: Vec<Value>,
    pub labels: Vec<String>,
    pub cursor: usize,
    pub scroll: ScrollHandle,
    grip: Rc<Cell<Option<gpui::Pixels>>>,
}

impl Picker {
    pub(super) fn scrollbar(&self, color: u32) -> impl IntoElement + use<> {
        use gpui::{
            Bounds, DispatchPhase::Capture, MouseButton::Left, MouseDownEvent, MouseMoveEvent,
            MouseUpEvent, point, size,
        };
        let scroll = self.scroll.clone();
        let grip = self.grip.clone();
        gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let bounds = scroll.bounds();
                let max = scroll.max_offset().y;
                let h = bounds.size.height;
                let length = (h * (h / (h + max).max(px(1.)))).max(px(24.));
                let travel = h - length;
                if max <= px(0.) || travel <= px(0.) {
                    grip.set(None);
                    return;
                }
                let y = bounds.top() + travel * (-scroll.offset().y / max).clamp(0., 1.);
                let track = Bounds::new(point(bounds.right(), bounds.top()), size(px(14.), h));
                let thumb = Bounds::new(point(track.left() + px(4.), y), size(px(6.), length));
                window.paint_quad(gpui::fill(thumb, gpui::rgb(color)).corner_radii(px(3.)));
                let view = window.current_view();
                let set_y = move |top: gpui::Pixels| {
                    let ratio = ((top - bounds.top()) / travel).clamp(0., 1.);
                    scroll.set_offset(point(px(0.), -max * ratio));
                };
                let drag = grip.clone();
                let jump = set_y.clone();
                window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                    if phase != Capture || e.button != Left || !track.contains(&e.position) {
                        return;
                    }
                    let off = e.position.y - y;
                    let offset = if off >= px(0.) && off <= length {
                        off
                    } else {
                        length * 0.5
                    };
                    drag.set(Some(offset));
                    jump(e.position.y - offset);
                    cx.stop_propagation();
                    cx.notify(view);
                });
                let drag = grip.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase != Capture {
                        return;
                    }
                    let Some(offset) = drag.get() else { return };
                    if e.pressed_button != Some(Left) {
                        drag.set(None);
                        return;
                    }
                    set_y(e.position.y - offset);
                    cx.stop_propagation();
                    cx.notify(view);
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == Capture && e.button == Left && grip.take().is_some() {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn event_language(&self) -> Option<&str> {
        self.key.strip_prefix("event/")?;
        self.options.first()?["language"].as_str()
    }

    pub(super) fn tone(&self, index: usize) -> Option<&'static str> {
        self.key.strip_prefix("notify/")?;
        let (mode, tone) = self.options.get(index)?.as_str()?.split_once(':')?;
        if !matches!(mode, "chime" | "both") {
            return None;
        }
        crate::speech_profiles::TONES
            .into_iter()
            .find(|&t| t == tone)
    }

    pub(super) fn new(
        view: &Desktop,
        form: Form,
        key: &'static str,
        name: &'static str,
        mut options: Vec<Value>,
        current: &Value,
    ) -> Option<Self> {
        if options.is_empty() {
            return None;
        }
        view.order_options(form, key, &mut options);
        let labels = options
            .iter()
            .map(|item| {
                if form == Form::Settings && key == "speak_mode" && item == "off" {
                    "Off · all assistants".to_string()
                } else if key.starts_with("event/") {
                    view.event_label(item)
                } else if key.starts_with("notify/") {
                    let text =
                        super::profiles::notification_label(item.as_str().unwrap_or_default());
                    if item == "chime" || item == "both" {
                        format!("{text}…")
                    } else {
                        text.rsplit(" · ").next().unwrap().to_owned()
                    }
                } else if key == "copy_from" {
                    view.copy_label(item)
                } else if key == "voice" && item.is_object() {
                    view.voice_label(item)
                } else {
                    super::state::value_label(key.rsplit('/').next().unwrap(), item)
                }
            })
            .collect();
        let cursor = options
            .iter()
            .position(|option| {
                if key.starts_with("event/") && option.is_string() {
                    &current["language"] == option
                } else if key == "output_device" {
                    &option["id"] == current
                } else {
                    option == current
                }
            })
            .unwrap_or(0);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(cursor);
        Some(Self {
            form,
            key,
            name,
            options,
            labels,
            cursor,
            scroll,
            grip: Default::default(),
        })
    }
    fn jump_to_letter(&mut self, text: &str) -> bool {
        let mut chars = text.chars();
        let Some(letter) = chars.next() else {
            return false;
        };
        if !letter.is_alphabetic() || chars.next().is_some() {
            return false;
        }
        let initial = letter.to_lowercase().next();
        let len = self.labels.len();
        // The system engine is a separate column. Match the actual voice name.
        if let Some(i) = (1..=len).map(|step| (self.cursor + step) % len).find(|&i| {
            self.labels[i]
                .trim_start_matches("System · ")
                .chars()
                .next()
                .and_then(|c| c.to_lowercase().next())
                == initial
        }) {
            self.cursor = i;
            self.scroll.scroll_to_item(i);
        }
        true
    }
    fn move_cursor(&mut self, key: &str) -> bool {
        let end = self.options.len() - 1;
        self.cursor = match key {
            "down" => (self.cursor + 1).min(end),
            "up" => self.cursor.saturating_sub(1),
            "home" => 0,
            "end" => end,
            "pageup" => self.cursor.saturating_sub(7),
            "pagedown" => (self.cursor + 7).min(end),
            _ => return false,
        };
        self.scroll.scroll_to_item(self.cursor);
        true
    }
}

impl Desktop {
    pub(super) fn current_dirty(&self) -> bool {
        match self.page {
            Page::Models => self.voice.dirty(),
            Page::Library => self.library.profile.dirty(),
            Page::Setup | Page::Review | Page::Complete => false,
            _ => self.prefs.dirty(),
        }
    }

    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.glide = None;
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.platform && !m.control
        } else {
            m.control && !m.platform
        };
        if self.sample_key(event, primary, window, cx) {
            // The editor and its buttons form one keyboard scope.
        } else if key == "f6"
            && self.overlay.is_none()
            && !self.quick
            && !event.is_held
            && !m.alt
            && !m.control
            && !m.platform
        {
            if m.shift {
                if let Some(nav) = self.keyboard.first_nav() {
                    window.focus(nav, cx);
                }
            } else {
                window.focus(&self.keyboard.region(cx), cx);
                window.focus_next(cx);
                window.dispatch_action(Box::new(RevealControl), cx);
            }
        } else if key == "tab" && !m.alt && !m.control && !m.platform {
            if let (Some(primary), Some(other)) =
                (&self.keyboard.dialog, &self.keyboard.other_dialog_button)
            {
                let mut stops = vec![primary.clone(), other.clone()];
                if matches!(&self.overlay,Some(Overlay::Options(p)) if p.event_language().is_some())
                {
                    stops.push(self.keyboard.language_back(cx));
                }
                let at = stops.iter().position(|h| h.is_focused(window)).unwrap_or(0);
                let next = (at + if m.shift { stops.len() - 1 } else { 1 }) % stops.len();
                window.focus(&stops[next], cx);
            } else if m.shift {
                window.focus_prev(cx)
            } else {
                window.focus_next(cx)
            }
            if self.overlay.is_none() {
                window.dispatch_action(Box::new(RevealControl), cx);
            }
        } else if key == "escape" && !m.modified() && self.overlay.is_some() {
            self.handle(Intent::Cancel, window, cx);
        } else if let Some(Overlay::Options(picker)) = &mut self.overlay {
            if m.control
                || m.alt
                || m.platform
                || m.function
                || !self
                    .keyboard
                    .dialog
                    .as_ref()
                    .is_some_and(|h| h.is_focused(window))
            {
                return;
            }
            if !event.is_held
                && picker.jump_to_letter(event.keystroke.key_char.as_deref().unwrap_or(key))
            {
                cx.notify();
            } else if m.shift {
                return;
            } else if key == "left" && !event.is_held && picker.event_language().is_some() {
                self.handle(Intent::BackToLanguage, window, cx);
            } else if picker.move_cursor(key) {
                cx.notify();
            } else if key == "space" && !event.is_held && picker.tone(picker.cursor).is_some() {
                let index = picker.cursor;
                self.handle(Intent::PlayChime(index), window, cx);
            } else if matches!(key, "enter" | "space") && !event.is_held {
                let intent = Intent::Select(
                    picker.form,
                    picker.key,
                    picker.options[picker.cursor].clone(),
                );
                self.handle(intent, window, cx);
            } else {
                return;
            }
        } else if self.overlay.is_none()
            && self.error
            && primary
            && key == "c"
            && !m.shift
            && !m.alt
            && !event.is_held
        {
            self.handle(Intent::CopyError, window, cx);
        } else if self.overlay.is_none() && !m.modified() && self.keyboard.scroll(key) {
            cx.notify();
        } else if self.overlay.is_none()
            && !self.quick
            && !event.is_held
            && primary
            && !m.alt
            && !m.shift
        {
            let intent = match key {
                "s" if self.current_dirty() && self.online => Intent::Save,
                "r" => Intent::Run(self.refresh_action()),
                "w" => Intent::Close,
                _ => {
                    let Some(page) = key
                        .parse::<usize>()
                        .ok()
                        .and_then(|n| n.checked_sub(1))
                        .and_then(|i| Page::SHORTCUTS.get(i))
                    else {
                        return;
                    };
                    Intent::Navigate(*page)
                }
            };
            self.handle(intent, window, cx);
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}
