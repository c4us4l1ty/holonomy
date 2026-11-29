//! Small, paint-only control motion, adapted from Quiet MD's MIT Switch.
//! State holds only a boolean and animation timing, never document data.
use gpui::{div, prelude::*, px, rgb, App, ElementId, IntoElement, RenderOnce, Window};
use std::time::Instant;

/// Track 32×18.4 with a 16pt thumb and a 150ms ease-out slide (Quiet.md).
const TRACK_W: f32 = 32.;
const TRACK_H: f32 = 18.4;
const THUMB: f32 = 16.;
const INSET: f32 = (TRACK_H - THUMB) / 2.;
const TRAVEL: f32 = TRACK_W - THUMB - INSET * 2.;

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
        let previous_target = if was { 1. } else { 0. };
        let current = tween(from, previous_target, elapsed);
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
        let track: gpui::Hsla = if self.on {
            rgb(palette.primary).into()
        } else {
            palette.input_border()
        };
        div()
            .w(px(TRACK_W))
            .h(px(TRACK_H))
            .flex_shrink_0()
            .rounded_full()
            .flex()
            .items_center()
            .bg(track)
            .child(
                div()
                    .ml(px(INSET + TRAVEL * position))
                    .size(px(THUMB))
                    .rounded_full()
                    .bg(rgb(if self.on {
                        palette.on_primary
                    } else {
                        palette.page
                    }))
                    .shadow(super::design::shadow::sm(self.dark)),
            )
    }
}

// A reversal starts from the current position, so rapid clicks never snap the thumb.
fn tween(from: f32, target: f32, elapsed: f32) -> f32 {
    let fraction = elapsed.clamp(0., 1.);
    let eased = 1. - (1. - fraction) * (1. - fraction);
    from + (target - from) * eased
}

#[cfg(test)]
mod tests {
    use super::tween;

    #[test]
    fn switch_motion_is_bounded_monotone_and_reversible_without_a_jump() {
        assert_eq!(tween(0., 1., 0.), 0.);
        assert_eq!(tween(0., 1., 1.), 1.);
        assert_eq!(tween(0., 1., 2.), 1.);
        let halfway = tween(0., 1., 0.5);
        assert!(halfway > 0.5 && halfway < 1.);
        assert_eq!(tween(halfway, 0., 0.), halfway);
        assert!(tween(halfway, 0., 0.5) < halfway);
        assert_eq!(tween(halfway, 0., 1.), 0.);
        for step in 0..100 {
            let a = tween(0., 1., step as f32 / 100.);
            let b = tween(0., 1., (step + 1) as f32 / 100.);
            assert!((0.0..=1.0).contains(&a) && a <= b);
        }
    }
}
