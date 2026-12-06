use gpui::prelude::*;
use gpui::{
    App, Application, Context, FontWeight, IntoElement, Render, Window, WindowOptions, div, px, rgb,
};

const CANVAS: u32 = 0x11141b;
const SURFACE: u32 = 0x181c25;
const SURFACE_HIGHLIGHT: u32 = 0x212734;
const LINE: u32 = 0x2a303d;
const TEXT: u32 = 0xe8ebf2;
const MUTED: u32 = 0x929bad;
const ACCENT: u32 = 0x8ac7b4;

struct OfflineShell;

impl Render for OfflineShell {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(CANVAS))
            .text_color(rgb(TEXT))
            .child(title_bar())
            .child(div().flex_1().flex().child(sidebar()).child(workspace()))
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

fn workspace() -> impl IntoElement {
    div()
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            div()
                .w(px(470.))
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .w(px(64.))
                        .h(px(64.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(SURFACE_HIGHLIGHT))
                        .text_color(rgb(ACCENT))
                        .text_size(px(26.))
                        .child("✳"),
                )
                .child(div().h(px(24.)))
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
                        .child("Your private Markdown workspace will live here."),
                )
                .child(div().h(px(6.)))
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .text_size(px(14.))
                        .child("The first document flow is still being built."),
                )
                .child(div().h(px(28.)))
                .child(
                    div()
                        .p_4()
                        .bg(rgb(SURFACE))
                        .border_1()
                        .border_color(rgb(LINE))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(ACCENT))
                                .font_weight(FontWeight(600.))
                                .child("SHELL PREVIEW"),
                        )
                        .child(div().h(px(7.)))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(MUTED))
                                .child("No files are opened or written by this preview."),
                        ),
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

fn main() {
    let platform = gpui_linux::current_platform(false);
    Application::with_platform(platform).run(|cx: &mut App| {
        let window = cx
            .open_window(WindowOptions::default(), |_, cx| cx.new(|_| OfflineShell))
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
