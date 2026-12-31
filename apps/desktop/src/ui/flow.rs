// One incoming surface at a time. No snapshot of the previous page survives a switch.
use super::{Desktop, Page, motion::spring};
use crate::runtime::Assistant;
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, ParentElement, Pixels, Point, Styled, Window, point,
    px,
};
use std::{cell::Cell, rc::Rc, time::Instant};

#[derive(Clone, Copy)]
struct View {
    page: Page,
    dialog: bool,
    detail: bool,
    catalog: bool,
    assistant: Assistant,
    dirty: bool,
    section: super::ProfileSection,
    notice: Option<bool>,
}

#[derive(Clone, Copy)]
enum Arrival {
    Open,
    Page(f32),
    Expand(Bounds<Pixels>),
    Dismiss(Bounds<Pixels>),
    Feedback(bool),
    Step(f32),
    Profile(f32),
    Models(f32),
    Dialog,
    Footer,
    Quick,
}

#[derive(Clone, Copy)]
pub(super) enum Part {
    Rail,
    Title,
    Body,
    Voice,
    Models,
    Dialog,
    Footer,
    Monitor,
    Controls,
}

#[derive(Default)]
pub(super) struct Flow {
    last: Option<View>,
    rail_changed: bool,
    active: Option<(Arrival, Instant)>,
    ms: f32,
    cards: [Rc<Cell<Option<Bounds<Pixels>>>>; 3],
    edit: Option<Bounds<Pixels>>,
    sheet: Rc<Cell<Option<Bounds<Pixels>>>>,
    trigger: Rc<Cell<Option<Bounds<Pixels>>>>,
    face: Rc<Cell<Option<Bounds<Pixels>>>>,
    light: Option<i32>,
    steps: Option<(f32, f32)>,
}

fn between(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    Bounds::from_corners(
        a.origin + (b.origin - a.origin) * t,
        a.bottom_right() + (b.bottom_right() - a.bottom_right()) * t,
    )
}

impl Flow {
    // Retain only geometry, never a copy of a form, its text or its handlers.
    pub(super) fn measure(&self, card: Option<Assistant>) -> impl IntoElement + use<> {
        let cell = match card {
            Some(a) => self.cards[a as usize].clone(),
            None => self.sheet.clone(),
        };
        gpui::canvas(
            move |b, w, _| {
                cell.set(Some(if card.is_none() {
                    b
                } else {
                    b.intersect(&w.content_mask().bounds)
                }))
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    // Measure the live control during prepaint, before the popup sibling.
    // A window resize or keyboard activation needs no stored pointer position.
    pub(super) fn trigger(&self) -> impl IntoElement + use<> {
        let target = self.trigger.clone();
        gpui::canvas(
            move |b, w, _| {
                let visible = b.intersect(&w.content_mask().bounds);
                if !visible.is_empty() {
                    target.set(Some(visible));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn place_menu(&self, child: AnyElement) -> AnyElement {
        self.trigger.set(None);
        Shift {
            child,
            shift: Point::default(),
            origin: None,
            rest: 0.,
            clip: None,
            dialog: false,
            trigger: Some(self.trigger.clone()),
        }
        .into_any_element()
    }

    pub(super) fn clicked(
        &mut self,
        pos: Option<Point<Pixels>>,
        edit: Option<Assistant>,
        opens: bool,
    ) {
        if opens {
            self.sheet.set(None);
        }
        self.edit = edit
            .and_then(|a| self.cards[a as usize].get())
            .filter(|b| pos.is_some_and(|p| b.contains(&p)));
    }

    pub(super) fn closing(&self, face: u32, edge: u32) -> Option<gpui::Div> {
        let (Arrival::Dismiss(b), _) = self.active? else {
            return None;
        };
        let t = (self.ms / 100.).min(1.);
        Some(
            gpui::div()
                .absolute()
                .left(b.left())
                .top(b.top() + px((6. * t).round()))
                .w(b.size.width)
                .h(b.size.height)
                .rounded(px(14.))
                .bg(gpui::rgb(face))
                .border_1()
                .border_color(gpui::rgb(edge))
                .opacity(0.40 * (1. - t))
                .debug_selector(|| "return-shell".into()),
        )
    }
}
impl View {
    fn change(self, old: Self) -> Option<Arrival> {
        use Page::*;
        if self.dialog {
            return (!old.dialog).then_some(Arrival::Dialog);
        }
        if self.page != old.page {
            if self.page.parent() == old.page.parent() {
                let depth = |p| match p {
                    Setup | Storage | Models | Sound => 1,
                    Focus => 2,
                    Advanced => 3,
                    Review => 2,
                    Complete => 3,
                    _ => 0,
                };
                return Some(Arrival::Step(if depth(self.page) > depth(old.page) {
                    1.
                } else {
                    -1.
                }));
            }
            let rank = |p: Page| Page::NAV.iter().position(|&item| item == p.parent());
            return Some(Arrival::Page(if rank(self.page) > rank(old.page) {
                1.
            } else {
                -1.
            }));
        }
        if self.detail != old.detail {
            return Some(Arrival::Step(if self.detail { 1. } else { -1. }));
        }
        if self.page == Library && self.catalog != old.catalog {
            return Some(Arrival::Models(if self.catalog { 1. } else { -1. }));
        }
        if matches!(self.page, Speech | Library) && self.assistant != old.assistant {
            let dir = if (self.assistant as u8) > (old.assistant as u8) {
                1.
            } else {
                -1.
            };
            return Some(if self.page == Speech {
                Arrival::Profile(dir)
            } else {
                Arrival::Models(dir)
            });
        }
        if self.page == Speech && self.section != old.section {
            return Some(Arrival::Profile(
                if self.section as u8 > old.section as u8 {
                    1.
                } else {
                    -1.
                },
            ));
        }
        if self.notice != old.notice
            && let Some(error) = self.notice
        {
            return Some(Arrival::Feedback(error));
        }
        (self.dirty && !old.dirty).then_some(Arrival::Footer)
    }
}

impl Desktop {
    pub(super) fn advance_flow(&mut self, opening: bool, w: &Window, cx: &App) {
        let view = View {
            page: self.page,
            dialog: self.overlay.is_some(),
            assistant: self.assistant(),
            catalog: self.library.catalog,
            detail: match self.page {
                Page::Library => self.library.in_detail(),
                _ => false,
            },
            section: self.section,
            notice: (!self.quick && !self.notice.is_empty()).then_some(self.error),
            dirty: !self.quick && self.current_dirty(),
        };
        let flow = &mut self.flow;
        flow.face.set(None);
        if opening
            || view.dialog
            || cx.reduce_motion()
            || flow.last.is_some_and(|v| v.page != view.page)
        {
            flow.light = None;
        }
        let old = flow.last.replace(view);
        let card = flow.edit.take();
        let dismiss = if old.is_some_and(|v| v.dialog && v.page == view.page) && !view.dialog {
            flow.sheet.take()
        } else {
            None
        };
        if !w.is_visible() || cx.reduce_motion() || w.last_input_was_keyboard() {
            flow.active = None;
            return;
        }
        let change = if let Some(before) = dismiss {
            Some(Arrival::Dismiss(before))
        } else if let Some(bounds) = card.filter(|_| {
            view.page == Page::Speech
                && !view.dialog
                && old.is_some_and(|v| v.page == Page::General)
        }) {
            Some(Arrival::Expand(bounds))
        } else if opening {
            Some(if self.quick {
                Arrival::Quick
            } else {
                Arrival::Open
            })
        } else {
            old.and_then(|o| view.change(o))
        };
        // A status message must appear immediately without cancelling a navigation.
        if let Some(kind) = change.filter(|k| {
            flow.active.is_none() || !matches!(k, Arrival::Feedback(_) | Arrival::Footer)
        }) {
            // Replacing content on the same axis keeps the current offset and opacity.
            let continuing = matches!(
                (flow.active, kind),
                (Some((Arrival::Page(_), _)), Arrival::Page(_))
                    | (Some((Arrival::Step(_), _)), Arrival::Step(_))
                    | (Some((Arrival::Profile(_), _)), Arrival::Profile(_))
                    | (Some((Arrival::Models(_), _)), Arrival::Models(_))
            );
            flow.rail_changed = old.is_some_and(|o| {
                (o.page.parent() == Page::Settings) != (view.page.parent() == Page::Settings)
            });
            let previous_step = flow.step_position();
            if !continuing {
                flow.active = Some((kind, cx.background_executor().now()));
            }
            let index = |p| match p {
                Page::Setup => Some(0.),
                Page::Review => Some(1.),
                Page::Complete => Some(2.),
                _ => None,
            };
            flow.steps = if matches!(kind, Arrival::Step(_)) {
                old.and_then(|v| index(v.page))
                    .zip(index(view.page))
                    .map(|(from, to)| (previous_step.unwrap_or(from), to))
            } else {
                None
            };
            if continuing && flow.steps.is_some() {
                // Preserve the current offset as a new step retargets the indicator.
                if let Some((Arrival::Step(dir), _)) = flow.active {
                    let offset = dir * spring((flow.ms / 280.).min(1.), 1., 0.).0;
                    flow.active = Some((Arrival::Step(offset), cx.background_executor().now()));
                }
            }
        }
        let Some((kind, start)) = flow.active else {
            return;
        };
        let duration = match kind {
            Arrival::Open => 260.,
            Arrival::Page(_) => 220.,
            Arrival::Step(_) => 280.,
            Arrival::Quick => 240.,
            Arrival::Profile(_) | Arrival::Models(_) => 210.,
            Arrival::Footer | Arrival::Feedback(_) => 180.,
            Arrival::Dialog => 160.,
            Arrival::Expand(_) => 300.,
            Arrival::Dismiss(..) => 100.,
        };
        flow.ms = cx
            .background_executor()
            .now()
            .saturating_duration_since(start)
            .as_secs_f32()
            * 1000.;
        if flow.ms >= duration || (matches!(kind, Arrival::Dialog) && !view.dialog) {
            flow.active = None;
        }
    }
}

impl Flow {
    pub(super) fn animating(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn show(&self, part: Part, node: impl IntoElement + Styled) -> AnyElement {
        use Arrival as A;
        use Part::*;
        let Some((kind, _)) = self.active else {
            return node.into_any_element();
        };
        let (x, y, duration, alpha) = match (kind, part) {
            (A::Open | A::Quick, Title) => (0., -8., 190., 0.45),
            (A::Open, Body) => (0., 0., 260., 0.30),
            (A::Expand(_), Title) => (0., 14., 210., 0.35),
            (A::Expand(_), Body) => (0., 0., 300., 0.24),
            (A::Page(_), Rail) if self.rail_changed => {
                let entering = self.last.is_some_and(|v| v.page.parent() == Page::Settings);
                (if entering { 24. } else { -18. }, 0., 180., 0.30)
            }
            (A::Page(dir), Title) => (0., 12. * dir, 190., 0.45),
            (A::Page(dir), Body) => (0., 18. * dir, 220., 0.48),
            (A::Step(dir), Title) => (16. * dir, 0., 190., 0.45),
            (A::Step(dir), Body) => (48. * dir, 0., 280., 0.21),
            (A::Profile(dir), Voice) => (18. * dir, 0., 210., 0.5),
            (A::Models(dir), Models) => (26. * dir, 0., 210., 0.35),
            // Keep the sheet opaque over the text and controls it covers.
            (A::Dialog, Dialog) => (0., 8., 160., 1.),
            (A::Feedback(true), Footer) => (0., 0., 180., 0.74),
            (A::Feedback(false), Footer) => (0., 6., 180., 0.56),
            (A::Footer, Footer) => (0., 14., 180., 0.52),
            (A::Quick, Monitor) => (0., 0., 190., 0.45),
            (A::Quick, Controls) => (0., 0., 240., 0.4),
            _ => return node.into_any_element(),
        };
        let t = (self.ms / duration).min(1.);
        let rest = spring(t, 1., 0.).0;
        let shift = point(px(x * rest), px(y * rest));
        let origin = match (kind, part) {
            (A::Expand(b), Body) => Some(b),
            _ => None,
        };
        let opacity = 1. - (1. - alpha) * (1. - t * 1.45).max(0.).powi(2);
        let child = node.opacity(opacity).into_any_element();
        if shift == Point::default() && origin.is_none() {
            return child;
        }
        Shift {
            child,
            shift,
            dialog: matches!(kind, A::Dialog),
            trigger: None,
            origin,
            rest,
            clip: None,
        }
        .into_any_element()
    }
}

// Offset prepaint, including hit testing, without affecting scroll metrics or layout.
struct Shift {
    child: AnyElement,
    shift: Point<Pixels>,
    origin: Option<Bounds<Pixels>>,
    rest: f32,
    clip: Option<gpui::ContentMask<Pixels>>,
    trigger: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
    dialog: bool,
}

impl Element for Shift {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(w, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        if let Some(button) = self.trigger.as_ref().and_then(|t| t.get()) {
            let pane = w.content_mask().bounds;
            let right = button.right().clamp(
                (pane.left() + px(16.) + bounds.size.width).min(pane.right() - px(16.)),
                pane.right() - px(16.),
            );
            let above = button.top() - px(6.) - bounds.size.height;
            let below = button.bottom() + px(6.);
            let bottom = pane.bottom() - px(12.) - bounds.size.height;
            let top = if below <= bottom {
                below
            } else if above >= pane.top() + px(12.) {
                above
            } else {
                // Keep the whole menu reachable even if neither side fits.
                bounds.top()
            };
            self.shift = point(right - bounds.right(), top - bounds.top());
        } else if let Some(source) = self.origin {
            let target = bounds.intersect(&w.content_mask().bounds);
            let mask = between(target, source, self.rest);
            self.shift = mask.origin - target.origin;
            self.clip = Some(gpui::ContentMask { bounds: mask });
        } else if self.dialog {
            self.shift.y = self
                .shift
                .y
                .min((w.viewport_size().height - bounds.bottom()).max(px(0.)))
                .max(-bounds.top().max(px(0.)));
        }
        if self.clip.is_none() {
            let scale = w.scale_factor();
            let snap = |v: Pixels| px((f32::from(v) * scale).round() / scale);
            self.shift = point(snap(self.shift.x), snap(self.shift.y));
        }
        w.with_content_mask(self.clip, |w| {
            w.with_element_offset(self.shift, |w| {
                self.child.prepaint(w, cx);
            })
        });
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        if let Some(mask) = self.clip {
            let tint = gpui::rgb(super::signal::BRIGHT);
            let surface = tint.alpha(0.09 * self.rest);
            w.paint_quad(
                gpui::fill(mask.bounds, surface)
                    .corner_radii(px(14.))
                    .border_widths(px(1.))
                    .border_color(tint.alpha(0.65 * self.rest)),
            );
        }
        w.with_content_mask(self.clip, |w| self.child.paint(w, cx));
    }
}

// A specular edge on the instrument face. It sweeps once, never signals progress.
impl Flow {
    pub(super) fn reflect(&mut self, point: Point<Pixels>) -> bool {
        // Quantize the highlight, never schedule a frame while the pointer is at rest.
        let next = self
            .face
            .get()
            .filter(|b| b.contains(&point))
            .map(|b| (f32::from(point.x - b.left()) / 6.).round() as i32);
        let changed = next != self.light;
        self.light = next;
        changed
    }

    fn aperture(&self) -> f32 {
        let duration = match self.active {
            Some((Arrival::Quick, _)) => 240.,
            Some((Arrival::Open | Arrival::Step(_), _)) => 260.,
            Some((Arrival::Page(_), _)) => 220.,
            _ => 0.,
        };
        if duration > 0. {
            (self.ms / duration).min(1.)
        } else {
            1.
        }
    }

    pub(super) fn beacon(&self, ink: u32, compact: bool, live: bool) -> gpui::Div {
        super::signal::indicator(ink, compact, 1. - spring(self.aperture(), 1., 0.).0, live)
    }

    pub(super) fn instrument(&self) -> gpui::Div {
        let panel = super::signal::monitor();
        let t = self.aperture();
        let face = self.face.clone();
        let light = self.light;
        panel.child(
            gpui::canvas(
                move |bounds, _, _| face.set(Some(bounds)),
                move |b, _, window, _| {
                    if let Some(bucket) = light {
                        let x = b.left() + px(bucket as f32 * 6.);
                        for (half, height, alpha) in
                            [(68., 1., 0.24), (36., 2., 0.31), (16., 2., 0.48)]
                        {
                            let left = (x - px(half)).max(b.left() + px(17.));
                            let right = (x + px(half)).min(b.right() - px(17.));
                            if right > left {
                                let segment = Bounds::new(
                                    point(left, b.top()),
                                    gpui::size(right - left, px(height)),
                                );
                                window.paint_quad(
                                    gpui::fill(segment, gpui::rgb(0xe5faff).alpha(alpha))
                                        .corner_radii(px(1.)),
                                );
                            }
                        }
                    }
                    if t >= 1. {
                        return;
                    }
                    let glass = (std::f32::consts::PI * t).sin().max(0.);
                    let length = (b.size.width - px(42.)).max(px(0.));
                    let x = b.left() + px(21.) + length * (0.12 + 0.76 * t);
                    for (width, height, alpha) in [(0.24, 1., 0.52), (0.1, 2., 0.78)] {
                        let span = length * (width * glass);
                        let area = Bounds::new(
                            point(x - span * 0.5, b.top()),
                            gpui::size(span, px(height)),
                        );
                        window.paint_quad(
                            gpui::fill(area, gpui::rgb(0xd9f6ff).alpha(alpha * glass))
                                .corner_radii(px(1.)),
                        );
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    fn step_position(&self) -> Option<f32> {
        let (Arrival::Step(_), _) = self.active? else {
            return None;
        };
        let (from, to) = self.steps?;
        Some(to + (from - to) * (1. - (self.ms / 280.).min(1.)).powi(3))
    }
    pub(super) fn step_fill(&self, step: usize, link: usize) -> f32 {
        (self.step_position().unwrap_or(step as f32) + 1. - link as f32).clamp(0., 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reflection_only_refreshes_on_visible_change() {
        let mut f = Flow::default();
        let mouse = point(px(43.), px(25.));
        assert!(!f.reflect(mouse));
        f.face.set(Some(Bounds::new(
            point(px(0.), px(0.)),
            gpui::size(px(200.), px(100.)),
        )));
        assert!(f.reflect(mouse));
        assert!(!f.reflect(mouse));
        assert!(f.reflect(point(px(299.), px(0.))));
        assert!(!f.reflect(point(px(310.), px(0.))));
    }
    #[test]
    fn routes_settle_without_replaying_on_idle_and_details_reverse() {
        let home = View {
            page: Page::General,
            dialog: false,
            detail: false,
            catalog: false,
            assistant: Assistant::Codex,
            dirty: false,
            section: Default::default(),
            notice: None,
        };
        for error in [true, false] {
            let message = View {
                notice: Some(error),
                ..home
            };
            assert!(matches!(message.change(home),Some(Arrival::Feedback(e)) if e==error));
            assert!(message.change(message).is_none());
        }
        for page in Page::NAV.into_iter().chain([
            Page::Setup,
            Page::Review,
            Page::Complete,
            Page::Storage,
            Page::Models,
        ]) {
            let here = View { page, ..home };
            assert!(here.change(here).is_none());
            if page != Page::General {
                assert!(here.change(home).is_some());
                assert!(home.change(here).is_some());
            }
            if page != page.parent() {
                let parent = View {
                    page: page.parent(),
                    ..home
                };
                assert!(matches!(here.change(parent), Some(Arrival::Step(1.))));
                assert!(matches!(parent.change(here), Some(Arrival::Step(-1.))));
            }
        }
        let mut flow = Flow {
            active: Some((Arrival::Step(1.), Instant::now())),
            steps: Some((0., 1.)),
            ..Default::default()
        };
        assert_eq!(flow.step_fill(1, 1), 0.);
        flow.ms = 140.;
        assert!((0.0..1.0).contains(&flow.step_fill(1, 1)));
        assert_eq!(flow.step_fill(1, 2), 0.);
        let mid = flow.step_position().unwrap();
        flow.steps = Some((mid, 0.));
        flow.ms = 0.;
        assert!((flow.step_fill(0, 1) - mid).abs() < 0.001);
        flow.ms = 280.;
        assert_eq!(flow.step_fill(0, 1), 0.);
        flow.steps = Some((0., 1.));
        assert_eq!(flow.step_fill(1, 1), 1.);
    }
}
