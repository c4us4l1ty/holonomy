//! Small, state-free GPUI builders. App handlers own focus, input and persistence.
//! Geometry and semantic colors come from the parent design module, not screens.
use super::{
    shadow, Elevation, Palette, CONTROL_HEIGHT, MENU_ROW_HEIGHT, R_CARD, R_CONTROL, R_ITEM,
    TOOL_HEIGHT,
};
use gpui::{div, prelude::*, px, rgb, rgba, Div, SharedString, Stateful};

fn button_base(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(TOOL_HEIGHT))
        .px_2()
        .rounded(px(R_CONTROL))
        .text_size(px(12.))
        .whitespace_nowrap()
        .active(|style| style.opacity(0.8))
        .child(label.into())
}

pub fn button(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    button_base(id, label).hover(|style| style.bg(rgba(0x88888818)))
}

pub fn primary(id: &'static str, label: &'static str, palette: Palette) -> Stateful<Div> {
    button_base(id, label)
        .h(px(CONTROL_HEIGHT))
        .px(px(10.))
        .bg(rgb(palette.primary))
        .text_color(rgb(palette.on_primary))
        .hover(move |style| style.bg(rgb(palette.primary)).opacity(0.9))
}

pub fn menu_item(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    button(id, label)
        .h(px(MENU_ROW_HEIGHT))
        .rounded(px(R_ITEM))
        .justify_start()
        .text_size(px(14.))
}

pub fn card(palette: Palette) -> Div {
    div()
        .rounded(px(R_CARD))
        .bg(rgb(palette.card))
        .shadow(shadow(palette.dark, Elevation::Frame))
}

pub fn popover(palette: Palette) -> Div {
    div()
        .occlude()
        .rounded(px(R_CONTROL))
        .bg(rgb(palette.card))
        .shadow(shadow(palette.dark, Elevation::Popover))
}

pub fn dialog(palette: Palette) -> Div {
    div()
        .occlude()
        .rounded(px(R_CARD))
        .bg(rgb(palette.card))
        .shadow(shadow(palette.dark, Elevation::Dialog))
}

pub fn field(id: &'static str, label: String, active: bool, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_text()
        .flex()
        .items_center()
        .w_full()
        .min_w_0()
        .h(px(CONTROL_HEIGHT))
        .flex_shrink_0()
        .px(px(10.))
        .rounded(px(R_CONTROL))
        .border_1()
        .border_color(rgb(if active { palette.ring } else { palette.input }))
        .bg(rgb(palette.page))
        .text_size(px(14.))
        .overflow_hidden()
        .whitespace_nowrap()
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_variants_register_each_interaction_style_once() {
        for dark in [false, true] {
            let palette = Palette::new(dark);
            let _ = button("ghost-test", "Ghost");
            let _ = primary("primary-test", "Create document", palette);
            let _ = menu_item("menu-test", "Open");
            let _ = field("field-test", "Path".into(), true, palette);
        }
    }
}
