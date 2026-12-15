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
                if target.top() < visible.top() {
                    offset.y += visible.top() - target.top();
                    if offset.y > px(-64.) {
                        offset.y = px(0.);
                    }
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
    region: Option<FocusHandle>,
    page: Option<Page>,
    root: Option<FocusHandle>,
    dialog: Option<FocusHandle>,
    previous: Option<FocusHandle>,
    // The settings page is absent from the tree while the picker is open.
    pickers: RefCell<HashMap<(Form, &'static str), FocusHandle>>,
}

impl Keyboard {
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
    pub(super) fn root(
        &mut self,
        page: Page,
        overlay: bool,
        window: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> FocusHandle {
        if !overlay && self.dialog.is_some() {
            // The runtime can close an overlay when the connection drops.
            self.changed_overlay(false, window, cx);
        }
        let page_changed = self.page.replace(page) != Some(page);
        if page_changed {
            self.content = ScrollHandle::new();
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
        if opened {
            self.previous = window.focused(cx);
            let focus = cx.focus_handle().tab_stop(true);
            window.focus(&focus, cx);
            self.dialog = Some(focus);
        } else {
            self.dialog = None;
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
    fn scroll(&self, key: &str) -> bool {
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
    pub cursor: usize,
    pub scroll: ScrollHandle,
}

impl Picker {
    pub(super) fn new(
        form: Form,
        key: &'static str,
        name: &'static str,
        options: Vec<Value>,
        current: &Value,
    ) -> Option<Self> {
        if options.is_empty() {
            return None;
        }
        let cursor = options
            .iter()
            .position(|option| option == current)
            .unwrap_or(0);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(cursor);
        Some(Self {
            form,
            key,
            name,
            options,
            cursor,
            scroll,
        })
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
            Page::Integrations => self.integrations.dirty(),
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
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.platform && !m.control
        } else {
            m.control && !m.platform
        };
        if key == "tab" && !m.alt && !m.control && !m.platform {
            if m.shift {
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
            if m.modified()
                || !self
                    .keyboard
                    .dialog
                    .as_ref()
                    .is_some_and(|h| h.is_focused(window))
            {
                return;
            }
            if picker.move_cursor(key) {
                cx.notify();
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
                        .and_then(|i| Page::NAV.get(i))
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
