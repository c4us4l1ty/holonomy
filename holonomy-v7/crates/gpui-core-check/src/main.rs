use gpui::{App, Application, Context, IntoElement, Render, Window, WindowOptions, div};
use gpui::prelude::*;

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

        // CI smoke runs exit after GPUI has created and drawn the initial window.
        if std::env::var_os("HOLONOMY_SMOKE_TEST").is_some() {
            cx.quit();
        }
    });
}
