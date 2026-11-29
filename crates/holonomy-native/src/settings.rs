//! In-app settings page. Grouped row/card layout adapted from Quiet MD (MIT),
//! 668f2011fa3d1d5626ed523bbcf68daae055a007; no storage/updater/network code copied.
use super::{button, chrome, design, NativeHome};
use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, Context, Window};

const CATEGORIES: [&str; 6] = [
    "General",
    "Appearance",
    "Shortcuts",
    "Documents",
    "Privacy",
    "About",
];

fn row(
    title: &str,
    description: &str,
    control: impl IntoElement,
    palette: design::Palette,
) -> gpui::Div {
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().line_height(px(18.)).child(title.to_string()));
    if !description.is_empty() {
        text = text.child(
            div()
                .text_size(px(13.))
                .line_height(px(19.5))
                .text_color(rgb(palette.muted))
                .child(gpui::StyledText::new(description.to_string())),
        );
    }
    div()
        .w_full()
        .min_w_0()
        .px_4()
        .py(px(14.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(14.))
        .child(text)
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .child(control),
        )
}

fn group(title: &str, rows: Vec<gpui::Div>, palette: design::Palette) -> gpui::Div {
    let mut card = design::components::card(palette)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col();
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(
                div()
                    .h(px(1.))
                    .w_full()
                    .flex_shrink_0()
                    .bg(rgb(palette.border)),
            );
        }
        card = card.child(row);
    }
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(10.))
        .mb(px(28.))
        .child(
            div()
                .px_1()
                .text_size(px(13.))
                .line_height(px(18.))
                .child(title.to_string()),
        )
        .child(card)
}

fn toggle(id: &'static str, on: bool, dark: bool) -> gpui::Stateful<gpui::Div> {
    button(id, "")
        .px_0()
        .w(px(36.))
        .child(super::motion::Switch { id, on, dark })
}

fn segment(
    id: &'static str,
    label: &'static str,
    selected: bool,
    palette: design::Palette,
) -> gpui::Stateful<gpui::Div> {
    button(id, label)
        .border_1()
        .border_color(if selected {
            rgba((palette.border << 8) | 255)
        } else {
            rgba(0)
        })
        .bg(rgb(if selected {
            palette.selected
        } else {
            palette.card
        }))
        .text_color(rgb(if selected { palette.ink } else { palette.muted }))
}

pub fn render(
    owner: &mut NativeHome,
    window: &mut Window,
    cx: &mut Context<NativeHome>,
) -> AnyElement {
    let palette = design::Palette::new(owner.dark);
    let page = owner.settings_page.unwrap_or(0).min(CATEGORIES.len() - 1);
    let compact = f32::from(window.viewport_size().width) < 640.;
    let mut rail = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(12.))
        .w(px(196.))
        .h_full()
        .flex_shrink_0()
        .bg(rgb(palette.rail))
        .child(
            button("settings-back", "")
                .h(px(40.))
                .justify_end()
                .child(chrome::icon(13, palette.ink))
                .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
        )
        .child(
            div()
                .h(px(30.))
                .px_1()
                .flex()
                .items_center()
                .child("Settings"),
        );
    for (index, label) in CATEGORIES.iter().enumerate() {
        rail = rail.child(
            div()
                .id(("settings-category", index))
                .cursor_pointer()
                .h(px(30.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(9.))
                .hover(|style| style.bg(rgba(0x88888818)))
                .bg(rgb(if page == index {
                    palette.selected
                } else {
                    palette.rail
                }))
                .child(chrome::icon(7 + index as u8, palette.ink))
                .child(*label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings_page = Some(index);
                    this.shortcut_capture = None;
                    cx.notify();
                })),
        );
    }
    if compact {
        rail = rail.w_full().h_auto().flex_row().flex_wrap();
    }
    // Definite width is important: auto margins plus percentage descendants can
    // otherwise resolve against intrinsic text widths instead of the page column.
    let available = f32::from(window.viewport_size().width) - if compact { 0. } else { 196. } - 64.;
    let column_width = available.clamp(0., if page == 2 { 760. } else { 640. });
    let mut column = div()
        .w(px(column_width))
        .min_w_0()
        .flex_shrink_0()
        .mx_auto()
        .flex()
        .flex_col()
        .child(
            div()
                .px_1()
                .text_size(px(22.))
                .line_height(px(28.))
                .mb(px(28.))
                .child(CATEGORIES[page]),
        );
    if let Some(error) = &owner.save_failure {
        column = column.child(group(
            "Save failed — document retained",
            vec![row(
                "Changes are not confirmed durable",
                error,
                button("settings-save-back", "Return to document")
                    .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                palette,
            )],
            palette,
        ));
    }
    match page {
        0 => {
            column = column.child(group("Basics", vec![
                row("Interface language", "English is currently supported.", div().child("English"), palette),
                row("On launch", "Documents supplied on the command line always require unlock.", div().child("Home / locked document"), palette),
                row("Quick new", "Create a new encrypted document with a passphrase.", div().child(format!("{}+{}", if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" }, owner.shortcuts.binding("new").replace("shift+", "Shift+"))), palette),
            ], palette)).child(group("Workspace", vec![
                row("Home layout", "Choose how encrypted document filenames are displayed.",
                    button("general-grid", if owner.home_grid { "Grid" } else { "List" }).on_click(cx.listener(|this, _, _, cx| { this.home_grid = !this.home_grid; cx.notify(); })), palette),
                row("Preferences", "Interface and view preferences are saved when Settings closes. Shortcuts and sidebar resizing save immediately. No document content is stored.", div().child("Local preferences"), palette),
            ], palette));
        }
        1 => {
            column = column.child(group("Appearance", vec![
                row("Appearance", "", div().flex().gap_2()
                    .child(segment("appearance-light", "Light", !owner.dark, palette).on_click(cx.listener(|this, _, _, cx| { this.dark = false; cx.notify(); })))
                    .child(segment("appearance-dark", "Dark", owner.dark, palette).on_click(cx.listener(|this, _, _, cx| { this.dark = true; cx.notify(); }))), palette),
                row("Window background", "Opaque surfaces keep the UI consistent across Linux compositors.", div().child("Opaque"), palette),
            ], palette)).child(group("Interface", vec![
                row("Extended formatting", "Headings, lists, alignment, history, bookmarks and verification.", toggle("settings-toolbar", owner.show_formatting, owner.dark).on_click(cx.listener(|this, _, _, cx| { this.show_formatting = !this.show_formatting; cx.notify(); })), palette),
                row("Workspace sidebar", "Show the document browser beside the writing area.", toggle("settings-sidebar", !owner.sidebar_hidden, owner.dark).on_click(cx.listener(|this, _, _, cx| { this.sidebar_hidden = !this.sidebar_hidden; cx.notify(); })), palette),
                row("Sidebar width", "Drag the sidebar edge to resize, or restore the responsive default.", button("settings-reset-sidebar", "Reset width").on_click(cx.listener(|this, _, _, cx| { this.sidebar_custom_width = None; this.save_preferences(); cx.notify(); })), palette),
            ], palette)).child(group("Document", vec![
                row("Document font and text size", "Use the editor toolbar to change selected text; changes are undoable and saved encrypted.", div().child("Sans / Serif / Mono"), palette),
                row("Display scale", "GPUI uses your desktop's device scale. Text-size controls are not native zoom.", div().child(format!("{:.2}×", window.scale_factor())), palette),
            ], palette)).child(group("Workspace appearance", vec![
                row("Home layout", "Display encrypted document filenames as compact cards or rows.", button("appearance-grid", if owner.home_grid { "Grid" } else { "List" }).on_click(cx.listener(|this, _, _, cx| { this.home_grid = !this.home_grid; this.save_preferences(); cx.notify(); })), palette),
                row("Reset appearance", "Restore light theme, responsive sidebar and the compact toolbar. Document formatting is unchanged.", button("appearance-reset", "Reset").on_click(cx.listener(|this, _, _, cx| { this.dark = false; this.sidebar_hidden = false; this.sidebar_custom_width = None; this.show_formatting = false; this.home_grid = true; this.save_preferences(); cx.notify(); })), palette),
            ], palette));
        }
        2 => {
            let command = if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            };
            column = column.child(div().text_size(px(12.)).child(
                if owner.shortcut_notice.is_empty() {
                    "Click a binding to change it. Escape cancels capture.".to_string()
                } else {
                    owner.shortcut_notice.clone()
                },
            ));
            let rows = super::shortcuts::ACTIONS.iter().map(|(id, label, _)| {
                let action = id.to_string();
                let capturing = owner.shortcut_capture.as_deref() == Some(*id);
                let binding = owner.shortcuts.binding(id).replace("shift+", "Shift+");
                row(label, "", div().id(*id).child(button("shortcut-binding", if capturing { "Press shortcut…".to_string() } else { format!("{command}+{binding}") })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shortcut_capture = Some(action.clone());
                        this.shortcut_notice = "Press Ctrl/Cmd with a letter (optional Shift). Escape cancels.".into();
                        cx.notify();
                    }))), palette)
            }).collect();
            column = column.child(group("App and documents", rows, palette))
                .child(group("Shortcut preferences", vec![
                    row("Reset shortcuts", "Restore every customizable action to its default binding.", button("reset-shortcuts", "Reset all").on_click(cx.listener(|this, _, _, cx| {
                        this.shortcuts = Default::default();
                        this.shortcut_capture = None;
                        this.shortcut_notice = "Default shortcuts restored.".into();
                        this.save_preferences();
                        cx.notify();
                    })), palette),
                    row("Reserved keys", "Clipboard, Select All, Ctrl/Cmd+W, Ctrl/Cmd+Y, navigation, and Ctrl/Cmd+Shift+Escape (emergency wipe) stay fixed. Escape returns from Settings.", div(), palette),
                    row("Status", &owner.shortcut_notice, div(), palette),
                ], palette));
        }
        3 => {
            column = column.child(group("Folders", vec![
                row("Workspace folder", &owner.library.folder.to_string_lossy(), button("settings-refresh", "Refresh").on_click(cx.listener(|this, _, _, cx| { this.library.refresh(); cx.notify(); })), palette),
                row("Show hidden documents", "Names beginning with a dot.", toggle("settings-hidden", !owner.hide_hidden, owner.dark).on_click(cx.listener(|this, _, _, cx| { this.hide_hidden = !this.hide_hidden; cx.notify(); })), palette),
                row("Document order", "Sort the metadata-only library by filename.", button("settings-order", if owner.sort_descending { "Title Z–A" } else { "Title A–Z" }).on_click(cx.listener(|this, _, _, cx| { this.sort_descending = !this.sort_descending; cx.notify(); })), palette),
            ], palette)).child(group("Encrypted storage", vec![
                row("History", "Authenticated witnesses are retained by the encrypted engine. Settings does not prune or rewrite them.", div().child("Append-only"), palette),
                row("Switching documents", "Failed saves and unfinished composition block switching. Locked documents have no content preview.", div().child("Save guarded"), palette),
            ], palette));
        }
        4 => {
            column = column.child(group("Network and privacy", vec![
                row("Web search and remote images", "Selected text and document content are not sent to web services.", div().child("Never fetched"), palette),
                row("Agent connector", "No document-to-agent integration is enabled in this editor.", div().child("Unavailable"), palette),
                row("Automatic update checks", "The editor makes no background update requests. The launcher downloads a source-matched bundle when needed.", div().child("Off"), palette),
                row("Clipboard", "Copy is explicit plaintext egress. Wipe cannot erase copies retained by other applications.", div().child("Explicit only"), palette),
            ], palette));
        }
        _ => {
            column = column
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .py_6()
                        .child(
                            div()
                                .text_size(px(20.))
                                .line_height(px(26.))
                                .child("Holonomy"),
                        )
                        .child(format!(
                            "Version {} · Experimental",
                            env!("CARGO_PKG_VERSION")
                        ))
                        .child(
                            div()
                                .text_color(rgb(palette.muted))
                                .child("Local encrypted documents. Native vector text."),
                        ),
                )
                .child(group(
                    "Project",
                    vec![
                        row(
                            "Project page",
                            "github.com/c4us4l1ty/holonomy",
                            button("about-project", "Open").on_click(|_, _, cx| {
                                cx.open_url("https://github.com/c4us4l1ty/holonomy");
                            }),
                            palette,
                        ),
                        row(
                            "Design attribution",
                            "Quiet MD · MIT. See bundled THIRD-PARTY-NOTICES.txt.",
                            div().child("Open source"),
                            palette,
                        ),
                    ],
                    palette,
                ));
        }
    }
    let content = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .flex()
        .flex_col()
        .child(
            div()
                .h(px(40.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                            window.start_window_move()
                        }),
                )
                .child(chrome::controls(palette.ink, window, cx)),
        )
        .child(
            div()
                .id("settings-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(32.))
                .pb(px(64.))
                .pt(px(4.))
                .child(column),
        );
    let mut root = div()
        .size_full()
        .flex()
        .bg(rgb(palette.page))
        .text_color(rgb(palette.ink))
        .text_size(px(13.))
        .track_focus(&owner.focus)
        .on_key_down(cx.listener(NativeHome::key));
    if compact {
        root = root.flex_col();
    }
    root.child(rail).child(content).into_any_element()
}
