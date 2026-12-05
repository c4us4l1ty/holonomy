use gpui::prelude::*;
use gpui::{App, Application, Context, IntoElement, Render, Window, WindowOptions, div};

struct OfflineShell;

impl Render for OfflineShell {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child("Holonomy v7 — offline Linux shell")
    }
}

fn main() {
    let platform = gpui_linux::current_platform(false);
    Application::with_platform(platform).run(|cx: &mut App| {
        cx.open_window(WindowOptions::default(), |_, cx| cx.new(|_| OfflineShell))
            .expect("failed to open the Holonomy shell window");

        // CI only needs to verify that GPUI can create its first native window and renderer.
        // Exit directly in this opt-in smoke process: GPUI's Linux shutdown path can wait for
        // external clipboard-manager handoff, which is irrelevant in an isolated Xvfb run.
        if std::env::var_os("HOLONOMY_SMOKE_TEST").is_some() {
            println!("HOLONOMY_WINDOW_OPENED");
            std::process::exit(0);
        }
    });
}
