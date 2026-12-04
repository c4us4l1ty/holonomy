//! Metadata-only workspace page and menus, built on Quiet MD's components (MIT).
//! No decrypted previews, no disk index: only filenames, folders and counts.
use super::{chrome, design, library, shortcuts, NativeHome};
use design::components as ui;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, Div, Stateful};

#[derive(Clone, Copy, PartialEq)]
pub enum Menu {
    New,
    View,
    More,
}

/// Trailing-shortcut menu row: label takes the free space, the hint sits at the end.
fn menu_row(
    id: &'static str,
    label: &'static str,
    shortcut: Option<String>,
    palette: design::Palette,
) -> Stateful<Div> {
    let mut row = ui::menu_item(id, "", palette).child(
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(label),
    );
    if let Some(shortcut) = shortcut {
        row = row.child(ui::kbd(shortcut, palette));
    }
    row
}

fn search_trigger(
    owner: &NativeHome,
    palette: design::Palette,
    cx: &mut Context<NativeHome>,
) -> Stateful<Div> {
    let command = owner.shortcuts.hint("search");
    div()
        .id("home-search-trigger")
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(design::CONTROL_HEIGHT_SM))
        .w(px(240.))
        .min_w_0()
        .max_w_full()
        .px(px(10.))
        .rounded(px(design::R_CONTROL))
        .border_1()
        .border_color(palette.input_border())
        .bg(palette.field_ground())
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(palette.muted))
        .hover(move |style| style.border_color(rgb(palette.ring)))
        .child(chrome::icon(chrome::icons::SEARCH, palette.muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child("Search documents"),
        )
        .child(ui::kbd(command, palette))
        .on_click(cx.listener(|this, _, _, cx| {
            if this.composition_ready() {
                this.search_open = true;
                this.folder_create = false;
                this.library_filter.clear();
                this.library_selection = 0;
            }
            cx.notify();
        }))
}

fn layout_segments(
    owner: &NativeHome,
    palette: design::Palette,
    cx: &mut Context<NativeHome>,
) -> Div {
    let mut track = ui::segmented(palette)
        .h(px(design::CONTROL_HEIGHT_SM))
        .p(px(2.));
    for (id, label, grid) in [
        ("home-view-grid", "Grid", true),
        ("home-view-list", "List", false),
    ] {
        track = track.child(
            ui::segment(id, label, owner.home_grid == grid, palette)
                .h(px(28.))
                .px(px(10.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.home_grid = grid;
                    this.save_preferences();
                    cx.notify();
                })),
        );
    }
    track
}

pub fn page(owner: &NativeHome, width: f32, cx: &mut Context<NativeHome>) -> Div {
    let palette = design::Palette::new(owner.dark);
    let entries = owner
        .library
        .visible_documents("", owner.hide_hidden, owner.sort_descending);
    let count = entries.len();
    let folder = owner
        .library
        .folder
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // The rail already names the folder, so a compact page spends its width on the
    // count instead of a name that has nowhere to go.
    // `width` is the page's content width (the viewport minus the rail and page insets), so this
    // threshold is larger than the shell's 640 viewport breakpoint by design, not by accident.
    let narrow = width < 720.;
    let count_label = if count == 1 {
        "1 document".to_string()
    } else {
        format!("{count} documents")
    };
    let meta = if narrow || folder.is_empty() {
        format!("{count_label} · metadata only")
    } else {
        format!("{folder} · {count_label} · metadata only")
    };
    let meta_row = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(palette.muted))
        .child(chrome::icon(chrome::icons::FOLDER, palette.muted))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(meta),
        );
    let title = div()
        .text_size(px(22.))
        .line_height(px(28.))
        .child("Documents");
    // A wrapping row measures as its first child, so it is only used where the
    // width is definite; beside the title the pair stays on one line.
    let mut actions = div().flex().items_center().gap_2();
    if narrow {
        actions = actions.w_full().flex_wrap();
    }
    let actions = actions.child(search_trigger(owner, palette, cx)).child(
        ui::primary_sm("home-new", "New document", palette).on_click(cx.listener(
            |this, _, _, cx| {
                this.begin_document(true);
                cx.notify();
            },
        )),
    );
    // A wrapped outer row misplaces its later lines in this GPUI build, so the page
    // header chooses one arrangement instead of relying on wrapping.
    let header = if narrow {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(title)
            .child(meta_row)
            .child(actions)
    } else {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(title))
                    .child(div().flex_shrink_0().child(actions)),
            )
            .child(meta_row)
    };
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_5()
        .child(header)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(layout_segments(owner, palette, cx)),
        )
        .child(cards(owner, width, cx))
}

pub fn cards(owner: &NativeHome, viewport_width: f32, cx: &mut Context<NativeHome>) -> gpui::Div {
    let palette = design::Palette::new(owner.dark);
    let entries = owner
        .library
        .visible_documents("", owner.hide_hidden, owner.sort_descending);
    let empty = entries.is_empty();
    let mut cards = div().w_full().flex().flex_wrap().gap_3();
    if !owner.home_grid {
        cards = cards.flex_col().gap_1();
    }
    for (index, entry) in entries.into_iter().enumerate() {
        let name = entry
            .path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let selected = owner
            .session
            .as_ref()
            .is_some_and(|session| library::same_document(session.path(), &entry.path));
        if owner.home_grid {
            let base = ui::sheet(palette)
                .id(("home-card", index))
                .cursor_pointer()
                .w(px(design::CARD_WIDTH))
                .max_w_full()
                .h(px(148.))
                .p(px(design::CARD_PAD))
                .flex()
                .flex_col()
                .justify_between()
                .gap(px(12.))
                .when(selected, |card| card.bg(rgb(palette.selected)))
                .hover(move |style| style.shadow(design::shadow::toast(palette.dark)))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .size(px(32.))
                                .flex_shrink_0()
                                .rounded(px(design::R_ITEM))
                                .bg(rgb(palette.muted_surface))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(chrome::icon(chrome::icons::FILE_TEXT, palette.ink)),
                        )
                        .child(chrome::icon(chrome::icons::LOCK, palette.muted)),
                )
                .child(
                    div()
                        .w(px(design::CARD_TEXT_WIDTH))
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(14.))
                                .line_height(px(20.))
                                .child(name),
                        )
                        .child(ui::metadata(&["Encrypted", "Wavefunction"], palette)),
                );
            cards = cards.child(base.on_click(cx.listener(move |this, _, _, cx| {
                this.open_library_entry(&entry);
                cx.notify();
            })));
        } else {
            let row = ui::item(("home-row", index), palette)
                .cursor_pointer()
                .w_full()
                .gap_3()
                .child(
                    div()
                        .size(px(28.))
                        .flex_shrink_0()
                        .rounded(px(design::R_ITEM))
                        .bg(rgb(palette.muted_surface))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(chrome::icon(chrome::icons::FILE_TEXT, palette.muted)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(name),
                )
                .child(ui::metadata(&["Encrypted", "Local"], palette))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_library_entry(&entry);
                    cx.notify();
                }));
            cards = cards.child(row);
        }
    }
    if empty {
        // Not a child of the wrapping row above: a percentage-width item inside a wrap row
        // measures against the space left on its line and paints against the full line, which
        // is how the paragraph grew a third line under the buttons. The empty state is a
        // single column of its own.
        let state = ui::empty_state(
            chrome::mark(56., palette.ink),
            "No documents yet",
            "Encrypted .wavefunction documents live here. Create one, or open an existing file — nothing is decrypted until you unlock it.",
            (viewport_width - 96.).clamp(240., 360.),
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        ui::primary("empty-new", "New document", palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.begin_document(true);
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        ui::outline("empty-open", "Open file", palette).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.begin_document(false);
                                cx.notify();
                            },
                        )),
                    ),
            ),
            palette,
        );
        return div().w_full().flex().flex_col().child(state);
    }
    cards
}

pub fn overlay(owner: &NativeHome, width: f32, cx: &mut Context<NativeHome>) -> Option<AnyElement> {
    let palette = design::Palette::new(owner.dark);
    if owner.search_open || owner.folder_create {
        let title = if owner.folder_create {
            "New folder"
        } else {
            "Search documents"
        };
        let query = if owner.library_filter.is_empty() {
            if owner.folder_create {
                "Folder name".to_string()
            } else {
                "Search by filename".to_string()
            }
        } else {
            owner.library_filter.clone()
        };
        let mut content = ui::dialog(palette)
            .w_full()
            .max_w(px(design::DIALOG_WIDTH_ALERT))
            .max_h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(20.))
                    .pt(px(16.))
                    .pb(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_size(px(15.)).line_height(px(22.)).child(title))
                    .child(
                        ui::kbd("Esc", palette)
                            .id("close-palette")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.search_open = false;
                                this.folder_create = false;
                                this.library_filter.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("palette-field")
                    .cursor_text()
                    .mx(px(20.))
                    .mb(px(12.))
                    .h(px(design::CONTROL_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .rounded(px(design::R_CONTROL))
                    .border_1()
                    .border_color(rgb(palette.ring))
                    .bg(palette.field_ground())
                    .text_size(px(14.))
                    .child(chrome::icon(
                        if owner.folder_create {
                            chrome::icons::FOLDER
                        } else {
                            chrome::icons::SEARCH
                        },
                        palette.muted,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(rgb(if owner.library_filter.is_empty() {
                                palette.muted
                            } else {
                                palette.ink
                            }))
                            .child(query),
                    )
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                    })),
            );
        if !owner.folder_create {
            let entries = owner.library.visible_documents(
                &owner.library_filter,
                owner.hide_hidden,
                owner.sort_descending,
            );
            let selected = owner
                .library_selection
                .min(entries.len().min(20).saturating_sub(1));
            let mut results = div()
                .id("search-results")
                .min_h_0()
                .max_h(px(380.))
                .px(px(8.))
                .pb(px(8.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(2.));
            if entries.is_empty() {
                results = results.child(
                    div()
                        .px(px(8.))
                        .py(px(16.))
                        .text_size(px(13.))
                        .text_color(rgb(palette.muted))
                        .child("No documents match. Try a shorter filename fragment."),
                );
            }
            for (index, entry) in entries.into_iter().take(20).enumerate() {
                let label = entry
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let active = index == selected;
                results = results.child(
                    div()
                        .id(("search-result", index))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(design::MENU_ROW_HEIGHT))
                        .px(px(8.))
                        .rounded(px(design::R_ITEM))
                        .text_size(px(14.))
                        .when(active, |row| row.bg(rgb(palette.selected)))
                        .hover(move |style| style.bg(palette.subtle_hover()))
                        .child(chrome::icon(
                            if entry.directory {
                                chrome::icons::FOLDER
                            } else {
                                chrome::icons::FILE_TEXT
                            },
                            palette.muted,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(label),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.composition_ready() {
                                this.search_open = false;
                                this.library_filter.clear();
                                this.open_library_entry(&entry);
                            }
                            cx.notify();
                        })),
                );
            }
            content = content.child(results);
        }
        content = content.child(
            div()
                .px(px(20.))
                .py(px(12.))
                .border_t_1()
                .border_color(palette.hairline())
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(palette.muted))
                .child("↑ ↓ to select · Enter confirms · Esc cancels"),
        );
        return Some(
            div()
                .absolute()
                .inset_0()
                .p_6()
                .flex()
                .items_center()
                .justify_center()
                .child(ui::scrim(palette).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.search_open = false;
                        this.folder_create = false;
                        this.library_filter.clear();
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ))
                .child(content)
                .into_any_element(),
        );
    }
    let menu = owner.home_menu?;
    let mut panel = ui::menu_panel(palette, design::MENU_WIDTH_MD)
        .absolute()
        .top(px(44.))
        .right(px(if width < 640. { 8. } else { 116. }));
    match menu {
        Menu::New => {
            panel = panel
                .child(ui::menu_label("Create", palette))
                .child(
                    menu_row(
                        "menu-new-document",
                        "New document",
                        Some(owner.shortcuts.hint("new")),
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.home_menu = None;
                        this.begin_document(true);
                        cx.notify();
                    })),
                )
                .child(
                    menu_row("menu-new-folder", "New folder", None, palette).on_click(cx.listener(
                        |this, _, _, cx| {
                            if this.composition_ready() {
                                this.home_menu = None;
                                this.folder_create = true;
                                this.search_open = false;
                                this.library_filter.clear();
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(ui::menu_separator(palette))
                .child(
                    ui::menu_item_description(
                        "menu-open",
                        "Open encrypted document",
                        "Choose an existing .wavefunction file",
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.home_menu = None;
                        this.begin_document(false);
                        cx.notify();
                    })),
                );
        }
        Menu::View => {
            panel = panel
                .child(ui::menu_label("Layout", palette))
                .child(
                    menu_row("menu-grid", "Grid", None, palette)
                        .when(owner.home_grid, |row| row.bg(rgb(palette.selected)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.home_grid = true;
                            this.home_menu = None;
                            this.save_preferences();
                            cx.notify();
                        })),
                )
                .child(
                    menu_row("menu-list", "List", None, palette)
                        .when(!owner.home_grid, |row| row.bg(rgb(palette.selected)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.home_grid = false;
                            this.home_menu = None;
                            this.save_preferences();
                            cx.notify();
                        })),
                )
                .child(ui::menu_separator(palette))
                .child(ui::menu_label("Sort by title", palette))
                .child(
                    menu_row(
                        "menu-sort",
                        if owner.sort_descending {
                            "Title Z–A"
                        } else {
                            "Title A–Z"
                        },
                        None,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sort_descending = !this.sort_descending;
                        this.home_menu = None;
                        this.save_preferences();
                        cx.notify();
                    })),
                );
        }
        Menu::More => {
            panel = panel
                .child(ui::menu_label("Workspace", palette))
                .child(
                    menu_row(
                        "menu-settings",
                        "Settings",
                        Some(owner.shortcuts.hint("settings")),
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.home_menu = None;
                        this.open_settings(cx);
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "menu-theme",
                        if owner.dark {
                            "Light appearance"
                        } else {
                            "Dark appearance"
                        },
                        None,
                        palette,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dark = !this.dark;
                        this.home_menu = None;
                        this.save_preferences();
                        cx.notify();
                    })),
                )
                .child(ui::menu_separator(palette))
                .child(
                    menu_row("menu-manage", "Manage workspace", None, palette).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.home_menu = None;
                            this.open_settings(cx);
                            if this.settings_page.is_some() {
                                this.settings_page = Some(3);
                            }
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    menu_row("menu-refresh", "Refresh folder", None, palette).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.library.refresh();
                            this.home_menu = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(ui::menu_separator(palette))
                .child(
                    menu_row(
                        "menu-wipe",
                        "Emergency wipe",
                        Some(shortcuts::hint("shift+escape")),
                        palette,
                    )
                    .text_color(rgb(palette.destructive))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.home_menu = None;
                        this.wipe(cx);
                        cx.notify();
                    })),
                );
        }
    }
    Some(
        div()
            .absolute()
            .inset_0()
            .child(div().absolute().inset_0().occlude().on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.home_menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            ))
            .child(panel)
            .into_any_element(),
    )
}
