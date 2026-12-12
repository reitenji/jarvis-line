//! Small vector marks for the sidebar, independent of installed icon fonts.
use super::{state::Page, theme::gradient};
use gpui::{Div, PathBuilder, canvas, div, point, prelude::*, px, rgb};

pub(super) fn navigation(page: Page) -> Div {
    let colors = match page {
        Page::Speech => (0x36b4fd, 0x1472ed),
        Page::Voice => (0xc47afa, 0x7941dd),
        Page::Updates => (0x54d7aa, 0x139569),
        Page::Reliability => (0xff7983, 0xe13657),
        Page::Advanced => (0xffbc59, 0xe67714),
        Page::Integrations => (0x858bff, 0x5056d9),
        _ => (0xa3adba, 0x677182),
    };
    div()
        .size(px(22.))
        .flex_shrink_0()
        .rounded(px(6.))
        .bg(gradient(155., colors.0, colors.1))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let mut path = PathBuilder::stroke(px(1.6));
                    let p = |x, y| point(px(x), px(y));
                    let line = |path: &mut PathBuilder, x, y, dx, dy| {
                        path.move_to(p(x, y));
                        path.line_to(p(x + dx, y + dy));
                    };
                    match page {
                        Page::Speech => {
                            for (i, height) in [5., 10., 14., 8., 4.].into_iter().enumerate() {
                                line(&mut path, 5. + i as f32 * 3., 11. - height / 2., 0., height);
                            }
                        }
                        Page::Voice => {
                            line(&mut path, 8.5, 7., 0., 4.);
                            path.arc_to(p(2.5, 2.5), px(0.), false, false, p(13.5, 11.));
                            path.line_to(p(13.5, 7.));
                            path.arc_to(p(2.5, 2.5), px(0.), false, false, p(8.5, 7.));
                            line(&mut path, 5.5, 10., 0., 1.);
                            path.arc_to(p(5.5, 5.5), px(0.), false, false, p(16.5, 11.));
                            path.line_to(p(16.5, 10.));
                            line(&mut path, 11., 16., 0., 3.);
                        }
                        Page::Updates => {
                            line(&mut path, 11., 4., 0., 10.);
                            path.add_polygon(&[p(6., 9.), p(11., 14.), p(16., 9.)], false);
                            line(&mut path, 5., 17., 12., 0.);
                        }
                        Page::Reliability => {
                            path.add_polygon(
                                &[
                                    p(3., 11.),
                                    p(7., 11.),
                                    p(10., 5.),
                                    p(13., 16.),
                                    p(15., 11.),
                                    p(19., 11.),
                                ],
                                false,
                            );
                        }
                        Page::Advanced => {
                            for (x, y) in [(8., 6.), (14., 11.), (10., 16.)] {
                                line(&mut path, 4., y, 14., 0.);
                                line(&mut path, x, y - 2., 0., 4.);
                            }
                        }
                        Page::Integrations => {
                            line(&mut path, 8., 4., 0., 5.);
                            line(&mut path, 14., 4., 0., 5.);
                            line(&mut path, 4., 9., 14., 0.);
                            line(&mut path, 6., 9., 0., 2.);
                            path.arc_to(p(5., 5.), px(0.), false, false, p(16., 11.));
                            path.line_to(p(16., 9.));
                            line(&mut path, 11., 16., 0., 3.);
                        }
                        _ => {
                            for (x, y) in [(5., 5.), (12.5, 5.), (5., 12.5), (12.5, 12.5)] {
                                path.add_polygon(
                                    &[p(x, y), p(x + 4.5, y), p(x + 4.5, y + 4.5), p(x, y + 4.5)],
                                    true,
                                );
                            }
                        }
                    }
                    path.translate(bounds.origin);
                    if let Ok(mark) = path.build() {
                        window.paint_path(mark, rgb(0xffffff));
                    }
                },
            )
            .size_full(),
        )
}
