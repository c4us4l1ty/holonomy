mod network_boundary;

use gpui::prelude::*;
use gpui::{
    App, Application, Bounds, Context, DispatchPhase, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, FontWeight, IntoElement, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Render, Role, ScrollHandle, StyledText, TextLayout, UTF16Selection,
    Window, WindowOptions, canvas, div, px, rgb,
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
const SAMPLE_MARKDOWN_DRAFT: &str = "# Your notes\n\nClick here and start typing in Markdown.";

#[derive(Clone, Copy)]
enum HistoryAction {
    Undo,
    Redo,
}

#[derive(Clone, Copy)]
enum FormatAction {
    Bold,
    Italic,
}

fn history_action(key: &str, modifiers: gpui::Modifiers, cx: &App) -> Option<HistoryAction> {
    if modifiers.alt || modifiers.function || !modifiers.secondary(cx) {
        return None;
    }
    match key {
        "z" if modifiers.shift => Some(HistoryAction::Redo),
        "z" => Some(HistoryAction::Undo),
        "y" if !modifiers.shift => Some(HistoryAction::Redo),
        _ => None,
    }
}

fn format_action(key: &str, modifiers: gpui::Modifiers, cx: &App) -> Option<FormatAction> {
    if modifiers.alt || modifiers.function || modifiers.shift || !modifiers.secondary(cx) {
        return None;
    }
    match key {
        "b" => Some(FormatAction::Bold),
        "i" => Some(FormatAction::Italic),
        _ => None,
    }
}

fn apply_format_action(
    draft: &mut MarkdownDraft,
    action: FormatAction,
) -> Result<bool, DraftError> {
    let (prefix, suffix) = match action {
        FormatAction::Bold => ("**", "**"),
        FormatAction::Italic => ("_", "_"),
    };
    let selection = draft.selection_utf16();
    let selected_bytes = draft.utf16_range_to_bytes(selection.clone())?;
    let replacement_len = prefix
        .len()
        .checked_add(selected_bytes.len())
        .and_then(|length| length.checked_add(suffix.len()))
        .ok_or(DraftError::ExceedsLimit)?;
    check_preview_edit_size_for_len(draft, selection, replacement_len)?;
    draft.surround_selection(prefix, suffix)
}

struct OfflineShell {
    draft: MarkdownDraft,
    focus_handle: FocusHandle,
    preview_layout: TextLayout,
    preview_scroll_handle: ScrollHandle,
    selection_drag_anchor_utf16: Option<usize>,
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

fn delete_native_text(draft: &mut MarkdownDraft, backward: bool) -> Result<(), DraftError> {
    let text_length = draft.as_markdown().encode_utf16().count();
    let (editable_range, _) =
        draft.text_for_utf16_range(0..text_length, MAX_NATIVE_TEXT_QUERY_BYTES)?;
    let deletion_range = draft.grapheme_deletion_range_utf16(backward);
    if deletion_range.is_empty() || deletion_range.end > editable_range.end {
        return Ok(());
    }
    draft.replace_utf16_range(deletion_range, "")
}

fn apply_delete_key(draft: &mut MarkdownDraft, key: &str) -> Result<bool, DraftError> {
    let backward = match key {
        "backspace" => true,
        "delete" => false,
        _ => return Ok(false),
    };
    delete_native_text(draft, backward)?;
    Ok(true)
}

fn apply_enter_key(draft: &mut MarkdownDraft, key: &str) -> Result<(bool, bool), DraftError> {
    if key != "enter" || draft.marked_range_utf16().is_some() {
        return Ok((false, false));
    }

    let text_length = draft.as_markdown().encode_utf16().count();
    let (editable_range, _) =
        draft.text_for_utf16_range(0..text_length, MAX_NATIVE_TEXT_QUERY_BYTES)?;
    let selection = draft.selection_utf16();
    let mut text_changed = false;
    if selection.end <= editable_range.end
        && check_preview_edit_size(draft, selection.clone(), "\n").is_ok()
    {
        let selected_bytes = draft.utf16_range_to_bytes(selection.clone())?;
        text_changed = &draft.as_markdown()[selected_bytes] != "\n";
        draft.replace_utf16_range(selection, "\n")?;
    }
    Ok((true, text_changed))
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
    check_preview_edit_size_for_len(draft, range, replacement.len())
}

fn check_preview_edit_size_for_len(
    draft: &MarkdownDraft,
    range: Range<usize>,
    replacement_len: usize,
) -> Result<(), DraftError> {
    let replaced = draft.utf16_range_to_bytes(range)?;
    let final_bytes = draft
        .len_bytes()
        .checked_sub(replaced.len())
        .and_then(|remaining| remaining.checked_add(replacement_len))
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
        let position = layout.position_for_index(range.start)?;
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
            let row_start_x = paragraph.unwrapped_layout.x_for_index(row_start);
            let start = gpui::point(
                row_origin.x
                    + paragraph
                        .unwrapped_layout
                        .x_for_index(selected_start - paragraph_start)
                    - row_start_x,
                row_origin.y,
            );
            let end = gpui::point(
                row_origin.x
                    + paragraph
                        .unwrapped_layout
                        .x_for_index(selected_end - paragraph_start)
                    - row_start_x,
                row_origin.y,
            );
            fragments.push(line_fragment_bounds(start, end, line_height));
        }

        let has_newline = paragraph_end < text.len();
        if has_newline && range.start <= paragraph_end && range.end > paragraph_end {
            let row_index = row_starts.len().saturating_sub(2);
            let row_start = *row_starts.get(row_index).unwrap_or(&0);
            let x = layout.bounds().origin.x
                + paragraph.unwrapped_layout.x_for_index(paragraph.len())
                - paragraph.unwrapped_layout.x_for_index(row_start);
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
    // GPUI treats a wrapped line's bottom edge as belonging to the previous row,
    // and shaped glyph positions can land just before a byte boundary. Bias hit
    // testing by one pixel so caret positions round-trip across rows and glyphs.
    let point = gpui::point(point.x + px(1.), point.y + px(1.));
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
                if text.contains('\n') {
                    let selection = self.draft.selection_utf16();
                    println!(
                        "HOLONOMY_NATIVE_NEWLINE source={:?} selection={}..{}",
                        self.draft.as_markdown(),
                        selection.start,
                        selection.end
                    );
                }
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
        let bounds = self.preview_bounds_for_range(range_utf16.clone());
        if std::env::var_os("HOLONOMY_NATIVE_XIM_SMOKE").is_some() {
            if let Some(bounds) = bounds.as_ref() {
                println!(
                    "HOLONOMY_NATIVE_IME_BOUNDS range={}..{} x={} y={} width={} height={}",
                    range_utf16.start,
                    range_utf16.end,
                    u32::from(bounds.origin.x),
                    u32::from(bounds.origin.y),
                    u32::from(bounds.size.width),
                    u32::from(bounds.size.height)
                );
            }
        }
        bounds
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
        let preview_scroll_handle = self.preview_scroll_handle.clone();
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
                preview_scroll_handle,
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

fn formatting_action_button(
    id: &'static str,
    label: &'static str,
    accessible_name: &'static str,
    shortcuts: &'static str,
    action: FormatAction,
    view: Entity<OfflineShell>,
    focus_handle: FocusHandle,
) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(accessible_name)
        .aria_keyshortcuts(shortcuts)
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            let changed = view.update(cx, |shell, cx| {
                match apply_format_action(&mut shell.draft, action) {
                    Ok(changed) => {
                        if changed {
                            cx.notify();
                        }
                        changed
                    }
                    Err(error) => {
                        eprintln!("Failed to apply Markdown formatting: {error:?}");
                        false
                    }
                }
            });
            window.focus(&focus_handle, cx);
            if changed {
                window.notify_text_input_changed(&focus_handle);
                window.notify_text_selection_changed(&focus_handle);
            }
        })
        .px_3()
        .py_1()
        .bg(rgb(SURFACE_HIGHLIGHT))
        .border_1()
        .border_color(rgb(LINE))
        .text_color(rgb(TEXT))
        .font_weight(FontWeight(700.))
        .child(label)
}

fn formatting_toolbar(view: Entity<OfflineShell>, focus_handle: FocusHandle) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .child(formatting_action_button(
            "markdown-bold-action",
            "B",
            "Bold Markdown source",
            "Control+B Meta+B",
            FormatAction::Bold,
            view.clone(),
            focus_handle.clone(),
        ))
        .child(div().w(px(6.)))
        .child(formatting_action_button(
            "markdown-italic-action",
            "I",
            "Italic Markdown source",
            "Control+I Meta+I",
            FormatAction::Italic,
            view,
            focus_handle,
        ))
        .child(div().w(px(10.)))
        .child(
            div()
                .text_color(rgb(MUTED))
                .text_size(px(11.))
                .child("Wrap selected source as Markdown"),
        )
}

fn workspace(
    view: Entity<OfflineShell>,
    focus_handle: FocusHandle,
    preview_scroll_handle: ScrollHandle,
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
                .child(formatting_toolbar(view.clone(), focus_handle.clone()))
                .child(div().h(px(8.)))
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
                                let key = stroke.key.as_str();
                                if let Some(action) = history_action(key, modifiers, cx) {
                                    let text_changed = keyboard_view.update(cx, |shell, cx| {
                                        let changed = match action {
                                            HistoryAction::Undo => shell.draft.undo(),
                                            HistoryAction::Redo => shell.draft.redo(),
                                        };
                                        if changed {
                                            cx.notify();
                                        }
                                        changed
                                    });
                                    if text_changed {
                                        window.notify_text_input_changed(&keyboard_focus);
                                        window.notify_text_selection_changed(&keyboard_focus);
                                    }
                                    cx.stop_propagation();
                                    return;
                                }
                                if let Some(action) = format_action(key, modifiers, cx) {
                                    let text_changed = keyboard_view.update(cx, |shell, cx| {
                                        match apply_format_action(&mut shell.draft, action) {
                                            Ok(changed) => {
                                                if changed {
                                                    cx.notify();
                                                }
                                                changed
                                            }
                                            Err(error) => {
                                                eprintln!(
                                                    "Failed to apply Markdown formatting: {error:?}"
                                                );
                                                false
                                            }
                                        }
                                    });
                                    if text_changed {
                                        window.notify_text_input_changed(&keyboard_focus);
                                        window.notify_text_selection_changed(&keyboard_focus);
                                    }
                                    cx.stop_propagation();
                                    return;
                                }
                                if modifiers.control
                                    || modifiers.alt
                                    || modifiers.platform
                                    || modifiers.function
                                {
                                    return;
                                }
                                let (handled, text_changed) = keyboard_view.update(cx, |shell, cx| {
                                    let previous_length = shell.draft.len_bytes();
                                    let mut text_changed = false;
                                    let mut handled = apply_navigation_key(
                                        &mut shell.draft,
                                        key,
                                        modifiers.shift,
                                    );
                                    if !handled {
                                        handled = apply_delete_key(&mut shell.draft, key)
                                            .unwrap_or_else(|error| {
                                                eprintln!(
                                                    "Failed to apply native text deletion: {error:?}"
                                                );
                                                false
                                            });
                                        text_changed = shell.draft.len_bytes() != previous_length;
                                    }
                                    if !handled {
                                        match apply_enter_key(&mut shell.draft, key) {
                                            Ok((enter_handled, enter_changed)) => {
                                                handled = enter_handled;
                                                text_changed = enter_changed;
                                            }
                                            Err(error) => {
                                                eprintln!(
                                                    "Failed to insert native newline: {error:?}"
                                                );
                                                handled = true;
                                            }
                                        }
                                    }
                                    if handled {
                                        cx.notify();
                                    }
                                    (handled, text_changed)
                                });
                                if handled {
                                    if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some() {
                                        let shell = keyboard_view.read(cx);
                                        let selection = shell.draft.selection_utf16();
                                        let reversed = shell.draft.selection_reversed();
                                        let bounds = shell
                                            .preview_selection_bounds_for_range(selection.clone());
                                        let head = shell.draft.selection_head_utf16();
                                        let (head_x, head_y) = shell
                                            .preview_bounds_for_range(head..head)
                                            .map(|bounds| {
                                                (
                                                    u32::from(bounds.origin.x + px(1.)),
                                                    u32::from(bounds.origin.y + px(1.)),
                                                )
                                            })
                                            .unwrap_or((0, 0));
                                        println!(
                                            "HOLONOMY_NATIVE_SELECTION={}..{} reversed={} bounds={} head_x={} head_y={}",
                                            selection.start,
                                            selection.end,
                                            reversed,
                                            bounds.len(),
                                            head_x,
                                            head_y
                                        );
                                    }
                                    if text_changed
                                        && key == "enter"
                                        && std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE")
                                            .is_some()
                                    {
                                        let shell = keyboard_view.read(cx);
                                        let selection = shell.draft.selection_utf16();
                                        println!(
                                            "HOLONOMY_NATIVE_NEWLINE source={:?} selection={}..{}",
                                            shell.draft.as_markdown(),
                                            selection.start,
                                            selection.end
                                        );
                                    }
                                    if text_changed {
                                        window.notify_text_input_changed(&keyboard_focus);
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
                                    match shell.draft.set_selection_utf16(caret..caret) {
                                        Ok(()) => {
                                            shell.selection_drag_anchor_utf16 = Some(caret);
                                            cx.notify();
                                        }
                                        Err(error) => {
                                            eprintln!(
                                                "Failed to place mouse selection caret: {error:?}"
                                            );
                                        }
                                    }
                                });
                                window.request_virtual_keyboard();
                                window.notify_text_selection_changed(&focus_handle);
                            }
                        })
                        .w_full()
                        .min_h(px(220.))
                        .max_h(px(360.))
                        .p_4()
                        .bg(rgb(SURFACE))
                        .border_1()
                        .border_color(rgb(LINE))
                        .text_size(px(14.))
                        .text_color(rgb(TEXT))
                        .child(
                            div()
                                .id("markdown-source-preview-scroll")
                                .w_full()
                                .min_h(px(188.))
                                .max_h(px(328.))
                                .overflow_y_scroll()
                                .track_scroll(&preview_scroll_handle)
                                .child(rendered_source),
                        )
                        .child(div().absolute().inset_0().child(canvas(
                            |_, _, _| {},
                            move |bounds, _, window, cx| {
                                window.handle_input(
                                    &focus_handle,
                                    ElementInputHandler::new(bounds, view.clone()),
                                    cx,
                                );

                                let drag_view = view.clone();
                                let drag_focus = focus_handle.clone();
                                window.on_mouse_event(
                                    move |event: &MouseMoveEvent, phase, window, cx| {
                                        if phase != DispatchPhase::Bubble || !event.dragging() {
                                            return;
                                        }
                                        let Some(head) = drag_view
                                            .read(cx)
                                            .preview_index_for_point(event.position)
                                        else {
                                            return;
                                        };
                                        let changed = drag_view.update(cx, |shell, cx| {
                                            let Some(anchor) = shell.selection_drag_anchor_utf16
                                            else {
                                                return false;
                                            };
                                            let range = anchor.min(head)..anchor.max(head);
                                            let reversed = head < anchor;
                                            if shell.draft.selection_utf16() == range
                                                && shell.draft.selection_reversed() == reversed
                                            {
                                                return false;
                                            }
                                            match shell
                                                .draft
                                                .set_selection_utf16_oriented(range, reversed)
                                            {
                                                Ok(()) => {
                                                    cx.notify();
                                                    true
                                                }
                                                Err(error) => {
                                                    eprintln!(
                                                        "Failed to update mouse text selection: {error:?}"
                                                    );
                                                    false
                                                }
                                            }
                                        });
                                        if changed {
                                            window.notify_text_selection_changed(&drag_focus);
                                            if std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE")
                                                .is_some()
                                            {
                                                let shell = drag_view.read(cx);
                                                let selection = shell.draft.selection_utf16();
                                                let reversed = shell.draft.selection_reversed();
                                                let bounds = shell
                                                    .preview_selection_bounds_for_range(
                                                        selection.clone(),
                                                    );
                                                println!(
                                                    "HOLONOMY_NATIVE_POINTER_SELECTION={}..{} reversed={} bounds={}",
                                                    selection.start,
                                                    selection.end,
                                                    reversed,
                                                    bounds.len()
                                                );
                                            }
                                        }
                                    },
                                );

                                let drag_view = view.clone();
                                window.on_mouse_event(
                                    move |event: &MouseUpEvent, phase, _, cx| {
                                        if phase == DispatchPhase::Bubble
                                            && event.button == MouseButton::Left
                                        {
                                            drag_view.update(cx, |shell, _| {
                                                shell.selection_drag_anchor_utf16 = None;
                                            });
                                        }
                                    },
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
    use gpui::{TestAppContext, point, size};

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
    fn default_sample_is_valid_multiline_markdown_source() {
        let draft = MarkdownDraft::from_markdown(SAMPLE_MARKDOWN_DRAFT).unwrap();
        assert_eq!(
            draft.as_markdown(),
            "# Your notes\n\nClick here and start typing in Markdown."
        );
        assert_eq!(SAMPLE_MARKDOWN_DRAFT.lines().count(), 3);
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
    fn bounded_source_preview_scrolls_and_hit_testing_tracks_scrolled_text() {
        let mut app = TestAppContext::single();
        let source = "line\n".repeat(1000);
        let (view, cx) = app.add_window_view(move |_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown(&source).unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            selection_drag_anchor_utf16: None,
        });
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.run_until_parked();

        let (scroll_handle, scroll_bounds) = cx.update(|_, app| {
            let shell = view.read(app);
            (
                shell.preview_scroll_handle.clone(),
                shell.preview_scroll_handle.bounds(),
            )
        });
        assert!(
            scroll_handle.max_offset().y > px(0.),
            "a 4 KiB preview with many lines must have a scrollable viewport"
        );

        let scroll_point = point(
            scroll_bounds.origin.x + px(20.),
            scroll_bounds.origin.y + px(20.),
        );
        cx.simulate_event(gpui::ScrollEvent {
            position: scroll_point,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-160.))),
            modifiers: gpui::Modifiers::none(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        assert!(scroll_handle.offset().y < px(0.));

        let click_point = cx.update(|_, app| {
            view.read(app)
                .preview_layout
                .position_for_index(102)
                .expect("the scrolled source index must be laid out")
        });
        let viewport = scroll_handle.bounds();
        assert!(click_point.y >= viewport.top() && click_point.y <= viewport.bottom());
        assert_eq!(
            cx.update(|_, app| view.read(app).preview_index_for_point(click_point)),
            Some(102),
            "point-to-index mapping must include the current scroll offset"
        );

        cx.simulate_mouse_down(click_point, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_up(click_point, MouseButton::Left, gpui::Modifiers::none());
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.selection_utf16()),
            102..102,
            "clicking scrolled source must place the native UTF-16 caret"
        );
    }

    #[test]
    fn accessibility_tree_updates_value_focus_and_reversed_text_selection() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂é").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            selection_drag_anchor_utf16: None,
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
            preview_scroll_handle: ScrollHandle::new(),
            selection_drag_anchor_utf16: None,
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
    }

    #[test]
    fn mouse_drag_selects_text_and_updates_accessibility_orientation() {
        let mut app = TestAppContext::single();
        let text = "A🙂e\u{301}Z";
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown(text).unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            selection_drag_anchor_utf16: None,
        });
        assert!(cx.simulate_accessibility_activation().is_some());

        let (after_a, after_e_combining) = cx.update(|_, app| {
            let layout = &view.read(app).preview_layout;
            (
                layout.position_for_index("A".len()).unwrap(),
                layout.position_for_index("A🙂e\u{301}".len()).unwrap(),
            )
        });
        cx.simulate_mouse_down(after_a, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(
            after_e_combining,
            Some(MouseButton::Left),
            gpui::Modifiers::none(),
        );
        let (selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.selection_utf16(), draft.selection_reversed())
        });
        assert_eq!(selection, 1..5);
        assert!(!reversed);
        let forward_update = cx
            .accessibility_tree_update()
            .expect("drag selection must update the accessibility tree");
        let forward_selection = forward_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.text_selection())
            .expect("TextInput must expose the forward mouse selection");
        assert_eq!(forward_selection.anchor.character_index, 1);
        assert_eq!(forward_selection.focus.character_index, 4);

        cx.simulate_mouse_up(
            after_e_combining,
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        cx.simulate_mouse_down(
            after_e_combining,
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        cx.simulate_mouse_move(after_a, Some(MouseButton::Left), gpui::Modifiers::none());
        let (selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.selection_utf16(), draft.selection_reversed())
        });
        assert_eq!(selection, 1..5);
        assert!(reversed);
        let reverse_update = cx
            .accessibility_tree_update()
            .expect("reverse drag must update accessibility selection orientation");
        let reverse_selection = reverse_update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.text_selection())
            .expect("TextInput must expose the reversed mouse selection");
        assert_eq!(reverse_selection.anchor.character_index, 4);
        assert_eq!(reverse_selection.focus.character_index, 1);

        cx.simulate_mouse_up(after_a, MouseButton::Left, gpui::Modifiers::none());
        cx.simulate_mouse_move(
            after_e_combining,
            Some(MouseButton::Left),
            gpui::Modifiers::none(),
        );
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.selection_utf16()),
            1..5,
            "a mouse-up ends the drag anchor"
        );
    }

    #[test]
    fn enter_inserts_newlines_and_replaces_the_current_selection() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂Z").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            selection_drag_anchor_utf16: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(3..3).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        let (source, selection, marked) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.as_markdown().to_owned(),
                draft.selection_utf16(),
                draft.marked_range_utf16(),
            )
        });
        assert_eq!(source, "A🙂\nZ");
        assert_eq!(selection, 4..4, "the caret follows the inserted LF");
        assert_eq!(marked, None, "a plain Enter is not IME preedit");
        let update = cx
            .accessibility_tree_update()
            .expect("Enter must update the editor accessibility value");
        let input_value = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.value());
        assert_eq!(input_value, Some("A🙂\nZ"));

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.as_markdown().to_owned(), draft.selection_utf16())
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 3..3, "undo restores the pre-Enter caret");
        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.as_markdown().to_owned()),
            "A🙂\nZ",
            "redo restores the plain Enter edit"
        );

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft = MarkdownDraft::from_markdown("A🙂Z").unwrap();
                shell
                    .draft
                    .set_selection_utf16_oriented(1..3, true)
                    .unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.as_markdown().to_owned(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A\nZ", "Enter replaces the selected emoji");
        assert_eq!(selection, 2..2);
        assert!(!reversed);

        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft = MarkdownDraft::from_markdown("AZ").unwrap();
                shell.draft.set_selection_utf16(1..2).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.as_markdown().to_owned(), draft.selection_utf16())
        });
        assert_eq!(source, "A\n", "Enter updates a same-byte-length selection");
        assert_eq!(selection, 2..2);
        let update = cx
            .accessibility_tree_update()
            .expect("same-length text replacement must update accessibility");
        let input_value = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.value());
        assert_eq!(input_value, Some("A\n"));
    }

    #[test]
    fn dispatched_undo_redo_keys_restore_selection_and_accessibility() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂Z").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            selection_drag_anchor_utf16: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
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

        cx.simulate_input("q");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.as_markdown().to_owned()),
            "AqZ"
        );

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.as_markdown().to_owned(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 1..3);
        assert!(reversed);
        let update = cx
            .accessibility_tree_update()
            .expect("undo must update accessibility value and selection");
        let text_input = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("focused editor should remain a TextInput");
        assert_eq!(text_input.value(), Some("A🙂Z"));
        let selection = text_input
            .text_selection()
            .expect("undo must restore the reversed accessible selection");
        assert_eq!(selection.anchor.character_index, 2);
        assert_eq!(selection.focus.character_index, 1);

        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.as_markdown().to_owned()),
            "AqZ",
            "Ctrl-Shift-Z redoes the edit"
        );

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        cx.simulate_input("r");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.as_markdown().to_owned()),
            "ArZ"
        );
        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.as_markdown().to_owned()),
            "ArZ",
            "a fresh edit invalidates the redo branch"
        );

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-y");
        cx.run_until_parked();
        assert_eq!(
            cx.update(|_, app| view.read(app).draft.as_markdown().to_owned()),
            "ArZ",
            "Ctrl-Y is also accepted as redo"
        );
    }

    #[test]
    fn dispatched_markdown_format_shortcuts_update_selection_and_history() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown("A🙂Z").unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            selection_drag_anchor_utf16: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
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

        cx.simulate_keystrokes("ctrl-b");
        cx.run_until_parked();
        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.as_markdown().to_owned(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A**🙂**Z");
        assert_eq!(selection, 3..5);
        assert!(reversed);
        let update = cx
            .accessibility_tree_update()
            .expect("bold shortcut must update the accessible source");
        let text_input = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .map(|(_, node)| node)
            .expect("formatted source remains a TextInput");
        assert_eq!(text_input.value(), Some("A**🙂**Z"));
        let accessible_selection = text_input
            .text_selection()
            .expect("formatting keeps the reversed selection accessible");
        assert_eq!(accessible_selection.anchor.character_index, 4);
        assert_eq!(accessible_selection.focus.character_index, 3);

        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.as_markdown().to_owned(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 1..3);
        assert!(reversed);

        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(0..1).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-i");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.as_markdown().to_owned(), draft.selection_utf16())
        });
        assert_eq!(source, "_A_**🙂**Z");
        assert_eq!(selection, 1..2);
    }

    #[test]
    fn dispatched_deletion_keys_edit_graphemes_and_update_accessibility() {
        let mut app = TestAppContext::single();
        let text = "A🙂e\u{301}Z";
        let (view, cx) = app.add_window_view(|_, cx| OfflineShell {
            draft: MarkdownDraft::from_markdown(text).unwrap(),
            focus_handle: cx.focus_handle(),
            preview_layout: TextLayout::default(),
            preview_scroll_handle: ScrollHandle::new(),
            selection_drag_anchor_utf16: None,
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));
        assert!(cx.simulate_accessibility_activation().is_some());
        cx.update(|_, app| {
            view.update(app, |shell, cx| {
                shell.draft.set_selection_utf16(5..5).unwrap();
                cx.notify();
            });
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        let (source, selection) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (draft.as_markdown().to_owned(), draft.selection_utf16())
        });
        assert_eq!(source, "A🙂Z");
        assert_eq!(selection, 3..3);
        let update = cx
            .accessibility_tree_update()
            .expect("Backspace must emit an updated accessibility tree");
        let input_value = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput)
            .and_then(|(_, node)| node.value());
        assert_eq!(input_value, Some("A🙂Z"));

        cx.simulate_keystrokes("delete");
        cx.run_until_parked();
        let source = cx.update(|_, app| view.read(app).draft.as_markdown().to_owned());
        assert_eq!(source, "A🙂");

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
        cx.simulate_keystrokes("delete");
        cx.run_until_parked();
        let (source, selection, reversed) = cx.update(|_, app| {
            let draft = &view.read(app).draft;
            (
                draft.as_markdown().to_owned(),
                draft.selection_utf16(),
                draft.selection_reversed(),
            )
        });
        assert_eq!(source, "A");
        assert_eq!(selection, 1..1);
        assert!(!reversed);
    }

    #[test]
    fn markdown_formatting_respects_the_rendered_preview_edit_limit() {
        let visible = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES);
        let mut draft = MarkdownDraft::from_markdown(&visible).unwrap();
        draft
            .set_selection_utf16(MAX_NATIVE_TEXT_QUERY_BYTES - 1..MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        assert_eq!(
            apply_format_action(&mut draft, FormatAction::Bold),
            Err(DraftError::ExceedsLimit)
        );
        assert_eq!(draft.as_markdown(), visible);
        assert_eq!(
            draft.selection_utf16(),
            MAX_NATIVE_TEXT_QUERY_BYTES - 1..MAX_NATIVE_TEXT_QUERY_BYTES
        );
        assert!(!draft.can_undo());

        let source = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 4);
        let mut draft = MarkdownDraft::from_markdown(&source).unwrap();
        let selection = MAX_NATIVE_TEXT_QUERY_BYTES - 5..MAX_NATIVE_TEXT_QUERY_BYTES - 4;
        draft.set_selection_utf16(selection.clone()).unwrap();
        assert_eq!(
            apply_format_action(&mut draft, FormatAction::Bold),
            Ok(true)
        );
        assert_eq!(draft.len_bytes(), MAX_NATIVE_TEXT_QUERY_BYTES);
        assert_eq!(
            draft.selection_utf16(),
            MAX_NATIVE_TEXT_QUERY_BYTES - 3..MAX_NATIVE_TEXT_QUERY_BYTES - 2
        );
        assert!(draft.undo());
        assert_eq!(draft.as_markdown(), source);
        assert_eq!(draft.selection_utf16(), selection);
    }

    #[test]
    fn enter_does_not_cross_or_extend_the_rendered_preview_edge() {
        let visible = "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES);
        let mut draft = MarkdownDraft::from_markdown(&visible).unwrap();
        draft
            .set_selection_utf16(MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        assert_eq!(apply_enter_key(&mut draft, "enter").unwrap(), (true, false));
        assert_eq!(draft.as_markdown(), visible);
        assert!(
            !draft.can_undo(),
            "rejected boundary input creates no history"
        );
        assert_eq!(
            draft.selection_utf16(),
            MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES
        );

        let hidden = format!("{visible}Z");
        let mut draft = MarkdownDraft::from_markdown(&hidden).unwrap();
        draft
            .set_selection_utf16(hidden.len()..hidden.len())
            .unwrap();
        assert_eq!(apply_enter_key(&mut draft, "enter").unwrap(), (true, false));
        assert_eq!(draft.as_markdown(), hidden);
        assert!(!draft.can_undo(), "hidden suffix remains outside history");
        assert_eq!(draft.selection_utf16(), hidden.len()..hidden.len());
    }

    #[test]
    fn native_deletion_never_crosses_the_rendered_preview_edge() {
        let hidden = format!("{}Z", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES));
        let mut draft = MarkdownDraft::from_markdown(&hidden).unwrap();
        draft
            .set_selection_utf16(MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        assert!(delete_native_text(&mut draft, false).is_ok());
        assert_eq!(draft.as_markdown(), hidden);
        assert!(
            !draft.can_undo(),
            "hidden text at the preview edge is not editable"
        );

        let split_cluster = format!("{}e\u{301}Z", "x".repeat(MAX_NATIVE_TEXT_QUERY_BYTES - 1));
        let mut draft = MarkdownDraft::from_markdown(&split_cluster).unwrap();
        draft
            .set_selection_utf16(MAX_NATIVE_TEXT_QUERY_BYTES..MAX_NATIVE_TEXT_QUERY_BYTES)
            .unwrap();
        assert!(delete_native_text(&mut draft, true).is_ok());
        assert_eq!(draft.as_markdown(), split_cluster);
        assert!(
            !draft.can_undo(),
            "a grapheme crossing the preview edge is not editable"
        );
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
        draft.unmark_text();
        assert!(draft.undo());
        assert_eq!(draft.as_markdown(), "AéZ");
        assert_eq!(draft.marked_range_utf16(), None);
        assert!(draft.undo());
        assert_eq!(draft.as_markdown(), "A🙂Z");
        assert!(
            !draft.undo(),
            "the replacement and composition are distinct groups"
        );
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

        assert!(draft.undo());
        assert_eq!(draft.as_markdown(), "A🙂Z");
        assert_eq!(draft.marked_range_utf16(), None);
        assert_eq!(draft.selection_utf16(), 4..4);
        assert!(!draft.undo(), "all IME updates form one edit group");
        assert!(draft.redo());
        assert_eq!(draft.as_markdown(), "A🙂Z仮名");
        assert_eq!(draft.marked_range_utf16(), None);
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
    if let Err(error) = network_boundary::require_isolated_network() {
        eprintln!(
            "FAIL: refusing to start the Holonomy shell without runtime network denial: {error}. Launch it through scripts/run_in_network_namespace.sh."
        );
        std::process::exit(1);
    }

    let platform = gpui_linux::current_platform(false);
    Application::with_platform(platform).run(|cx: &mut App| {
        let native_input_smoke = std::env::var_os("HOLONOMY_NATIVE_INPUT_SMOKE").is_some();
        let window = cx
            .open_window(WindowOptions::default(), |_, cx| {
                cx.new(|cx| {
                    let source = if native_input_smoke {
                        "A🙂e\u{301}Z"
                    } else {
                        SAMPLE_MARKDOWN_DRAFT
                    };
                    let mut draft = MarkdownDraft::from_markdown(source)
                        .expect("sample draft is below the fixed byte limit");
                    if native_input_smoke {
                        draft
                            .set_selection_utf16(6..6)
                            .expect("native smoke caret is within the sample text");
                    }
                    OfflineShell {
                        draft,
                        focus_handle: cx.focus_handle(),
                        preview_layout: TextLayout::default(),
                        preview_scroll_handle: ScrollHandle::new(),
                        selection_drag_anchor_utf16: None,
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
