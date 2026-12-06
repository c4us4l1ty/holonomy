use gpui::prelude::*;
use gpui::{
    App, Application, Bounds, Context, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, FontWeight, IntoElement, MouseButton, Pixels, Render, Role, StyledText,
    TextLayout, UTF16Selection, Window, WindowOptions, canvas, div, px, rgb,
};
use holonomy_v7_text_window::{DraftError, MarkdownDraft};
use std::ops::Range;

const CANVAS: u32 = 0x11141b;
const SURFACE: u32 = 0x181c25;
const SURFACE_HIGHLIGHT: u32 = 0x212734;
const LINE: u32 = 0x2a303d;
const TEXT: u32 = 0xe8ebf2;
const MUTED: u32 = 0x929bad;
const ACCENT: u32 = 0x8ac7b4;
const MAX_NATIVE_TEXT_QUERY_BYTES: usize = 4 * 1024;

struct OfflineShell {
    draft: MarkdownDraft,
    focus_handle: FocusHandle,
    preview_layout: TextLayout,
}

fn native_text_for_range(
    draft: &MarkdownDraft,
    range: Range<usize>,
) -> Result<(Range<usize>, String), DraftError> {
    let (actual_range, text) = draft.text_for_utf16_range(range, MAX_NATIVE_TEXT_QUERY_BYTES)?;
    Ok((actual_range, text.to_owned()))
}

fn check_preview_edit_size(
    draft: &MarkdownDraft,
    range: Range<usize>,
    replacement: &str,
) -> Result<(), DraftError> {
    let replaced = draft.utf16_range_to_bytes(range)?;
    let final_bytes = draft
        .len_bytes()
        .checked_sub(replaced.len())
        .and_then(|remaining| remaining.checked_add(replacement.len()))
        .ok_or(DraftError::ExceedsLimit)?;
    if final_bytes > MAX_NATIVE_TEXT_QUERY_BYTES {
        return Err(DraftError::ExceedsLimit);
    }
    Ok(())
}

fn replace_native_text(
    draft: &mut MarkdownDraft,
    range: Option<Range<usize>>,
    text: &str,
) -> Result<(), DraftError> {
    let range = range.unwrap_or_else(|| draft.selection_utf16());
    check_preview_edit_size(draft, range.clone(), text)?;
    draft.replace_utf16_range(range, text)
}

fn replace_and_mark_native_text(
    draft: &mut MarkdownDraft,
    range: Option<Range<usize>>,
    text: &str,
    selected_range: Option<Range<usize>>,
) -> Result<(), DraftError> {
    let range = range.unwrap_or_else(|| draft.selection_utf16());
    let selected_range =
        selected_range.unwrap_or_else(|| text.encode_utf16().count()..text.encode_utf16().count());
    check_preview_edit_size(draft, range.clone(), text)?;
    draft.replace_and_mark_utf16_range(range, text, selected_range)
}

fn line_fragment_bounds(
    start: gpui::Point<Pixels>,
    end: gpui::Point<Pixels>,
    height: Pixels,
) -> Bounds<Pixels> {
    let left = start.x.min(end.x);
    let right = start.x.max(end.x).max(left + px(1.));
    Bounds::from_corners(
        gpui::point(left, start.y),
        gpui::point(right, start.y + height),
    )
}

impl OfflineShell {
    fn preview_utf16_range(&self) -> Range<usize> {
        0..self.preview_layout.text().encode_utf16().count()
    }

    fn preview_byte_range(&self, range_utf16: Range<usize>) -> Option<Range<usize>> {
        let preview = self.preview_layout.text();
        if range_utf16.end > preview.encode_utf16().count() {
            return None;
        }
        let range_bytes = self.draft.utf16_range_to_bytes(range_utf16).ok()?;
        (range_bytes.end <= preview.len()).then_some(range_bytes)
    }

    fn preview_bounds_for_range(&self, range_utf16: Range<usize>) -> Option<Bounds<Pixels>> {
        let range_bytes = self.preview_byte_range(range_utf16)?;
        let start = self.preview_layout.position_for_index(range_bytes.start)?;
        let end = self.preview_layout.position_for_index(range_bytes.end)?;
        if start.y != end.y {
            return None;
        }
        Some(line_fragment_bounds(
            start,
            end,
            self.preview_layout.line_height(),
        ))
    }

    fn preview_index_for_point(&self, point: gpui::Point<Pixels>) -> Option<usize> {
        let preview = self.preview_layout.text();
        let byte_offset = match self.preview_layout.index_for_position(point) {
            Ok(index) | Err(index) => index.min(preview.len()),
        };
        if !preview.is_char_boundary(byte_offset) {
            return None;
        }
        self.draft.byte_offset_to_utf16(byte_offset).ok()
    }
}

impl EntityInputHandler for OfflineShell {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let preview_end = self.preview_utf16_range().end;
        if range.start > preview_end {
            return None;
        }
        let bounded_range = range.start..range.end.min(preview_end);
        let (actual, text) = native_text_for_range(&self.draft, bounded_range).ok()?;
        *adjusted_range = Some(actual);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let range = self.draft.selection_utf16();
        self.preview_byte_range(range.clone())?;
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.draft
            .marked_range_utf16()
            .filter(|range| self.preview_byte_range(range.clone()).is_some())
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.unmark_text();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.unwrap_or_else(|| self.draft.selection_utf16());
        if self.preview_byte_range(range.clone()).is_some()
            && replace_native_text(&mut self.draft, Some(range), text).is_ok()
        {
            window.notify_text_input_changed(&self.focus_handle);
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.unwrap_or_else(|| self.draft.selection_utf16());
        if self.preview_byte_range(range.clone()).is_some()
            && replace_and_mark_native_text(
                &mut self.draft,
                Some(range),
                new_text,
                new_selected_range,
            )
            .is_ok()
        {
            window.notify_text_input_changed(&self.focus_handle);
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.preview_bounds_for_range(range_utf16)
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.preview_bounds_for_range(range_utf16)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.preview_index_for_point(point)
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preview_byte_range(range_utf16.clone()).is_some()
            && self.draft.set_selection_utf16(range_utf16).is_ok()
        {
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.draft.as_markdown().encode_utf16().count())
    }

    fn text_input_editable_range(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        Some(self.preview_utf16_range())
    }
}

impl Render for OfflineShell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let focus_handle = self.focus_handle.clone();
        let source = self
            .draft
            .text_for_utf16_range(
                0..self.draft.as_markdown().encode_utf16().count(),
                MAX_NATIVE_TEXT_QUERY_BYTES,
            )
            .expect("whole draft range is valid")
            .1
            .to_owned();
        let rendered_source = StyledText::new(source.clone());
        self.preview_layout = rendered_source.layout().clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .child(title_bar())
            .child(div().flex_1().flex().child(sidebar()).child(workspace(
                view,
                focus_handle,
                source,
                rendered_source,
            )))
            .child(status_bar())
    }
}

fn title_bar() -> impl IntoElement {
    div()
        .h(px(56.))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px_5()
        .bg(rgb(SURFACE))
        .border_b_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .w(px(28.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(ACCENT))
                        .text_color(rgb(CANVAS))
                        .font_weight(FontWeight(700.))
                        .child("H"),
                )
                .child(div().w(px(10.)))
                .child(div().font_weight(FontWeight(600.)).child("Holonomy"))
                .child(div().w(px(12.)))
                .child(div().text_color(rgb(MUTED)).child("/"))
                .child(div().w(px(12.)))
                .child(div().text_color(rgb(MUTED)).child("Workspace")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .child(div().text_color(rgb(ACCENT)).child("●"))
                .child(div().w(px(8.)))
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .text_size(px(12.))
                        .child("Offline shell preview"),
                ),
        )
}

fn sidebar() -> impl IntoElement {
    div()
        .w(px(224.))
        .h_full()
        .flex()
        .flex_col()
        .justify_between()
        .p_4()
        .bg(rgb(SURFACE))
        .border_r_1()
        .border_color(rgb(LINE))
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(10.))
                        .font_weight(FontWeight(700.))
                        .text_color(rgb(MUTED))
                        .child("LIBRARY"),
                )
                .child(nav_item("▤", "All documents", true))
                .child(nav_item("◷", "Recently opened", false))
                .child(div().h(px(26.)))
                .child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(10.))
                        .font_weight(FontWeight(700.))
                        .text_color(rgb(MUTED))
                        .child("WORKSPACE"),
                )
                .child(
                    div()
                        .px_2()
                        .py_2()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child("No folders yet"),
                ),
        )
        .child(
            div()
                .p_3()
                .bg(rgb(SURFACE_HIGHLIGHT))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight(600.))
                        .child("LOCAL WORKSPACE"),
                )
                .child(div().h(px(5.)))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child("Document actions are not connected yet."),
                ),
        )
}

fn nav_item(glyph: &'static str, label: &'static str, selected: bool) -> impl IntoElement {
    let background = if selected { SURFACE_HIGHLIGHT } else { SURFACE };
    let foreground = if selected { TEXT } else { MUTED };
    div()
        .w_full()
        .flex()
        .items_center()
        .px_2()
        .py_2()
        .bg(rgb(background))
        .text_color(rgb(foreground))
        .child(div().w(px(22.)).child(glyph))
        .child(div().text_size(px(12.)).child(label))
}

fn workspace(
    view: Entity<OfflineShell>,
    focus_handle: FocusHandle,
    source: String,
    rendered_source: StyledText,
) -> impl IntoElement {
    div()
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            div()
                .w(px(560.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .font_weight(FontWeight(600.))
                        .text_size(px(24.))
                        .child("A calmer place for your notes"),
                )
                .child(div().h(px(12.)))
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .text_size(px(14.))
                        .child("A small, local Markdown draft. Click the source area to edit."),
                )
                .child(div().h(px(22.)))
                .child(
                    div()
                        .id("markdown-source-editor")
                        .role(Role::TextInput)
                        .accessibility_id("markdown-source-editor")
                        .aria_label("Markdown source editor")
                        .aria_description("Edits the visible bounded Markdown source preview.")
                        .aria_value(source.clone())
                        .relative()
                        .track_focus(&focus_handle)
                        .on_mouse_down(MouseButton::Left, {
                            let focus_handle = focus_handle.clone();
                            let click_view = view.clone();
                            move |_, window, cx| {
                                window.focus(&focus_handle, cx);
                                let end = {
                                    let draft = &click_view.read(cx).draft;
                                    native_text_for_range(
                                        draft,
                                        0..draft.as_markdown().encode_utf16().count(),
                                    )
                                    .map(|(_, text)| text.encode_utf16().count())
                                    .unwrap_or(0)
                                };
                                click_view.update(cx, |shell, cx| {
                                    let _ = shell.draft.set_selection_utf16(end..end);
                                    cx.notify();
                                });
                                window.request_virtual_keyboard();
                                window.notify_text_selection_changed(&focus_handle);
                            }
                        })
                        .w_full()
                        .min_h(px(220.))
                        .p_4()
                        .bg(rgb(SURFACE))
                        .border_1()
                        .border_color(rgb(LINE))
                        .text_size(px(14.))
                        .text_color(rgb(TEXT))
                        .child(rendered_source)
                        .child(div().absolute().inset_0().child(canvas(
                            |_, _, _| {},
                            move |bounds, _, window, cx| {
                                window.handle_input(
                                    &focus_handle,
                                    ElementInputHandler::new(bounds, view),
                                    cx,
                                );
                            },
                        ))),
                )
                .child(div().h(px(10.)))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child("Source preview: first 4 KiB · draft cap: 64 KiB · no file I/O"),
                ),
        )
}

fn status_bar() -> impl IntoElement {
    div()
        .h(px(30.))
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px_4()
        .bg(rgb(SURFACE))
        .border_t_1()
        .border_color(rgb(LINE))
        .text_size(px(10.))
        .text_color(rgb(MUTED))
        .child(div().child("Holonomy v7 · Linux shell"))
        .child(div().child("Preview build"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_adapter_caps_text_queries_and_preserves_utf16_adjustment() {
        let full = "x".repeat(holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES);
        let draft = MarkdownDraft::from_markdown(&full).unwrap();
        let (actual, text) =
            native_text_for_range(&draft, 0..holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES)
                .unwrap();
        assert_eq!(text.len(), MAX_NATIVE_TEXT_QUERY_BYTES);
        assert_eq!(actual, 0..MAX_NATIVE_TEXT_QUERY_BYTES);
    }

    #[test]
    fn native_adapter_routes_selection_replacement_and_ime_composition() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        let (actual, text) = native_text_for_range(&draft, 1..3).unwrap();
        assert_eq!(actual, 1..3);
        assert_eq!(text, "🙂");

        draft.set_selection_utf16(1..3).unwrap();
        replace_native_text(&mut draft, None, "é").unwrap();
        assert_eq!(draft.as_markdown(), "AéZ");
        assert_eq!(draft.selection_utf16(), 2..2);

        replace_and_mark_native_text(&mut draft, Some(1..2), "かな🙂", Some(2..4)).unwrap();
        assert_eq!(draft.as_markdown(), "Aかな🙂Z");
        assert_eq!(draft.marked_range_utf16(), Some(1..5));
        assert_eq!(draft.selection_utf16(), 3..5);
    }

    #[test]
    fn native_adapter_rejects_edits_past_the_rendered_preview_limit() {
        let full = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES);
        let mut draft = MarkdownDraft::from_markdown(&full).unwrap();
        draft
            .set_selection_utf16(
                MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES,
            )
            .unwrap();
        assert_eq!(
            replace_native_text(&mut draft, None, "y"),
            Err(DraftError::ExceedsLimit)
        );
        assert_eq!(draft.as_markdown(), full);
        assert_eq!(
            draft.selection_utf16(),
            MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES
        );
    }

    #[test]
    fn native_adapter_rejects_over_limit_replacements_atomically() {
        let full = "x".repeat(holonomy_v7_text_window::MAX_MARKDOWN_DRAFT_BYTES);
        let mut draft = MarkdownDraft::from_markdown(&full).unwrap();
        draft.set_selection_utf16(0..0).unwrap();
        assert_eq!(
            replace_native_text(&mut draft, Some(0..0), "y"),
            Err(DraftError::ExceedsLimit)
        );
        assert_eq!(draft.len_bytes(), full.len());
        assert_eq!(draft.selection_utf16(), 0..0);
    }
}

fn main() {
    let platform = gpui_linux::current_platform(false);
    Application::with_platform(platform).run(|cx: &mut App| {
        let window = cx
            .open_window(WindowOptions::default(), |_, cx| {
                cx.new(|cx| OfflineShell {
                    draft: MarkdownDraft::from_markdown(
                        "# Your notes\\n\\nClick here and start typing in Markdown.",
                    )
                    .expect("sample draft is below the fixed byte limit"),
                    focus_handle: cx.focus_handle(),
                    preview_layout: TextLayout::default(),
                })
            })
            .expect("failed to open the Holonomy shell window");

        if std::env::var_os("HOLONOMY_SMOKE_TEST").is_some() {
            // GPUI invokes next-frame callbacks before drawing that frame. Queue a second
            // callback so its invocation proves the first event-loop frame was drawn and
            // presented. Quit from inside the event loop, not during launch initialization.
            window
                .update(cx, |_, window, _| {
                    window.on_next_frame(|window, _| {
                        window.on_next_frame(|_, cx| {
                            println!("HOLONOMY_FRAME_PRESENTED");
                            cx.quit();
                        });
                    });
                })
                .expect("failed to schedule the GPUI frame smoke check");
        }
    });
}
