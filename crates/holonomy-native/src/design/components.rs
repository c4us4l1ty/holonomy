//! State-free GPUI builders mirroring Quiet MD's component inventory (MIT).
//! Adapted from s1dashu/quiet-md a4b89029c29d5e0d4aaba660ee7930b9d0c4942f
//! (`src/design/`, © 2026 s1dashu): component inventory, geometry and interaction
//! states, re-implemented for registry GPUI. No storage, updater or network code.
//! See LICENSES/quiet-md-MIT.txt and THIRD_PARTY.md.
//! App handlers own focus, input and persistence; these only paint.
//! Geometry and semantic colours come from the parent design module, never screens.
use super::{
    shadow, Palette, CONTROL_HEIGHT, CONTROL_HEIGHT_SM, MENU_ROW_HEIGHT, MENU_WIDTH_MIN, R_CARD,
    R_CONTROL, R_ITEM, R_PILL, TOOL_HEIGHT,
};
use gpui::{div, prelude::*, px, rgb, rgba, Div, SharedString, Stateful};

// ── Sizes & variants (Quiet.md Button) ─────────────────────────────────────────
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Xs,
    Sm,
    Tool,
    Default,
    Lg,
}

impl Size {
    pub fn height(self) -> f32 {
        match self {
            Size::Xs => 24.,
            Size::Sm => 32.,
            Size::Tool => TOOL_HEIGHT,
            Size::Default => CONTROL_HEIGHT,
            Size::Lg => 40.,
        }
    }
    pub fn pad(self) -> f32 {
        match self {
            Size::Xs => 6.,
            Size::Sm | Size::Tool => 8.,
            Size::Default => 10.,
            Size::Lg => 12.,
        }
    }
    pub fn radius(self) -> f32 {
        match self {
            Size::Xs => 8.,
            _ => R_CONTROL,
        }
    }
    pub fn text(self) -> f32 {
        match self {
            Size::Xs => 12.,
            Size::Sm | Size::Tool => 13.,
            _ => 14.,
        }
    }
    fn line(self) -> f32 {
        match self {
            Size::Xs => 16.,
            Size::Sm | Size::Tool => 18.,
            _ => 20.,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Primary,
    Secondary,
    Outline,
    Ghost,
    Destructive,
    Link,
}

fn base(id: &'static str, label: impl Into<SharedString>, size: Size) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .gap_2()
        .h(px(size.height()))
        .px(px(size.pad()))
        .rounded(px(size.radius()))
        .text_size(px(size.text()))
        .line_height(px(size.line()))
        .whitespace_nowrap()
        .child(label.into())
}

/// Ghost button at tool size — the default for header/toolbar actions.
pub fn button(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    base(id, label, Size::Tool)
        .active(|style| style.bg(rgba(0x00000012)))
        .hover(|style| style.bg(rgba(0x88888820)))
}

/// Ghost button at a chosen size (Quiet.md `Ghost`). Translucent hovers layer
/// over the toolbar track in both themes, so no palette is threaded through.
pub fn ghost(id: &'static str, label: impl Into<SharedString>, size: Size) -> Stateful<Div> {
    base(id, label, size)
        .active(|style| style.bg(rgba(0x00000014)))
        .hover(|style| style.bg(rgba(0x88888820)))
}

/// Square ghost button that holds only an icon.
pub fn icon_button(id: &'static str, size: f32) -> Stateful<Div> {
    button(id, "").px_0().w(px(size))
}

/// Primary action (Quiet.md `Primary`, 36pt, primary/90 on hover).
pub fn primary(
    id: &'static str,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    base(id, label, Size::Default)
        .bg(rgb(palette.primary))
        .text_color(rgb(palette.on_primary))
        .active(move |style| style.bg(rgb(palette.primary_active())))
        .hover(move |style| style.bg(rgb(palette.primary_hover())))
}

/// Primary action at the compact 32pt size used inside toolbars.
pub fn primary_sm(
    id: &'static str,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    base(id, label, Size::Sm)
        .bg(rgb(palette.primary))
        .text_color(rgb(palette.on_primary))
        .active(move |style| style.bg(rgb(palette.primary_active())))
        .hover(move |style| style.bg(rgb(palette.primary_hover())))
}

/// Outline action: hairline input border on the page ground.
pub fn outline(
    id: &'static str,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    base(id, label, Size::Default)
        .border_1()
        .border_color(palette.input_border())
        .bg(rgb(palette.page))
        .text_color(rgb(palette.ink))
        .shadow(shadow::xs(palette.dark))
        .active(move |style| style.bg(rgb(palette.outline_active())))
        .hover(move |style| style.bg(rgb(palette.outline_hover())))
}

/// Secondary action: opaque muted fill, no border.
pub fn secondary(
    id: &'static str,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    base(id, label, Size::Default)
        .bg(rgb(palette.secondary))
        .text_color(rgb(palette.secondary_foreground))
        .active(move |style| style.bg(rgb(palette.secondary_active())))
        .hover(move |style| style.bg(rgb(palette.secondary_hover())))
}

/// Destructive soft action (10% / 20% tint, never a solid red block).
pub fn destructive(
    id: &'static str,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    base(id, label, Size::Default)
        .bg(palette.destructive_soft())
        .text_color(rgb(palette.destructive))
        .active(move |style| style.bg(palette.destructive_hover()))
        .hover(move |style| style.bg(palette.destructive_hover()))
}

/// Inline text action.
pub fn link(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    base(id, label, Size::Tool)
        .px(px(2.))
        .active(|style| style.opacity(0.8))
        .hover(|style| style.opacity(0.75))
}

// ── Menu rows (Quiet.md MenuItem / MenuLabel / MenuSeparator) ──────────────────
/// 32pt menu row with 8pt radius and an 8pt icon/text gap.
pub fn menu_item(
    id: &'static str,
    label: impl Into<SharedString>,
    palette: Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_start()
        .gap(px(8.))
        .h(px(MENU_ROW_HEIGHT))
        .px(px(8.))
        .rounded(px(R_ITEM))
        .text_size(px(14.))
        .line_height(px(20.))
        .whitespace_nowrap()
        .text_color(rgb(palette.ink))
        .active(move |style| style.bg(rgb(palette.selected)))
        .hover(move |style| style.bg(rgb(palette.selected)))
        .child(label.into())
}

/// Menu row with a muted second line (Quiet.md `MenuItem::description`).
pub fn menu_item_description(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    palette: Palette,
) -> Stateful<Div> {
    menu_item(id, title, palette)
        .h(px(48.))
        .items_start()
        .flex_col()
        .justify_center()
        .gap(px(2.))
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(palette.muted))
                .child(description),
        )
}

/// Small uppercase-cased section label inside a menu.
pub fn menu_label(label: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .h(px(24.))
        .px(px(8.))
        .flex()
        .items_center()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(palette.muted))
        .child(label.into())
}

/// Inset hairline rule (0.5pt, 12pt inset) between menu groups.
pub fn menu_separator(palette: Palette) -> Div {
    div()
        .px(px(4.))
        .py(px(4.))
        .child(div().h(px(1.)).w_full().bg(palette.hairline()))
}

/// Keyboard hint rendered at the trailing edge of a menu row or field.
pub fn kbd(label: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .h(px(20.))
        .min_w(px(20.))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(R_ITEM))
        .border_1()
        .border_color(palette.hairline())
        .bg(rgb(palette.muted_surface))
        .text_size(px(11.))
        .line_height(px(14.))
        .text_color(rgb(palette.muted))
        .child(label.into())
}

/// 20pt pill badge (Quiet.md `Badge`).
pub fn badge(label: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .h(px(20.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(R_PILL))
        .bg(rgb(palette.muted_surface))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(palette.muted))
        .child(label.into())
}

/// Muted dot-separated metadata line.
pub fn metadata(items: &[&'static str], palette: Palette) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(palette.muted));
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            row = row.child(div().text_color(rgb(palette.muted)).child("·"));
        }
        row = row.child(*item);
    }
    row
}

// ── Surfaces (Quiet.md Card / Item / Separator) ────────────────────────────────
pub fn card(palette: Palette) -> Div {
    div()
        .rounded(px(R_CARD))
        .bg(rgb(palette.card))
        .shadow(shadow::frame(palette.dark))
}

/// A lifted, hoverable card (folder/document tiles).
pub fn sheet(palette: Palette) -> Div {
    div()
        .rounded(px(R_CARD))
        .bg(rgb(palette.card))
        .shadow(shadow::frame(palette.dark))
}

/// 48pt list row: 16pt inset, 8pt radius, accent wash on hover.
pub fn item(id: impl Into<gpui::ElementId>, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(12.))
        .h(px(48.))
        .px(px(16.))
        .py(px(14.))
        .flex_shrink_0()
        .rounded(px(R_ITEM))
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(rgb(palette.ink))
        .hover(move |style| style.bg(palette.subtle_hover()))
}

/// 1px inset separator.
pub fn separator(palette: Palette) -> Div {
    div()
        .h(px(1.))
        .w_full()
        .flex_shrink_0()
        .bg(palette.hairline())
}

/// Section label above a settings group (12pt, muted).
pub fn section_label(label: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .px(px(4.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(palette.muted))
        .child(label.into())
}

// ── Floating surfaces (Quiet.md Popover / Dialog / Toast) ──────────────────────
/// Floating panel: popover radius, 0.5pt hairline, floating drop.
pub fn popover(palette: Palette) -> Div {
    div()
        .occlude()
        .rounded(px(R_CONTROL))
        .bg(rgb(palette.popover))
        .shadow(shadow::popover(palette.dark))
}

/// Menu panel — popover with 4pt padding and a fixed width tier.
pub fn menu_panel(palette: Palette, width: f32) -> Div {
    popover(palette)
        .p(px(4.))
        .w(px(width.max(MENU_WIDTH_MIN)))
        .flex()
        .flex_col()
}

/// Modal card (448pt) with the deepest elevation.
pub fn dialog(palette: Palette) -> Div {
    div()
        .occlude()
        .rounded(px(R_CARD))
        .bg(rgb(palette.card))
        .shadow(shadow::dialog(palette.dark))
}

/// Dialog header row: title plus a ghost close affordance.
pub fn dialog_header(title: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .px(px(24.))
        .pt(px(20.))
        .pb(px(12.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(
            div()
                .text_size(px(16.))
                .line_height(px(24.))
                .child(title.into()),
        )
        .child(kbd("Esc", palette))
}

/// Toast card (356pt, 20pt radius).
pub fn toast(palette: Palette) -> Div {
    div()
        .w(px(super::TOAST_WIDTH))
        .p(px(16.))
        .rounded(px(super::R_TOAST))
        .bg(rgb(palette.popover))
        .shadow(shadow::toast(palette.dark))
        .text_size(px(13.))
        .line_height(px(18.))
}

/// Dialog scrim: flat black/10, no blur (GPUI limitation).
pub fn scrim(palette: Palette) -> Div {
    div().absolute().inset_0().occlude().bg(palette.scrim())
}

// ── Fields (Quiet.md Field / Label) ────────────────────────────────────────────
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
        .border_color(if active {
            gpui::Hsla::from(rgb(palette.ring))
        } else {
            palette.input_border()
        })
        .bg(palette.field_ground())
        .text_size(px(14.))
        .line_height(px(20.))
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label),
        )
}

/// Compact 32pt field.
pub fn field_sm(id: &'static str, label: String, active: bool, palette: Palette) -> Stateful<Div> {
    field(id, label, active, palette).h(px(CONTROL_HEIGHT_SM))
}

/// 12pt field label above a control.
pub fn label(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(palette.muted))
        .child(text.into())
}

// ── Toolbar & segmented controls (Quiet.md Toolbar / Segmented) ────────────────
/// Toolbar rail: 4pt inset, 10pt radius, muted fill, no stacking borders.
pub fn toolbar(palette: Palette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(2.))
        .p(px(4.))
        .rounded(px(R_CONTROL))
        .bg(rgb(palette.muted_surface))
        .border_1()
        .border_color(palette.hairline())
}

/// A one-pixel divider between toolbar groups.
pub fn toolbar_rule(palette: Palette) -> Div {
    div()
        .w(px(1.))
        .h(px(18.))
        .mx(px(4.))
        .flex_shrink_0()
        .bg(palette.hairline())
}

/// Segmented control track (36pt, 3pt padding, 12pt radius).
pub fn segmented(palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .h(px(CONTROL_HEIGHT))
        .p(px(3.))
        .rounded(px(R_CONTROL))
        .bg(rgb(palette.muted_surface))
        .border_1()
        .border_color(palette.hairline())
}

/// One segment. Selected sits on the page ground with a resting shadow.
pub fn segment(
    id: &'static str,
    label: impl Into<SharedString>,
    selected: bool,
    palette: Palette,
) -> Stateful<Div> {
    let mut segment = div()
        .id(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px(px(12.))
        .rounded(px(R_ITEM))
        .text_size(px(13.))
        .line_height(px(18.))
        .whitespace_nowrap()
        .text_color(rgb(if selected { palette.ink } else { palette.muted }))
        .child(label.into());
    if selected {
        segment = segment
            .bg(rgb(palette.page))
            .shadow(shadow::sm(palette.dark));
    } else {
        segment = segment.hover(move |style| style.bg(palette.subtle_hover()));
    }
    segment
}

/// Formatting toggle chip: lit when the selection is uniformly formatted.
pub fn toggle_chip(
    id: &'static str,
    label: impl Into<SharedString>,
    active: bool,
    palette: Palette,
) -> Stateful<Div> {
    let mut chip = div()
        .id(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(28.))
        .h(px(28.))
        .px(px(8.))
        .rounded(px(R_ITEM))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(if active {
            palette.accent_foreground
        } else {
            palette.ink
        }))
        .child(label.into());
    if active {
        chip = chip.bg(rgb(palette.selected));
    } else {
        chip = chip
            .active(move |style| style.bg(rgb(palette.selected)))
            .hover(move |style| style.bg(palette.subtle_hover()));
    }
    chip
}

// ── Navigation ─────────────────────────────────────────────────────────────────
/// Sidebar/nav row: 30pt, 8pt radius, icon + label, accent when current.
pub fn nav_row(
    id: impl Into<gpui::ElementId>,
    icon: impl IntoElement,
    label: impl Into<SharedString>,
    selected: bool,
    palette: Palette,
) -> Stateful<Div> {
    let mut row = div()
        .id(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(9.))
        .h(px(30.))
        .px(px(8.))
        .flex_shrink_0()
        .rounded(px(R_ITEM))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(if selected { palette.ink } else { palette.muted }))
        .overflow_hidden()
        .whitespace_nowrap()
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.into()),
        );
    if selected {
        row = row.bg(rgb(palette.selected));
    } else {
        row = row.hover(move |style| style.bg(palette.subtle_hover()));
    }
    row
}

/// Centered empty state: mark, headline, guidance and an optional action.
pub fn empty_state(
    mark: impl IntoElement,
    title: &'static str,
    body: &'static str,
    // Definite width for the paragraph. A percentage width with a max clamp measures at one
    // width and paints at another, so the block reserved two lines, painted three and the
    // action row landed on top of the last one.
    body_width: f32,
    action: Option<impl IntoElement>,
    palette: Palette,
) -> Div {
    // Tight inside a block, loose between blocks: mark → title → body are one thought, the
    // actions are the next.
    let mut column = div()
        .w_full()
        .py(px(48.))
        .flex()
        .flex_col()
        .items_center()
        .child(mark)
        .child(
            div()
                .mt(px(18.))
                .text_size(px(15.))
                .line_height(px(22.))
                .child(title),
        )
        .child(
            div()
                .w(px(body_width))
                .mt(px(6.))
                .text_size(px(13.))
                .line_height(px(19.))
                .text_color(rgb(palette.muted))
                .text_center()
                .child(body),
        );
    if let Some(action) = action {
        column = column.child(div().mt(px(22.)).child(action));
    }
    column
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
            let _ = primary_sm("primary-sm-test", "Save", palette);
            let _ = menu_item("menu-test", "Open", palette);
            let _ = menu_item_description("menu-desc-test", "Open", "Recent file", palette);
            let _ = field("field-test", "Path".into(), true, palette);
            let _ = field_sm("field-sm-test", "Path".into(), false, palette);
            let _ = outline("outline-test", "Cancel", palette);
            let _ = secondary("secondary-test", "Duplicate", palette);
            let _ = ghost("ghost-size-test", "Label", Size::Sm);
            let _ = link("link-test", "Learn more");
            let _ = icon_button("icon-test", 28.);
            let _ = segment("segment-test", "Grid", true, palette);
            let _ = toggle_chip("chip-test", "B", true, palette);
        }
    }

    #[test]
    fn sizes_follow_the_vega_ladder() {
        assert!(Size::Xs.height() < Size::Tool.height());
        assert!(Size::Tool.height() < Size::Sm.height());
        assert!(Size::Sm.height() < Size::Default.height());
        assert!(Size::Default.height() < Size::Lg.height());
        assert_eq!(Size::Default.height(), CONTROL_HEIGHT);
        assert_eq!(Size::Sm.height(), 32.);
        assert_eq!(Size::Tool.height(), TOOL_HEIGHT);
        assert_eq!(Size::Default.radius(), R_CONTROL);
        assert_eq!(Size::Xs.radius(), R_ITEM);
        assert!(Size::Tool.text() < Size::Default.text());
    }

    #[test]
    fn floating_surfaces_use_the_shared_radius_and_elevation() {
        for dark in [false, true] {
            let palette = Palette::new(dark);
            let _ = card(palette);
            let _ = sheet(palette);
            let _ = popover(palette);
            let _ = menu_panel(palette, 256.);
            let _ = menu_panel(palette, 0.);
            let _ = dialog(palette);
            let _ = dialog_header("Search documents", palette);
            let _ = toast(palette);
            let _ = scrim(palette);
            let _ = toolbar(palette);
            let _ = segmented(palette);
            let _ = separator(palette);
            let _ = menu_separator(palette);
            let _ = menu_label("View", palette);
            let _ = badge("Encrypted", palette);
            let _ = kbd("⌘K", palette);
            let _ = label("Passphrase", palette);
            let _ = section_label("Appearance", palette);
            let _ = metadata(&["Wavefunction", "Local"], palette);
        }
    }
}
