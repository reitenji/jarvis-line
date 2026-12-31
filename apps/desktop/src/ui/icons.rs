//! Small vector marks for the sidebar, independent of installed icon fonts.
use super::state::Page;
use gpui::{PathBuilder, canvas, point, prelude::*, px, rgb};

pub(super) fn navigation(page: Page, color: u32) -> impl IntoElement {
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
                Page::Library => {
                    for x in [5., 9., 13.] {
                        line(&mut path, x, 5., 0., 12.);
                    }
                    line(&mut path, 15., 6., 3., 11.);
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
                Page::Advanced | Page::Settings => {
                    for (x, y) in [(8., 6.), (14., 11.), (10., 16.)] {
                        line(&mut path, 4., y, 14., 0.);
                        line(&mut path, x, y - 2., 0., 4.);
                    }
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
                window.paint_path(mark, rgb(color));
            }
        },
    )
    .size(px(22.))
    .flex_shrink_0()
}

#[derive(Clone, Copy)]
pub(super) enum Quick {
    Output,
    Clock,
    Play,
    Refresh,
    Shield,
    Result,
    Question,
    Branch,
}

pub(super) fn quick(symbol: Quick, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let p = |x, y| point(px(x), px(y));
            let mut path = match symbol {
                Quick::Refresh => {
                    let mut path = PathBuilder::stroke(px(1.7));
                    path.move_to(p(17., 9.));
                    path.arc_to(p(6.5, 6.5), px(0.), true, false, p(17., 14.));
                    path.add_polygon(&[p(12., 9.), p(17.5, 9.), p(17.5, 3.5)], false);
                    path
                }
                Quick::Shield => {
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.add_polygon(
                        &[
                            p(11., 3.),
                            p(17., 5.5),
                            p(17., 12.),
                            p(15., 16.),
                            p(11., 19.),
                            p(7., 16.),
                            p(5., 12.),
                            p(5., 5.5),
                        ],
                        true,
                    );
                    path
                }
                Quick::Result => {
                    let mut path = PathBuilder::stroke(px(1.7));
                    path.add_polygon(&[p(4., 11.), p(9., 16.), p(18., 6.)], false);
                    path
                }
                Quick::Question => {
                    let mut path = PathBuilder::stroke(px(1.7));
                    path.move_to(p(7., 8.));
                    path.arc_to(p(4., 4.), px(0.), true, true, p(13., 11.5));
                    path.add_polygon(&[p(13., 11.5), p(11., 13.), p(11., 14.5)], false);
                    path.add_polygon(&[p(11., 16.5), p(11., 18.5)], false);
                    path
                }
                Quick::Branch => {
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.add_polygon(&[p(6., 3.), p(6., 16.), p(15., 16.)], false);
                    path.add_polygon(&[p(6., 7.), p(15., 7.)], false);
                    for y in [7., 16.] {
                        path.add_polygon(
                            &[
                                p(14., y - 2.),
                                p(18., y - 2.),
                                p(18., y + 2.),
                                p(14., y + 2.),
                            ],
                            true,
                        );
                    }
                    path
                }
                Quick::Clock => {
                    let mut path = PathBuilder::stroke(px(1.5));
                    path.move_to(p(11., 3.));
                    path.arc_to(p(8., 8.), px(0.), false, true, p(11., 19.));
                    path.arc_to(p(8., 8.), px(0.), false, true, p(11., 3.));
                    path.add_polygon(&[p(11., 6.), p(11., 11.), p(14.5, 13.)], false);
                    path
                }
                Quick::Output => {
                    let mut path = PathBuilder::stroke(px(1.6));
                    path.add_polygon(
                        &[
                            p(4., 9.),
                            p(7., 9.),
                            p(11., 5.),
                            p(11., 17.),
                            p(7., 13.),
                            p(4., 13.),
                        ],
                        true,
                    );
                    path.move_to(p(14., 8.));
                    path.arc_to(p(4., 4.), px(0.), false, true, p(14., 14.));
                    path
                }
                Quick::Play => {
                    let mut path = PathBuilder::fill();
                    path.add_polygon(&[p(3., 2.), p(12., 7.), p(3., 12.)], true);
                    path
                }
            };
            path.translate(bounds.origin);
            if let Ok(mark) = path.build() {
                window.paint_path(mark, rgb(color));
            }
        },
    )
    .size(px(match symbol {
        Quick::Play => 14.,
        _ => 22.,
    }))
    .flex_shrink_0()
}
