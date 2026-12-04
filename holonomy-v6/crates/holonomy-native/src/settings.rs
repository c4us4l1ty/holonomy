//! In-app settings page. Grouped card/row layout adapted from Quiet MD (MIT).
//! No storage, updater or network code is copied: rows only bind existing local state.
use super::{chrome, design, NativeHome};
use design::components as ui;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, Div, MouseButton, Stateful, Window};

/// How many pages the rail lists. Callers that clamp a page index or step it read this
/// instead of repeating the count, so adding a category cannot leave a keyboard bound behind.
pub fn page_count() -> usize {
    CATEGORIES.len()
}

const CATEGORIES: [(&str, u8); 6] = [
    ("General", chrome::icons::SLIDERS),
    ("Appearance", chrome::icons::PALETTE),
    ("Shortcuts", chrome::icons::KEYBOARD),
    ("Documents", chrome::icons::FOLDER),
    ("Privacy", chrome::icons::SHIELD),
    ("About", chrome::icons::INFO),
];

fn row(title: &str, description: &str, control: impl IntoElement, palette: design::Palette) -> Div {
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_size(px(14.))
                .line_height(px(20.))
                .child(title.to_string()),
        );
    if !description.is_empty() {
        text = text.child(
            div()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(rgb(palette.muted))
                .child(gpui::StyledText::new(description.to_string())),
        );
    }
    div()
        .w_full()
        .min_w_0()
        .px(px(16.))
        .py(px(12.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .child(text)
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(13.))
                .text_color(rgb(palette.muted))
                .child(control),
        )
}

fn group(title: &str, rows: Vec<Div>, palette: design::Palette) -> Div {
    let mut card = ui::card(palette)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col();
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(ui::separator(palette));
        }
        card = card.child(row);
    }
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap_2()
        .mb(px(28.))
        .child(ui::section_label(title.to_string(), palette))
        .child(card)
}

fn toggle(id: &'static str, on: bool, dark: bool) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex()
        .items_center()
        .child(super::motion::Switch { id, on, dark })
}

fn theme_picker(owner: &NativeHome, palette: design::Palette, cx: &mut Context<NativeHome>) -> Div {
    let mut track = ui::segmented(palette);
    for (id, label, dark) in [
        ("appearance-light", "Light", false),
        ("appearance-dark", "Dark", true),
    ] {
        track = track.child(
            ui::segment(id, label, owner.dark == dark, palette).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.dark = dark;
                    this.save_preferences();
                    cx.notify();
                },
            )),
        );
    }
    track
}

pub fn render(
    owner: &mut NativeHome,
    window: &mut Window,
    cx: &mut Context<NativeHome>,
) -> AnyElement {
    let palette = design::Palette::new(owner.dark);
    let page = owner.settings_page.unwrap_or(0).min(CATEGORIES.len() - 1);
    let compact = f32::from(window.viewport_size().width) < 720.;
    let mut rail = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(design::shell::RAIL_PAD))
        .py(px(10.))
        .w(px(208.))
        .h_full()
        .flex_shrink_0()
        .bg(rgb(palette.rail))
        .child(
            div()
                .when(compact, |bar| bar.w_full())
                .h(px(32.))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(chrome::brand(18., owner.dark))
                .child(
                    ui::icon_button("settings-back", 28.)
                        .child(chrome::icon(chrome::icons::ARROW_LEFT, palette.ink))
                        .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                ),
        );
    if !compact {
        rail = rail.child(
            div()
                .pt(px(14.))
                .pb(px(4.))
                .child(ui::section_label("Settings", palette)),
        );
    }
    for (index, (label, icon)) in CATEGORIES.iter().enumerate() {
        rail = rail.child(
            ui::nav_row(
                ("settings-category", index),
                chrome::icon(
                    *icon,
                    if page == index {
                        palette.ink
                    } else {
                        palette.muted
                    },
                ),
                *label,
                page == index,
                palette,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.settings_page = Some(index);
                // Leaving the page that was listening ends the capture out loud: the notice
                // above the list must not keep asking for a chord nobody is collecting.
                if this.shortcut_capture.take().is_some() {
                    this.shortcut_notice = "Capture cancelled.".into();
                }
                cx.notify();
            })),
        );
    }
    if compact {
        rail = rail.w_full().h_auto().flex_row().flex_wrap();
    } else {
        // The version sits in the window footer, where the workspace keeps its
        // status line, instead of floating under the last category.
        rail = rail.child(div().flex_1());
    }
    // Definite width matters: auto margins plus percentage descendants otherwise
    // resolve against intrinsic text widths instead of the page column.
    let available = f32::from(window.viewport_size().width) - if compact { 0. } else { 208. } - 64.;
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
                .flex()
                .flex_col()
                .gap(px(4.))
                .mb(px(24.))
                .child(
                    div()
                        .text_size(px(22.))
                        .line_height(px(28.))
                        .child(CATEGORIES[page].0),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .text_color(rgb(palette.muted))
                        .child(match page {
                            0 => "App-wide behaviour and workspace defaults.",
                            1 => "Theme, density and the writing surface.",
                            2 => "Every action can be rebound; conflicts are refused.",
                            3 => "Where documents live and how they are ordered.",
                            4 => "What leaves this machine, and the one action that erases it.",
                            _ => "Version, licence and design provenance.",
                        }),
                ),
        );
    if let Some(error) = &owner.save_failure {
        column = column.child(group(
            "Save failed — document retained",
            vec![row(
                "Changes are not confirmed durable",
                error,
                ui::outline("settings-save-back", "Return to document", palette)
                    .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                palette,
            )],
            palette,
        ));
    }
    match page {
        0 => {
            column = column
                .child(group(
                    "Basics",
                    vec![
                        row(
                            "Interface language",
                            "English is currently supported.",
                            div().child("English"),
                            palette,
                        ),
                        row(
                            "On launch",
                            "Documents supplied on the command line always require unlock.",
                            div().child("Home / locked document"),
                            palette,
                        ),
                        row(
                            "Quick new",
                            "Create a new encrypted document with a passphrase.",
                            ui::kbd(owner.shortcuts.hint("new"), palette),
                            palette,
                        ),
                    ],
                    palette,
                ))
                .child(group(
                    "Workspace",
                    vec![
                        row(
                            "Home layout",
                            "Choose how encrypted document filenames are displayed.",
                            ui::segmented(palette).h(px(design::CONTROL_HEIGHT_SM)).p(px(2.))
                                .child(
                                    ui::segment(
                                        "general-grid",
                                        "Grid",
                                        owner.home_grid,
                                        palette,
                                    )
                                    .h(px(28.))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.home_grid = true;
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    ui::segment(
                                        "general-list",
                                        "List",
                                        !owner.home_grid,
                                        palette,
                                    )
                                    .h(px(28.))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.home_grid = false;
                                        this.save_preferences();
                                        cx.notify();
                                    })),
                                ),
                            palette,
                        ),
                        row(
                            "Preferences",
                            "Interface and view preferences are saved when Settings closes. Shortcuts and sidebar resizing save immediately. No document content is stored.",
                            div().child("Local preferences"),
                            palette,
                        ),
                    ],
                    palette,
                ));
        }
        1 => {
            column = column
                .child(group(
                    "Appearance",
                    vec![
                        row("Appearance", "", theme_picker(owner, palette, cx), palette),
                        row(
                            "Window background",
                            "Opaque surfaces keep the UI consistent across Linux compositors.",
                            ui::badge("Opaque", palette),
                            palette,
                        ),
                    ],
                    palette,
                ))
                .child(group(
                    "Interface",
                    vec![
                        row(
                            "Extended formatting",
                            "Headings, lists, alignment, history, bookmarks and verification.",
                            toggle("settings-toolbar", owner.show_formatting, owner.dark)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_formatting = !this.show_formatting;
                                    this.save_preferences();
                                    cx.notify();
                                })),
                            palette,
                        ),
                        row(
                            "Workspace sidebar",
                            "Show the document browser beside the writing area.",
                            toggle("settings-sidebar", !owner.sidebar_hidden, owner.dark)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sidebar_hidden = !this.sidebar_hidden;
                                    this.save_preferences();
                                    cx.notify();
                                })),
                            palette,
                        ),
                        row(
                            "Sidebar width",
                            "Drag the sidebar edge to resize, or restore the responsive default.",
                            ui::outline("settings-reset-sidebar", "Reset width", palette)
                                .h(px(design::CONTROL_HEIGHT_SM))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.sidebar_custom_width = None;
                                    this.save_preferences();
                                    cx.notify();
                                })),
                            palette,
                        ),
                    ],
                    palette,
                ))
                .child(group(
                    "Document",
                    vec![
                        row(
                            "Document font and text size",
                            "Use the editor toolbar to change selected text; changes are undoable and saved encrypted.",
                            div().child("Sans / Serif / Mono"),
                            palette,
                        ),
                        row(
                            "Display scale",
                            "GPUI uses your desktop's device scale. Text-size controls are not native zoom.",
                            ui::badge(format!("{:.2}×", window.scale_factor()), palette),
                            palette,
                        ),
                    ],
                    palette,
                ))
                .child(group(
                    "Workspace appearance",
                    vec![
                        row(
                            "Home layout",
                            "Display encrypted document filenames as compact cards or rows.",
                            ui::outline(
                                "appearance-grid",
                                if owner.home_grid { "Grid" } else { "List" },
                                palette,
                            )
                            .h(px(design::CONTROL_HEIGHT_SM))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.home_grid = !this.home_grid;
                                this.save_preferences();
                                cx.notify();
                            })),
                            palette,
                        ),
                        row(
                            "Reset appearance",
                            "Restore light theme, responsive sidebar and the compact toolbar. Document formatting is unchanged.",
                            ui::secondary("appearance-reset", "Reset", palette)
                                .h(px(design::CONTROL_HEIGHT_SM))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    // Appearance only: the Home layout and the library ordering are
                                    // separate preferences with their own rows.
                                    this.dark = false;
                                    this.sidebar_hidden = false;
                                    this.sidebar_custom_width = None;
                                    this.show_formatting = false;
                                    this.save_preferences();
                                    cx.notify();
                                })),
                            palette,
                        ),
                    ],
                    palette,
                ));
        }
        2 => {
            column = column.child(
                div()
                    .mb(px(16.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .text_color(rgb(palette.muted))
                    .child(chrome::icon(chrome::icons::KEYBOARD, palette.muted))
                    .child(if owner.shortcut_notice.is_empty() {
                        "Click a binding to change it. Escape cancels capture.".to_string()
                    } else {
                        owner.shortcut_notice.clone()
                    }),
            );
            let rows = super::shortcuts::ACTIONS
                .iter()
                .map(|(id, label, _)| {
                    let action = id.to_string();
                    let capturing = owner.shortcut_capture.as_deref() == Some(*id);
                    let binding = owner.shortcuts.hint(id);
                    row(
                        label,
                        "",
                        div().id(*id).child(
                            ui::kbd(
                                if capturing {
                                    "Press shortcut…".to_string()
                                } else {
                                    binding
                                },
                                palette,
                            )
                            .id("shortcut-binding")
                            .cursor_pointer()
                            .hover(move |style| style.border_color(rgb(palette.ring)))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.shortcut_capture = Some(action.clone());
                                    this.shortcut_notice =
                                    "Press Ctrl/Cmd with a letter (optional Shift). Escape cancels."
                                        .into();
                                    cx.notify();
                                },
                            )),
                        ),
                        palette,
                    )
                })
                .collect();
            column = column
                .child(group("App and documents", rows, palette))
                .child(group(
                    "Shortcut preferences",
                    vec![
                        row(
                            "Reset shortcuts",
                            "Restore every customizable action to its default binding.",
                            ui::secondary("reset-shortcuts", "Reset all", palette)
                                .h(px(design::CONTROL_HEIGHT_SM))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shortcuts = Default::default();
                                    this.shortcut_capture = None;
                                    this.shortcut_notice = "Default shortcuts restored.".into();
                                    this.save_preferences();
                                    cx.notify();
                                })),
                            palette,
                        ),
                        row(
                            "Reserved keys",
                            "Clipboard, Select All, Ctrl/Cmd+W, Ctrl/Cmd+Y, navigation, and Ctrl/Cmd+Shift+Escape (emergency wipe) stay fixed. Escape returns from Settings.",
                            div(),
                            palette,
                        ),
                        row("Status", &owner.shortcut_notice, div(), palette),
                    ],
                    palette,
                ));
        }
        3 => {
            column = column
                .child(group(
                    "Folders",
                    vec![
                        row(
                            "Workspace folder",
                            &owner.library.folder.to_string_lossy(),
                            ui::outline("settings-refresh", "Refresh", palette)
                                .h(px(design::CONTROL_HEIGHT_SM))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.library.refresh();
                                    cx.notify();
                                })),
                            palette,
                        ),
                        row(
                            "Show hidden documents",
                            "Names beginning with a dot.",
                            toggle("settings-hidden", !owner.hide_hidden, owner.dark)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.hide_hidden = !this.hide_hidden;
                                    this.save_preferences();
                                    cx.notify();
                                })),
                            palette,
                        ),
                        row(
                            "Document order",
                            "Sort the metadata-only library by filename.",
                            ui::outline(
                                "settings-order",
                                if owner.sort_descending { "Title Z–A" } else { "Title A–Z" },
                                palette,
                            )
                            .h(px(design::CONTROL_HEIGHT_SM))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort_descending = !this.sort_descending;
                                this.save_preferences();
                                cx.notify();
                            })),
                            palette,
                        ),
                    ],
                    palette,
                ))
                .child(group(
                    "Encrypted storage",
                    vec![
                        row(
                            "History",
                            "Authenticated witnesses are retained by the encrypted engine. Settings does not prune or rewrite them.",
                            ui::badge("Append-only", palette),
                            palette,
                        ),
                        row(
                            "Switching documents",
                            "Failed saves and unfinished composition block switching. Locked documents have no content preview.",
                            ui::badge("Save guarded", palette),
                            palette,
                        ),
                    ],
                    palette,
                ));
        }
        4 => {
            column = column.child(group(
                "Network and privacy",
                vec![
                    row(
                        "Web search and remote images",
                        "Selected text and document content are not sent to web services.",
                        ui::badge("Never fetched", palette),
                        palette,
                    ),
                    row(
                        "Agent connector",
                        "No document-to-agent integration is enabled in this editor.",
                        ui::badge("Unavailable", palette),
                        palette,
                    ),
                    row(
                        "Automatic update checks",
                        "The editor makes no background update requests. The launcher downloads a source-matched bundle when needed.",
                        ui::badge("Off", palette),
                        palette,
                    ),
                    row(
                        "Clipboard",
                        "Copy is explicit plaintext egress. Wipe cannot erase copies retained by other applications.",
                        ui::badge("Explicit only", palette),
                        palette,
                    ),
                    row(
                        "Emergency wipe",
                        "Clears resident text and keys, closes the document and the clipboard. Also on Ctrl/Cmd+Shift+Esc.",
                        ui::destructive("settings-wipe", "Wipe now", palette)
                            .h(px(design::CONTROL_HEIGHT_SM))
                            .on_click(cx.listener(|this, _, _, cx| this.wipe(cx))),
                        palette,
                    ),
                ],
                palette,
            ));
        }
        _ => {
            column = column
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .py(px(24.))
                        // The product's own artwork, at icon size: this is the one page
                        // that is about the app, so it shows the icon the dock shows.
                        .child(chrome::app_icon(96.))
                        .child(
                            div()
                                .text_size(px(20.))
                                .line_height(px(26.))
                                .child("Holonomy"),
                        )
                        .child(ui::badge(
                            format!("Version {} · Experimental", env!("CARGO_PKG_VERSION")),
                            palette,
                        ))
                        .child(
                            div()
                                .text_size(px(13.))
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
                            ui::outline("about-project", "Open", palette)
                                .h(px(design::CONTROL_HEIGHT_SM))
                                .on_click(|_, _, cx| {
                                    cx.open_url("https://github.com/c4us4l1ty/holonomy");
                                }),
                            palette,
                        ),
                        row(
                            "Design attribution",
                            "Quiet MD · MIT. See bundled THIRD-PARTY-NOTICES.txt.",
                            ui::badge("Open source", palette),
                            palette,
                        ),
                        row(
                            "Interface icons",
                            "Lucide · ISC. The Holonomy eye mark is original artwork.",
                            ui::badge("Bundled", palette),
                            palette,
                        ),
                    ],
                    palette,
                ));
        }
    }
    let header_bar = div()
        .h(px(design::shell::HEADER_H))
        .flex_shrink_0()
        .px(px(12.))
        .flex()
        .items_center()
        .border_b_1()
        .border_color(palette.hairline())
        .child(
            div()
                .flex_1()
                .h_full()
                .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
        )
        .child(chrome::controls(palette.ink, window, cx));
    let scroll = div()
        .id("settings-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(32.))
        .pb(px(64.))
        .pt(px(24.))
        .child(column);
    let mut root = div()
        .size_full()
        .flex()
        .bg(rgb(palette.page))
        .text_color(rgb(palette.ink))
        .text_size(px(14.))
        .track_focus(&owner.focus)
        // An armed capture swallows the next chord wherever it is typed. Any click that is
        // not the binding itself therefore ends it — and says so — instead of leaving the
        // page claiming to listen while the keyboard belongs to the document again.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.shortcut_capture.take().is_some() {
                    this.shortcut_notice = "Capture cancelled.".into();
                    cx.notify();
                }
            }),
        )
        .on_key_down(cx.listener(NativeHome::key));
    if compact {
        // The rail is a strip here, so the window controls stay on the top edge.
        root = root.flex_col().child(header_bar).child(rail).child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .bg(rgb(palette.page))
                .child(scroll)
                .child(chrome::status_bar(
                    "Changes apply immediately.".to_string(),
                    format!("Holonomy {}", env!("CARGO_PKG_VERSION")),
                    true,
                    owner.dark,
                )),
        );
    } else {
        root = root.child(rail).child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .flex()
                .flex_col()
                .bg(rgb(palette.page))
                .child(header_bar)
                .child(scroll)
                .child(chrome::status_bar(
                    "Changes apply immediately.".to_string(),
                    format!("Holonomy {}", env!("CARGO_PKG_VERSION")),
                    false,
                    owner.dark,
                )),
        );
    }
    root.into_any_element()
}
