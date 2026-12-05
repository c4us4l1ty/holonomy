fn main() {
    // Keep GPUI as a live compile dependency without starting a window or importing
    // product/editor UI. A later Linux-shell block will add the platform backend.
    let _ = std::any::type_name::<gpui::SharedString>();
}
