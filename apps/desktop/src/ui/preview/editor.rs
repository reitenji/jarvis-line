//! One ephemeral text field. GPUI text coordinates are bytes; native selection and IME use UTF-16.
use super::{Desktop, Overlay};
use crate::{
    speech_profiles::{SAMPLE_LIMIT, validate_sample},
    ui::theme::Palette,
};
use gpui::{
    Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle,
    HighlightStyle, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Role, StyledText,
    TextLayout, UTF16Selection, Window, canvas, div, fill, prelude::*, px, rgb, size,
};
use std::{cell::RefCell, ops::Range};

pub(in crate::ui) struct Editor {
    pub(in crate::ui) text: String,
    pub(super) focus: FocusHandle,
    anchor: usize,
    cursor: usize,
    marked: Option<Range<usize>>,
    last_layout: RefCell<Option<TextLayout>>,
    rejected: Option<&'static str>,
}

fn byte(s: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (index, ch) in s.char_indices() {
        units += ch.len_utf16();
        if units > utf16 {
            return index;
        }
    }
    s.len()
}

impl Editor {
    pub(super) fn new(text: &str, cx: &Context<Desktop>) -> Self {
        Self {
            text: text.into(),
            focus: cx.focus_handle().tab_stop(true),
            anchor: 0,
            cursor: text.len(),
            marked: None,
            last_layout: RefCell::default(),
            rejected: None,
        }
    }

    pub(super) fn reset(&mut self, text: &str, w: &mut Window, cx: &mut Context<Desktop>) {
        self.text = text.into();
        self.anchor = 0;
        self.cursor = text.len();
        self.marked = None;
        self.rejected = None;
        w.focus(&self.focus, cx);
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    fn utf16(&self, range: Range<usize>) -> Range<usize> {
        self.text[..range.start].encode_utf16().count()
            ..self.text[..range.end].encode_utf16().count()
    }
    fn bytes(&self, range: Range<usize>) -> Range<usize> {
        byte(&self.text, range.start)..byte(&self.text, range.end.max(range.start))
    }
    pub(super) fn warning(&self) -> Option<&'static str> {
        self.rejected.or_else(|| validate_sample(&self.text).err())
    }
    pub(super) fn ready(&self) -> bool {
        self.marked.is_none() && self.warning().is_none()
    }

    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        s: &str,
        composing: bool,
        selected: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) {
        let range = range
            .map(|r| self.bytes(r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        self.rejected = if s
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            Some("Use one line of text. Nothing was pasted.")
        } else if self.text[..range.start].chars().count()
            + self.text[range.end..].chars().count()
            + s.chars().take(SAMPLE_LIMIT + 1).count()
            > SAMPLE_LIMIT
        {
            Some("Use 160 characters or fewer. The text is unchanged.")
        } else {
            None
        };
        if self.rejected.is_none() {
            let at = range.start;
            self.text.replace_range(range, s);
            self.marked = (composing && !s.is_empty()).then_some(at..at + s.len());
            self.anchor = at + selected.as_ref().map_or(s.len(), |r| byte(s, r.start));
            self.cursor = at + selected.map_or(s.len(), |r| byte(s, r.end));
            w.notify_text_input_changed(&self.focus);
        }
        cx.notify();
    }
    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        primary: bool,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> bool {
        if !self.focus.is_focused(w) || self.marked.is_some() {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let range = self.selection();
        let left = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let right = self.cursor
            + self.text[self.cursor..]
                .chars()
                .next()
                .map_or(0, char::len_utf8);
        match key {
            "a" if primary => {
                self.anchor = 0;
                self.cursor = self.text.len();
            }
            "c" | "x" if primary => {
                if !range.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(self.text[range].to_owned()));
                    if key == "x" {
                        self.replace(None, "", false, None, w, cx);
                    }
                }
                return true;
            }
            "v" if primary => {
                if let Some(text) = cx.read_from_clipboard().and_then(|v| v.text()) {
                    self.replace(None, &text, false, None, w, cx);
                }
                return true;
            }
            "backspace" | "delete" => {
                if range.is_empty() {
                    self.anchor = if key == "delete" { right } else { left };
                }
                self.replace(None, "", false, None, w, cx);
                return true;
            }
            "left" | "right" | "home" | "end" => {
                self.cursor = match key {
                    "home" => 0,
                    "end" => self.text.len(),
                    "left" if primary => 0,
                    "right" if primary => self.text.len(),
                    "left" if !m.shift && !range.is_empty() => range.start,
                    "right" if !m.shift && !range.is_empty() => range.end,
                    "left" => left,
                    _ => right,
                };
                if !m.shift {
                    self.anchor = self.cursor;
                }
            }
            "enter" => return true,
            _ => return false,
        }
        w.notify_text_selection_changed(&self.focus);
        cx.notify();
        true
    }

    pub(super) fn render(&self, p: Palette, cx: &Context<Desktop>) -> impl IntoElement {
        let focus = self.focus.clone();
        let owner = cx.entity();
        let selection = self.marked.clone().unwrap_or_else(|| self.selection());
        let text = StyledText::new(if self.text.is_empty() {
            " ".into()
        } else {
            self.text.clone()
        })
        .with_highlights((!selection.is_empty()).then_some((
            selection,
            HighlightStyle {
                background_color: Some(rgb(p.selected).into()),
                ..Default::default()
            },
        )));
        let layout = text.layout().clone();
        *self.last_layout.borrow_mut() = Some(layout.clone());
        let cursor = self.cursor;
        div()
            .id("sample-input")
            .debug_selector(|| "sample-input".into())
            .role(Role::TextInput)
            .aria_label("Sample text")
            .aria_value(self.text.clone())
            .aria_description("One line, up to 160 characters")
            .track_focus(&self.focus)
            .tab_stop(true)
            .cursor_text()
            .relative()
            .min_h(px(68.))
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(p.surface))
            .border_1()
            .border_color(rgb(p.outline))
            .focus(|s| s.border_color(rgb(p.accent)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, e: &MouseDownEvent, w, cx| {
                    if let Some(edit) = view.editor_mut() {
                        w.focus(&edit.focus, cx);
                        if e.click_count >= 2 {
                            edit.anchor = 0;
                            edit.cursor = edit.text.len();
                        } else if let Some(index) = edit.index(e.position) {
                            edit.cursor = index;
                            if !e.modifiers.shift {
                                edit.anchor = index;
                            }
                        }
                        w.notify_text_selection_changed(&edit.focus);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|view, e: &gpui::MouseMoveEvent, w, cx| {
                if e.pressed_button == Some(MouseButton::Left)
                    && let Some(edit) = view.editor_mut()
                    && edit.focus.is_focused(w)
                    && let Some(index) = edit.index(e.position)
                {
                    edit.cursor = index;
                    w.notify_text_selection_changed(&edit.focus);
                    cx.notify();
                }
            }))
            .child(text)
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, cx| {
                        w.handle_input(&focus, ElementInputHandler::new(bounds, owner), cx);
                        if focus.is_focused(w)
                            && let Some(pt) = layout.position_for_index(cursor)
                        {
                            w.paint_quad(fill(
                                Bounds::new(pt, size(px(1.5), px(20.))),
                                rgb(p.accent),
                            ));
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    fn index(&self, pt: Point<Pixels>) -> Option<usize> {
        let i = self
            .last_layout
            .borrow()
            .as_ref()?
            .index_for_position(pt)
            .unwrap_or_else(|i| i)
            .min(self.text.len());
        self.text.is_char_boundary(i).then_some(i)
    }
}

impl Desktop {
    fn editor_mut(&mut self) -> Option<&mut Editor> {
        match &mut self.overlay {
            Some(Overlay::Sample(p)) => Some(&mut p.editor),
            _ => None,
        }
    }
}

impl EntityInputHandler for Desktop {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let e = self.editor_mut()?;
        let range = e.bytes(r);
        *actual = Some(e.utf16(range.clone()));
        Some(e.text[range].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let e = self.editor_mut()?;
        Some(UTF16Selection {
            range: e.utf16(e.selection()),
            reversed: e.anchor > e.cursor,
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.editor_mut() {
            let range = e.bytes(r);
            e.anchor = range.start;
            e.cursor = range.end;
            w.notify_text_selection_changed(&e.focus);
            cx.notify();
        }
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.sample()?.editor.text.encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let e = &self.sample()?.editor;
        Some(e.utf16(e.marked.clone()?))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = self.editor_mut() {
            e.marked = None;
            w.notify_text_input_changed(&e.focus);
            cx.notify();
        }
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(e) = self.editor_mut() {
            e.replace(r, s, false, None, w, cx);
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(e) = self.editor_mut() {
            e.replace(r, s, true, sel, w, cx);
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let e = self.editor_mut()?;
        let origin = e
            .last_layout
            .borrow()
            .as_ref()?
            .position_for_index(e.bytes(r).start)
            .unwrap_or(bounds.origin);
        Some(Bounds::new(origin, size(px(1.), px(20.))))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let e = self.editor_mut()?;
        Some(e.text[..e.index(p)?].encode_utf16().count())
    }
}
