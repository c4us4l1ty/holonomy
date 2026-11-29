//! Small, paint-only control motion. Inspired by Quiet MD's MIT Switch implementation.
//! State contains only a boolean and animation timing, never document data.
use gpui::{div, prelude::*, px, rgb, App, ElementId, IntoElement, RenderOnce, Window};
use std::time::Instant;

#[derive(IntoElement)]
pub struct Switch {
    pub id: &'static str,
    pub on: bool,
    pub dark: bool,
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = if self.on { 1. } else { 0. };
        let state = window.use_keyed_state(
            (ElementId::Name(self.id.into()), "switch-motion"),
            cx,
            |_, _| (self.on, target, Instant::now()),
        );
        let (was, from, at) = *state.read(cx);
        let elapsed = (at.elapsed().as_secs_f32() / 0.15).min(1.);
        let eased = 1. - (1. - elapsed) * (1. - elapsed);
        let previous_target = if was { 1. } else { 0. };
        let current = from + (previous_target - from) * eased;
        let position = if was != self.on {
            state.update(cx, |state, _| *state = (self.on, current, Instant::now()));
            window.request_animation_frame();
            current
        } else {
            if elapsed < 1. && from != previous_target {
                window.request_animation_frame();
            }
            current
        };
        let palette = super::design::Palette::new(self.dark);
        div()
            .w(px(32.))
            .h(px(18.))
            .rounded_full()
            .flex()
            .items_center()
            .bg(rgb(if self.on {
                palette.primary
            } else {
                palette.border
            }))
            .child(
                div()
                    .ml(px(1. + 14. * position))
                    .size(px(16.))
                    .rounded_full()
                    .bg(rgb(if self.on {
                        palette.on_primary
                    } else {
                        palette.ink
                    })),
            )
    }
}
