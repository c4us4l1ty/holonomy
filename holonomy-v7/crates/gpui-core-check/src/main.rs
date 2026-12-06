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
const STARTER_MARKDOWN: &str = "# Your notes\n\nClick here and start typing in Markdown.";

struct OfflineShell {
    draft: MarkdownDraft,
    focus_handle: FocusHandle,
    preview_layout: TextLayout,
}

fn apply_navigation_key(draft: &mut MarkdownDraft, key: &str, extend: bool) -> bool {
    match key {
        "left" => draft.move_selection_by_grapheme(false, extend),
        "right" => draft.move_selection_by_grapheme(true, extend),
        "home" => draft.move_selection_to_line_boundary(false, extend),
        "end" => draft.move_selection_to_line_boundary(true, extend),
        _ => return false,
    }
    true
}

fn apply_deletion_key(draft: &mut MarkdownDraft, key: &str) -> Option<bool> {
    if key.eq_ignore_ascii_case("backspace") {
        Some(
            draft
                .delete_backward()
                .expect("draft selection is always a valid deletion range"),
        )
    } else if key.eq_ignore_ascii_case("delete") {
        Some(
            draft
                .delete_forward()
                .expect("draft selection is always a valid deletion range"),
        )
    } else {
        None
    }
}

fn accessibility_preview_range(draft: &MarkdownDraft) -> Range<usize> {
    let source_len = draft.as_markdown().encode_utf16().count();
    draft
        .text_for_utf16_range(0..source_len, MAX_NATIVE_TEXT_QUERY_BYTES)
        .expect("whole draft range is valid")
        .0
}

fn accessibility_preview_value(draft: &MarkdownDraft) -> String {
    let source_len = draft.as_markdown().encode_utf16().count();
    draft
        .text_for_utf16_range(0..source_len, MAX_NATIVE_TEXT_QUERY_BYTES)
        .expect("whole draft range is valid")
        .1
        .to_owned()
}

fn utf16_offset_to_character_index(text: &str, offset: usize) -> Option<usize> {
    let mut utf16_offset = 0;
    let mut character_index = 0;
    for character in text.chars() {
        if utf16_offset == offset {
            return Some(character_index);
        }
        utf16_offset += character.len_utf16();
        character_index += 1;
        if utf16_offset > offset {
            return None;
        }
    }
    (utf16_offset == offset).then_some(character_index)
}

fn accessibility_text_selection(
    text: &str,
    range: Range<usize>,
    reversed: bool,
) -> Option<(usize, usize)> {
    let (anchor, focus) = if reversed {
        (range.end, range.start)
    } else {
        (range.start, range.end)
    };
    Some((
        utf16_offset_to_character_index(text, anchor)?,
        utf16_offset_to_character_index(text, focus)?,
    ))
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

fn native_replacement_range(draft: &MarkdownDraft, range: Option<Range<usize>>) -> Range<usize> {
    range
        .or_else(|| draft.marked_range_utf16())
        .unwrap_or_else(|| draft.selection_utf16())
}

fn replace_native_text(
    draft: &mut MarkdownDraft,
    range: Option<Range<usize>>,
    text: &str,
) -> Result<(), DraftError> {
    let range = native_replacement_range(draft, range);
    check_preview_edit_size(draft, range.clone(), text)?;
    draft.replace_utf16_range(range, text)
}

fn replace_and_mark_native_text(
    draft: &mut MarkdownDraft,
    range: Option<Range<usize>>,
    text: &str,
    selected_range: Option<Range<usize>>,
) -> Result<(), DraftError> {
    let range = native_replacement_range(draft, range);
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

fn preview_byte_range(
    draft: &MarkdownDraft,
    layout: &TextLayout,
    range_utf16: Range<usize>,
) -> Option<Range<usize>> {
    let preview = layout.text();
    if range_utf16.end > preview.encode_utf16().count() {
        return None;
    }
    let range_bytes = draft.utf16_range_to_bytes(range_utf16).ok()?;
    (range_bytes.end <= preview.len()).then_some(range_bytes)
}

fn is_rtl_alphanumeric(character: char) -> bool {
    matches!(
        character as u32,
        0x0590..=0x08ff
            | 0xfb1d..=0xfdff
            | 0xfe70..=0xfeff
            | 0x10800..=0x10fff
            | 0x1e800..=0x1eeff
    )
}

fn is_pure_rtl_paragraph(text: &str) -> bool {
    let mut has_alphanumeric = false;
    for character in text.chars().filter(|character| character.is_alphanumeric()) {
        has_alphanumeric = true;
        if !is_rtl_alphanumeric(character) {
            return false;
        }
    }
    has_alphanumeric
}

fn pure_rtl_line_x_for_index(
    paragraph: &gpui::WrappedLineLayout,
    text: &str,
    byte_index: usize,
) -> Option<Pixels> {
    if !is_pure_rtl_paragraph(text) || !paragraph.wrap_boundaries().is_empty() {
        return None;
    }
    Some(paragraph.unwrapped_layout.width - paragraph.unwrapped_layout.x_for_index(byte_index))
}

fn rtl_caret_position(layout: &TextLayout, byte_index: usize) -> Option<gpui::Point<Pixels>> {
    let paragraphs = layout.line_layouts();
    if paragraphs.len() != 1 {
        return None;
    }
    let paragraph = paragraphs.first()?;
    let text = layout.text();
    let x = pure_rtl_line_x_for_index(paragraph, &text, byte_index)?;
    let mut position = layout.position_for_index(byte_index)?;
    position.x = layout.bounds().origin.x + x;
    Some(position)
}

fn preview_bounds_for_range(
    draft: &MarkdownDraft,
    layout: &TextLayout,
    range_utf16: Range<usize>,
) -> Option<Vec<Bounds<Pixels>>> {
    let range = preview_byte_range(draft, layout, range_utf16)?;
    let text = layout.text();
    let line_height = layout.line_height();
    if text.is_empty() {
        let origin = layout.bounds().origin;
        return Some(vec![line_fragment_bounds(origin, origin, line_height)]);
    }
    if range.is_empty() {
        let position = rtl_caret_position(layout, range.start)
            .or_else(|| layout.position_for_index(range.start))?;
        return Some(vec![line_fragment_bounds(position, position, line_height)]);
    }

    let mut fragments: Vec<Bounds<Pixels>> = Vec::new();
    let mut paragraph_start = 0;
    let mut paragraph_y = layout.bounds().origin.y;
    for paragraph in layout.line_layouts() {
        let paragraph_end = paragraph_start + paragraph.len();
        let mut row_starts = vec![0];
        for boundary in paragraph.wrap_boundaries() {
            let glyph = &paragraph.runs()[boundary.run_ix].glyphs[boundary.glyph_ix];
            if glyph.index > *row_starts.last().unwrap() && glyph.index < paragraph.len() {
                row_starts.push(glyph.index);
            }
        }
        row_starts.push(paragraph.len());
        let paragraph_text = &text[paragraph_start..paragraph_end];
        let line_x_for_index = |index| {
            pure_rtl_line_x_for_index(&paragraph, paragraph_text, index)
                .unwrap_or_else(|| paragraph.unwrapped_layout.x_for_index(index))
        };

        for (row_index, row) in row_starts.windows(2).enumerate() {
            let row_start = row[0];
            let row_end = row[1];
            let selected_start = range.start.max(paragraph_start + row_start);
            let selected_end = range.end.min(paragraph_start + row_end);
            if selected_start >= selected_end {
                continue;
            }
            let row_origin = gpui::point(
                layout.bounds().origin.x,
                paragraph_y + line_height * row_index,
            );
            let row_start_x = line_x_for_index(row_start);
            let start = gpui::point(
                row_origin.x + line_x_for_index(selected_start - paragraph_start) - row_start_x,
                row_origin.y,
            );
            let end = gpui::point(
                row_origin.x + line_x_for_index(selected_end - paragraph_start) - row_start_x,
                row_origin.y,
            );
            fragments.push(line_fragment_bounds(start, end, line_height));
        }

        let has_newline = paragraph_end < text.len();
        if has_newline && range.start <= paragraph_end && range.end > paragraph_end {
            let row_index = row_starts.len().saturating_sub(2);
            let row_start = *row_starts.get(row_index).unwrap_or(&0);
            let x = layout.bounds().origin.x + line_x_for_index(paragraph.len())
                - line_x_for_index(row_start);
            let y = paragraph_y + line_height * row_index;
            if let Some(fragment) = fragments
                .iter_mut()
                .rev()
                .find(|fragment| fragment.origin.y == y)
            {
                fragment.size.width += px(1.);
            } else {
                let end = gpui::point(x + px(1.), y);
                let start = gpui::point(x, y);
                fragments.push(line_fragment_bounds(start, end, line_height));
            }
        }

        paragraph_y += paragraph.size(line_height).height;
        paragraph_start = paragraph_end + usize::from(has_newline);
    }

    Some(fragments)
}

fn preview_index_for_point(
    draft: &MarkdownDraft,
    layout: &TextLayout,
    point: gpui::Point<Pixels>,
) -> Option<usize> {
    let preview = layout.text();
    let byte_offset = match layout.index_for_position(point) {
        Ok(index) | Err(index) => index.min(preview.len()),
    };
    if !preview.is_char_boundary(byte_offset) {
        return None;
    }
    draft.byte_offset_to_utf16(byte_offset).ok()
}

impl OfflineShell {
    fn preview_utf16_range(&self) -> Range<usize> {
        0..self.preview_layout.text().encode_utf16().count()
    }

    fn preview_byte_range(&self, range_utf16: Range<usize>) -> Option<Range<usize>> {
        preview_byte_range(&self.draft, &self.preview_layout, range_utf16)
    }

    fn preview_bounds_for_range(&self, range_utf16: Range<usize>) -> Option<Bounds<Pixels>> {
        preview_bounds_for_range(&self.draft, &self.preview_layout, range_utf16)?
            .into_iter()
            .next()
    }

    fn preview_selection_bounds_for_range(&self, range_utf16: Range<usize>) -> Vec<Bounds<Pixels>> {
        preview_bounds_for_range(&self.draft, &self.preview_layout, range_utf16).unwrap_or_default()
    }

    fn preview_index_for_point(&self, point: gpui::Point<Pixels>) -> Option<usize> {
        preview_index_for_point(&self.draft, &self.preview_layout, point)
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
            reversed: self.draft.selection_reversed(),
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
        let range = native_replacement_range(&self.draft, range);
        if self.preview_byte_range(range.clone()).is_some()
            && replace_native_text(&mut self.draft, Some(range), text).is_ok()
        {
            if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some() {
                println!("HOLONOMY_NATIVE_TEXT={}", self.draft.as_markdown());
            }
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
        let range = native_replacement_range(&self.draft, range);
        if self.preview_byte_range(range.clone()).is_some()
            && replace_and_mark_native_text(
                &mut self.draft,
                Some(range),
                new_text,
                new_selected_range,
            )
            .is_ok()
        {
            if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some() {
                println!(
                    "HOLONOMY_NATIVE_MARKED={} range={:?}",
                    self.draft.as_markdown(),
                    self.draft.marked_range_utf16()
                );
            }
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
        self.preview_selection_bounds_for_range(range_utf16)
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
        Some(accessibility_preview_range(&self.draft).end)
    }

    fn text_input_editable_range(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        Some(accessibility_preview_range(&self.draft))
    }
}

impl Render for OfflineShell {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let focus_handle = self.focus_handle.clone();
        let source = accessibility_preview_value(&self.draft);
        let selection = self.draft.selection_utf16();
        let selection_reversed = self.draft.selection_reversed();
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
                selection,
                selection_reversed,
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
    selection: Range<usize>,
    selection_reversed: bool,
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
                        .a11y_synthetic_children({
                            let text = source.clone();
                            move |builder| {
                                let mut text_run = gpui::accesskit::Node::new(Role::TextRun);
                                text_run.set_value(text.clone());
                                text_run.set_character_lengths(
                                    text.chars()
                                        .map(|character| character.len_utf8() as u8)
                                        .collect::<Vec<u8>>(),
                                );
                                let run_id = builder.synthetic_node_id("markdown-preview");
                                if builder.push_child(run_id, text_run) {
                                    if let Some((anchor, focus)) = accessibility_text_selection(
                                        &text,
                                        selection.clone(),
                                        selection_reversed,
                                    ) {
                                        builder.parent_node().set_text_selection(
                                            gpui::accesskit::TextSelection {
                                                anchor: gpui::accesskit::TextPosition {
                                                    node: run_id,
                                                    character_index: anchor,
                                                },
                                                focus: gpui::accesskit::TextPosition {
                                                    node: run_id,
                                                    character_index: focus,
                                                },
                                            },
                                        );
                                    }
                                }
                            }
                        })
                        .relative()
                        .track_focus(&focus_handle)
                        .on_key_down({
                            let keyboard_view = view.clone();
                            let keyboard_focus = focus_handle.clone();
                            move |event, window, cx| {
                                let stroke = &event.keystroke;
                                let modifiers = stroke.modifiers;
                                if modifiers.control
                                    || modifiers.alt
                                    || modifiers.platform
                                    || modifiers.function
                                {
                                    return;
                                }
                                let key = stroke.key.as_str();
                                let is_enter = key.eq_ignore_ascii_case("enter")
                                    || key.eq_ignore_ascii_case("return");
                                let (handled, text_changed) =
                                    keyboard_view.update(cx, |shell, cx| {
                                        if shell.draft.marked_range_utf16().is_none() {
                                            if is_enter {
                                                let selection = shell.draft.selection_utf16();
                                                let changed = shell
                                                    .preview_byte_range(selection.clone())
                                                    .is_some()
                                                    && replace_native_text(
                                                        &mut shell.draft,
                                                        Some(selection),
                                                        "\n",
                                                    )
                                                    .is_ok();
                                                if changed {
                                                    cx.notify();
                                                }
                                                return (true, changed);
                                            }
                                            if let Some(changed) =
                                                apply_deletion_key(&mut shell.draft, key)
                                            {
                                                if changed {
                                                    cx.notify();
                                                }
                                                return (true, changed);
                                            }
                                        }

                                        let handled = apply_navigation_key(
                                            &mut shell.draft,
                                            key,
                                            modifiers.shift,
                                        );
                                        if handled {
                                            cx.notify();
                                        }
                                        (handled, false)
                                    });
                                if handled {
                                    if text_changed {
                                        window.notify_text_input_changed(&keyboard_focus);
                                        if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some() {
                                            let shell = keyboard_view.read(cx);
                                            println!(
                                                "HOLONOMY_NATIVE_TEXT={}",
                                                shell.draft.as_markdown()
                                            );
                                        }
                                    } else if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some() {
                                        let shell = keyboard_view.read(cx);
                                        let selection = shell.draft.selection_utf16();
                                        let reversed = shell.draft.selection_reversed();
                                        let bounds = shell
                                            .preview_selection_bounds_for_range(selection.clone());
                                        println!(
                                            "HOLONOMY_NATIVE_SELECTION={}..{} reversed={} bounds={}",
                                            selection.start,
                                            selection.end,
                                            reversed,
                                            bounds.len()
                                        );
                                    }
                                    window.notify_text_selection_changed(&keyboard_focus);
                                    cx.stop_propagation();
                                }
                            }
                        })
                        .on_mouse_down(MouseButton::Left, {
                            let focus_handle = focus_handle.clone();
                            let click_view = view.clone();
                            move |event, window, cx| {
                                window.focus(&focus_handle, cx);
                                let caret = click_view
                                    .read(cx)
                                    .preview_index_for_point(event.position)
                                    .unwrap_or(0);
                                click_view.update(cx, |shell, cx| {
                                    let _ = shell.draft.set_selection_utf16(caret..caret);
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
                        .child("Editor limit: 4 KiB · backing draft limit: 64 KiB · no file I/O"),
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
    use gpui::{TestAppContext, point, size};

    #[test]
    fn starter_markdown_uses_real_line_breaks() {
        assert_eq!(
            STARTER_MARKDOWN.lines().collect::<Vec<_>>(),
            [
                "# Your notes",
                "",
                "Click here and start typing in Markdown.",
            ]
        );
    }

    fn laid_out_text(cx: &mut TestAppContext, text: String, width: Pixels) -> TextLayout {
        let cx = cx.add_empty_window();
        let styled_text = StyledText::new(text);
        let layout = styled_text.layout().clone();
        cx.draw(point(px(0.), px(0.)), size(width, px(400.)), |_, _| {
            div().w(width).text_size(px(14.)).child(styled_text)
        });
        layout
    }

    #[test]
    fn layout_geometry_returns_a_fragment_for_each_wrapped_row() {
        let mut cx = TestAppContext::single();
        let text = "alpha beta gamma delta";
        let layout = laid_out_text(&mut cx, text.to_owned(), px(72.));
        let wrapped = layout.line_layouts();
        let row_count = wrapped[0].wrap_boundaries().len() + 1;
        assert!(row_count > 1, "test text must wrap in the GPUI layout");

        let draft = MarkdownDraft::from_markdown(text).unwrap();
        let bounds =
            preview_bounds_for_range(&draft, &layout, 0..text.encode_utf16().count()).unwrap();
        assert_eq!(bounds.len(), row_count);
        assert!(bounds.iter().all(|bound| bound.size.width > px(0.)));
        assert!(
            bounds
                .windows(2)
                .all(|pair| pair[0].origin.y < pair[1].origin.y)
        );
    }

    #[test]
    fn layout_geometry_handles_newlines_empty_text_and_unicode() {
        let mut cx = TestAppContext::single();
        let text = "first\nsecond🙂";
        let layout = laid_out_text(&mut cx, text.to_owned(), px(400.));
        let draft = MarkdownDraft::from_markdown(text).unwrap();
        let bounds =
            preview_bounds_for_range(&draft, &layout, 0..text.encode_utf16().count()).unwrap();
        assert_eq!(bounds.len(), 2);
        assert!(bounds[0].origin.y < bounds[1].origin.y);

        let newline_bounds = preview_bounds_for_range(&draft, &layout, 5..6).unwrap();
        assert_eq!(newline_bounds.len(), 1);
        assert!(newline_bounds[0].size.width >= px(1.));

        let unicode = "A🙂e\u{301}Z";
        let unicode_layout = laid_out_text(&mut cx, unicode.to_owned(), px(400.));
        let unicode_draft = MarkdownDraft::from_markdown(unicode).unwrap();
        assert!(preview_bounds_for_range(&unicode_draft, &unicode_layout, 1..3).is_some());
        assert!(preview_bounds_for_range(&unicode_draft, &unicode_layout, 4..5).is_some());
        let after_emoji = unicode_layout.position_for_index("A🙂".len()).unwrap();
        assert_eq!(
            preview_index_for_point(&unicode_draft, &unicode_layout, after_emoji),
            Some(3)
        );

        let empty_layout = laid_out_text(&mut cx, String::new(), px(400.));
        let empty_draft = MarkdownDraft::from_markdown("").unwrap();
        let empty_bounds = preview_bounds_for_range(&empty_draft, &empty_layout, 0..0).unwrap();
        assert_eq!(empty_bounds.len(), 1);
        assert!(empty_bounds[0].size.width >= px(1.));
    }

    #[test]
    fn layout_geometry_maps_rtl_carets_and_selection_fragments() {
        let mut cx = TestAppContext::single();
        let text = "אבג";
        let layout = laid_out_text(&mut cx, text.to_owned(), px(240.));
        let draft = MarkdownDraft::from_markdown(text).unwrap();
        let caret_x = (0..=3)
            .map(|offset| {
                preview_bounds_for_range(&draft, &layout, offset..offset).unwrap()[0]
                    .origin
                    .x
            })
            .collect::<Vec<_>>();
        assert!(
            caret_x.windows(2).all(|pair| pair[0] > pair[1]),
            "logical caret progression in an RTL run must move left: {caret_x:?}"
        );

        for range in [0..1, 1..2, 2..3, 0..3] {
            let fragments = preview_bounds_for_range(&draft, &layout, range).unwrap();
            assert_eq!(fragments.len(), 1);
            assert!(fragments[0].size.width > px(0.));
            assert!(fragments[0].size.height > px(0.));
        }

        let mixed = "אבג abc";
        let mixed_layout = laid_out_text(&mut cx, mixed.to_owned(), px(300.));
        let mixed_draft = MarkdownDraft::from_markdown(mixed).unwrap();
        let mixed_range = 0..mixed.encode_utf16().count();
        let mixed_bounds =
            preview_bounds_for_range(&mixed_draft, &mixed_layout, mixed_range).unwrap();
        assert!(!mixed_bounds.is_empty());
        assert!(
            mixed_bounds
                .iter()
                .all(|bounds| bounds.size.height > px(0.))
        );
    }

    #[test]
    fn layout_geometry_rejects_ranges_beyond_the_shaped_preview() {
        let mut cx = TestAppContext::single();
        let full = format!("{}outside", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES));
        let draft = MarkdownDraft::from_markdown(&full).unwrap();
        let (_, preview) = draft
            .text_for_utf16_range(0..full.encode_utf16().count(), MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        let layout = laid_out_text(&mut cx, preview.to_owned(), px(360.));
        let end = preview.encode_utf16().count();
        assert!(preview_byte_range(&draft, &layout, end..end).is_some());
        assert!(preview_byte_range(&draft, &layout, end..end + 1).is_none());
        assert!(preview_bounds_for_range(&draft, &layout, end..end + 1).is_none());
    }

    #[test]
    fn native_text_length_matches_the_utf8_bounded_preview() {
        let text = format!("{}🙂z", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1));
        let draft = MarkdownDraft::from_markdown(&text).unwrap();
        let preview_range = accessibility_preview_range(&draft);
        let preview = accessibility_preview_value(&draft);

        assert_eq!(preview.len(), MAX_NATIVE_TEXT_QUERY_BYTES - 1);
        assert_eq!(preview_range, 0..preview.encode_utf16().count());
        assert_eq!(preview_range.end, MAX_NATIVE_TEXT_QUERY_BYTES - 1);
        assert!(
            !preview.contains('🙂'),
            "the byte cap must not split a UTF-8 character"
        );
    }

    #[test]
    fn accessibility_tree_updates_value_focus_and_reversed_text_selection() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂é").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
        });
        assert!(cx.simulate_accessibility_activation().is_some());

        let update = cx
            .accessibility_tree_update()
            .expect("active accessibility adapter must receive an initial tree");
        let (input_id, input_node) = update
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::TextInput && node.label() == Some("Markdown source editor")
            })
            .expect("tree must contain the labeled Markdown input");
        assert_eq!(input_node.value(), Some("A🙂é"));
        let (run_id, text_run) = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextRun)
            .expect("input tree must contain its bounded text run");
        assert_eq!(text_run.value(), Some("A🙂é"));

        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        cx.run_until_parked();
        let focused_update = cx
            .accessibility_tree_update()
            .expect("focused frame must emit an accessibility update");
        assert_eq!(focused_update.focus, *input_id);

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell
                    .draft
                    .set_selection_utf16_oriented(1..3, true)
                    .unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        let selection_update = cx
            .accessibility_tree_update()
            .expect("selection change must update the accessibility tree");
        let input_node = selection_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("selection update must contain the text input");
        let selection = input_node
            .text_selection()
            .expect("text input must expose its text selection");
        assert_eq!(selection.anchor.node, *run_id);
        assert_eq!(selection.anchor.character_index, 2);
        assert_eq!(selection.focus.node, *run_id);
        assert_eq!(selection.focus.character_index, 1);

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.replace_range(0..1, "B").unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        let value_update = cx
            .accessibility_tree_update()
            .expect("content edit must update the accessibility tree");
        let input_node = value_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("content update must contain the text input");
        assert_eq!(input_node.value(), Some("B🙂é"));
        let text_run = value_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextRun)
            .map(|(_, node)| node)
            .expect("content update must retain the text run");
        assert_eq!(text_run.value(), Some("B🙂é"));

        let oversized_replacement = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES + 1);
        let (rejected, source_after_rejection) = cx.update(|_, app| {
            view.update(app, |shell, cx| {
                let rejected =
                    replace_native_text(&mut shell.draft, Some(0..0), &oversized_replacement)
                        .is_err();
                let source = shell.draft.as_markdown().to_owned();
                cx.notify();
                (rejected, source)
            })
        });
        assert!(rejected, "oversized native edit must be rejected");
        assert_eq!(source_after_rejection, "B🙂é");
        cx.run_until_parked();
        let rejected_update = cx
            .accessibility_tree_update()
            .expect("rejected edit render must retain an accessibility tree");
        let input_value = rejected_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.value());
        let run_value = rejected_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextRun)
            .and_then(|(_, node)| node.value());
        assert_eq!(input_value, Some("B🙂é"));
        assert_eq!(run_value, Some("B🙂é"));
    }

    #[test]
    fn dispatched_navigation_keys_update_selection_and_accessibility_tree() {
        let mut app = TestAppContext::single();
        let text = "A🙂e\u{301}Z";
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown(text).unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(6..6).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("left");
        cx.run_until_parked();
        let selection = cx.update(|_, app| view.read(app).draft.selection_utf16());
        assert_eq!(selection, 5..5, "Left moves by the final grapheme");

        cx.simulate_keystrokes("shift-left");
        cx.run_until_parked();
        let (selection, reversed) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.selection_utf16(),
                shell.draft.selection_reversed(),
            )
        });
        assert_eq!(
            selection,
            3..5,
            "Shift-Left selects the e plus combining mark"
        );
        assert!(reversed, "selection direction follows the active head");
        let update = cx
            .accessibility_tree_update()
            .expect("keyboard selection must update the active accessibility tree");
        let selection = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.text_selection())
            .expect("focused TextInput must expose the keyboard selection");
        assert_eq!(selection.anchor.character_index, 4);
        assert_eq!(selection.focus.character_index, 2);

        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        let selection = cx.update(|_, app| view.read(app).draft.selection_utf16());
        assert_eq!(selection, 0..0, "Home collapses to the start of the line");
        cx.simulate_keystrokes("shift-end");
        cx.run_until_parked();
        let (selection, reversed) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.selection_utf16(),
                shell.draft.selection_reversed(),
            )
        });
        assert_eq!(selection, 0..6, "Shift-End extends to the line end");
        assert!(!reversed);
        let update = cx
            .accessibility_tree_update()
            .expect("line selection must update the accessibility tree");
        let selection = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.text_selection())
            .expect("TextInput must expose the extended line selection");
        assert_eq!(selection.anchor.character_index, 0);
        assert_eq!(selection.focus.character_index, 5);

        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let (markdown, selection) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.draft.as_markdown().to_owned(),
                shell.draft.selection_utf16(),
            )
        });
        assert_eq!(
            markdown, "\n",
            "Enter replaces the selected line with a newline"
        );
        assert_eq!(selection, 1..1);
    }

    #[test]
    fn accessibility_selection_maps_utf16_orientation_to_text_run_characters() {
        let text = "A🙂é";
        assert_eq!(
            accessibility_text_selection(text, 1..3, false),
            Some((1, 2))
        );
        assert_eq!(accessibility_text_selection(text, 1..3, true), Some((2, 1)));
        assert_eq!(
            accessibility_text_selection(text, 3..3, false),
            Some((2, 2))
        );
        assert_eq!(
            accessibility_text_selection(text, 1..4, false),
            Some((1, 3))
        );
        assert_eq!(accessibility_text_selection(text, 1..5, false), None);
        assert_eq!(utf16_offset_to_character_index(text, 2), None);
    }

    #[test]
    fn accessibility_value_tracks_edits_and_stays_within_the_rendered_preview() {
        let mut draft = MarkdownDraft::from_markdown("first draft").unwrap();
        assert_eq!(accessibility_preview_value(&draft), "first draft");
        draft.replace_range(0..5, "updated").unwrap();
        assert_eq!(accessibility_preview_value(&draft), "updated draft");

        let long = format!("{}🙂", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1));
        let long_draft = MarkdownDraft::from_markdown(&long).unwrap();
        let value = accessibility_preview_value(&long_draft);
        assert_eq!(value.len(), MAX_NATIVE_TEXT_QUERY_BYTES - 1);
        assert!(value.is_char_boundary(value.len()));
    }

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
    fn native_adapter_replaces_marked_text_on_preedit_updates_and_commit() {
        let mut draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
        draft.set_selection_utf16(4..4).unwrap();

        replace_and_mark_native_text(&mut draft, None, "か", None).unwrap();
        assert_eq!(draft.as_markdown(), "A🙂Zか");
        assert_eq!(draft.marked_range_utf16(), Some(4..5));
        assert_eq!(draft.selection_utf16(), 5..5);

        replace_and_mark_native_text(&mut draft, None, "かな🙂", Some(0..2)).unwrap();
        assert_eq!(draft.as_markdown(), "A🙂Zかな🙂");
        assert_eq!(draft.marked_range_utf16(), Some(4..8));
        assert_eq!(draft.selection_utf16(), 4..6);

        replace_native_text(&mut draft, None, "仮名").unwrap();
        assert_eq!(draft.as_markdown(), "A🙂Z仮名");
        assert_eq!(draft.marked_range_utf16(), None);
        assert_eq!(draft.selection_utf16(), 6..6);
    }

    #[test]
    fn native_keyboard_deletion_removes_graphemes_and_selected_ranges() {
        let mut draft = MarkdownDraft::from_markdown("A🙂e\u{301}Z").unwrap();
        assert_eq!(apply_deletion_key(&mut draft, "backspace"), Some(true));
        assert_eq!(draft.as_markdown(), "A🙂e\u{301}");
        assert_eq!(apply_deletion_key(&mut draft, "Backspace"), Some(true));
        assert_eq!(draft.as_markdown(), "A🙂");

        draft.set_selection_utf16(1..3).unwrap();
        assert_eq!(apply_deletion_key(&mut draft, "delete"), Some(true));
        assert_eq!(draft.as_markdown(), "A");
        assert_eq!(draft.selection_utf16(), 1..1);

        assert_eq!(apply_deletion_key(&mut draft, "backspace"), Some(true));
        assert_eq!(draft.as_markdown(), "");
        assert_eq!(apply_deletion_key(&mut draft, "delete"), Some(false));
        assert_eq!(apply_deletion_key(&mut draft, "unknown"), None);

        let mut draft = MarkdownDraft::from_markdown("A🙂").unwrap();
        draft.set_selection_utf16(0..0).unwrap();
        assert_eq!(apply_deletion_key(&mut draft, "delete"), Some(true));
        assert_eq!(draft.as_markdown(), "🙂");
        assert_eq!(draft.selection_utf16(), 0..0);
    }

    #[test]
    fn native_keyboard_navigation_keeps_reversed_utf16_selection_direction() {
        let mut draft = MarkdownDraft::from_markdown("A🙂e\u{301}Z").unwrap();
        assert!(apply_navigation_key(&mut draft, "left", false));
        assert_eq!(draft.selection_utf16(), 5..5);
        assert!(apply_navigation_key(&mut draft, "left", true));
        assert_eq!(draft.selection_utf16(), 3..5);
        assert!(draft.selection_reversed());
        assert_eq!(draft.selection_head_utf16(), 3);

        assert!(apply_navigation_key(&mut draft, "right", true));
        assert_eq!(draft.selection_utf16(), 5..5);
        assert!(!draft.selection_reversed());
        assert!(apply_navigation_key(&mut draft, "right", true));
        assert_eq!(draft.selection_utf16(), 5..6);
        assert!(!draft.selection_reversed());
        assert!(!apply_navigation_key(&mut draft, "up", false));
    }

    #[test]
    fn native_adapter_rejects_edits_past_the_rendered_preview_limit() {
        let full = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES);
        let mut draft = MarkdownDraft::from_markdown(&full).unwrap();
        draft
            .set_selection_utf16(MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES)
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
        let wayland_native_input_smoke =
            std::env::var_os("HOLONOMY_NATIVE_WAYLAND_INPUT_SMOKE").is_some();
        let accessibility_limit_smoke =
            std::env::var_os("HOLONOMY_NATIVE_ACCESSIBILITY_LIMIT_SMOKE").is_some();
        let native_input_smoke = std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some()
            || wayland_native_input_smoke
            || accessibility_limit_smoke;
        let window = cx
            .open_window(WindowOptions::default(), |_, cx| {
                cx.new(|cx| {
                    let source = if accessibility_limit_smoke {
                        "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1)
                    } else if native_input_smoke {
                        "A🙂e\u{301}Z".to_owned()
                    } else {
                        STARTER_MARKDOWN.to_owned()
                    };
                    let mut draft = MarkdownDraft::from_markdown(&source)
                        .expect("sample draft is below the fixed byte limit");
                    if native_input_smoke {
                        let caret = if wayland_native_input_smoke {
                            5
                        } else if accessibility_limit_smoke {
                            source.encode_utf16().count()
                        } else {
                            6
                        };
                        draft
                            .set_selection_utf16(caret..caret)
                            .expect("native smoke caret is within the sample text");
                    }
                    OfflineShell {
                        draft,
                        focus_handle: cx.focus_handle(),
                        preview_layout: TextLayout::default(),
                    }
                })
            })
            .expect("failed to open the Holonomy shell window");

        if native_input_smoke {
            window
                .update(cx, |shell, window, cx| {
                    window.set_window_title("Holonomy Native Input Smoke");
                    let focus_handle = shell.focus_handle.clone();
                    window.focus(&focus_handle, cx);
                    window.on_next_frame(|window, _| {
                        window.on_next_frame(|_, _| {
                            println!("HOLONOMY_NATIVE_INPUT_READY");
                        });
                    });
                })
                .expect("failed to configure native input smoke window");
        }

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
