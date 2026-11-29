//! Native caption/actions; vector strokes avoid platform font glyph substitutions.
use super::{button, NativeHome};
use gpui::{canvas, div, point, prelude::*, px, rgb, Context, PathBuilder};

pub fn icon(kind: u8, ink: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.));
            let mut line = |a: (f32, f32), b: (f32, f32)| {
                path.move_to(point(bounds.origin.x + px(a.0), bounds.origin.y + px(a.1)));
                path.line_to(point(bounds.origin.x + px(b.0), bounds.origin.y + px(b.1)));
            };
            match kind {
                0 => line((2., 8.), (14., 8.)),
                1 | 5 => {
                    line((3., 3.), (13., 3.));
                    line((13., 3.), (13., 13.));
                    line((13., 13.), (3., 13.));
                    line((3., 13.), (3., 3.));
                    if kind == 5 {
                        line((6., 3.), (6., 13.));
                    }
                }
                2 => {
                    line((3., 3.), (13., 13.));
                    line((13., 3.), (3., 13.));
                }
                3 => {
                    let points = [
                        (11., 6.),
                        (9.5, 2.5),
                        (6., 1.),
                        (2.5, 2.5),
                        (1., 6.),
                        (2.5, 9.5),
                        (6., 11.),
                        (9.5, 9.5),
                        (11., 6.),
                    ];
                    for pair in points.windows(2) {
                        line(pair[0], pair[1]);
                    }
                    line((10., 10.), (15., 15.));
                }
                4 => {
                    for (x, y) in [(2., 2.), (10., 2.), (2., 10.), (10., 10.)] {
                        line((x, y), (x + 4., y));
                        line((x + 4., y), (x + 4., y + 4.));
                        line((x + 4., y + 4.), (x, y + 4.));
                        line((x, y + 4.), (x, y));
                    }
                }
                7 => {
                    for (y, x) in [(4., 5.), (8., 11.), (12., 7.)] {
                        line((1., y), (15., y));
                        line((x, y - 2.), (x, y + 2.));
                    }
                }
                8 => {
                    let points = [
                        (8., 1.),
                        (3., 2.),
                        (1., 6.),
                        (2., 11.),
                        (6., 15.),
                        (9., 14.),
                        (8., 10.),
                        (14., 9.),
                        (15., 5.),
                        (12., 2.),
                        (8., 1.),
                    ];
                    for pair in points.windows(2) {
                        line(pair[0], pair[1]);
                    }
                    for (x, y) in [(5., 4.), (10., 4.), (4., 8.)] {
                        line((x, y), (x + 1., y));
                    }
                }
                9 => {
                    line((1., 3.), (15., 3.));
                    line((15., 3.), (15., 13.));
                    line((15., 13.), (1., 13.));
                    line((1., 13.), (1., 3.));
                    for y in [6., 8.] {
                        for x in [4., 7., 10., 13.] {
                            line((x, y), (x, y + 0.5));
                        }
                    }
                    line((5., 11.), (11., 11.));
                }
                10 => {
                    let points = [
                        (1., 4.),
                        (1., 2.),
                        (6., 2.),
                        (8., 4.),
                        (15., 4.),
                        (15., 14.),
                        (1., 14.),
                        (1., 4.),
                        (15., 4.),
                    ];
                    for pair in points.windows(2) {
                        line(pair[0], pair[1]);
                    }
                }
                11 => {
                    let points = [
                        (8., 1.),
                        (14., 4.),
                        (13., 10.),
                        (8., 15.),
                        (3., 10.),
                        (2., 4.),
                        (8., 1.),
                    ];
                    for pair in points.windows(2) {
                        line(pair[0], pair[1]);
                    }
                    line((5., 8.), (7., 10.));
                    line((7., 10.), (11., 6.));
                }
                12 => {
                    let points = [
                        (8., 1.),
                        (3., 3.),
                        (1., 8.),
                        (3., 13.),
                        (8., 15.),
                        (13., 13.),
                        (15., 8.),
                        (13., 3.),
                        (8., 1.),
                    ];
                    for pair in points.windows(2) {
                        line(pair[0], pair[1]);
                    }
                    line((8., 7.), (8., 12.));
                    line((8., 4.), (8., 5.));
                }
                13 => {
                    line((14., 8.), (2., 8.));
                    line((2., 8.), (7., 3.));
                    line((2., 8.), (7., 13.));
                }
                14 => {
                    let points = [
                        (3., 1.),
                        (10., 1.),
                        (14., 5.),
                        (14., 15.),
                        (3., 15.),
                        (3., 1.),
                    ];
                    for pair in points.windows(2) {
                        line(pair[0], pair[1]);
                    }
                    line((10., 1.), (10., 5.));
                    line((10., 5.), (14., 5.));
                    line((6., 8.), (11., 8.));
                    line((6., 11.), (11., 11.));
                }
                _ => {
                    for x in [3., 8., 13.] {
                        line((x, 7.), (x, 9.));
                    }
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(ink));
            }
        },
    )
    .size(px(16.))
}

pub fn controls(ink: u32, cx: &mut Context<NativeHome>) -> gpui::Div {
    let mut controls = div().flex().items_center().gap_1().flex_shrink_0();
    for (id, kind) in [
        ("window-minimize", 0),
        ("window-maximize", 1),
        ("window-close", 2),
    ] {
        controls = controls.child(button(id, "").w(px(32.)).child(icon(kind, ink)).on_click(
            cx.listener(move |owner, _, window, cx| {
                match kind {
                    0 => window.minimize_window(),
                    1 => window.zoom_window(),
                    _ => {
                        if owner.save() {
                            window.remove_window();
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }),
        ));
    }
    controls
}
