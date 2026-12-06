# Wayland input-method protocol fixture

`input-method-unstable-v2.xml` is pinned from the Smithay `wayland-rs` repository at commit `6d60c31e1386c6c954e2037b0a8cb368043ca63e`, path `wayland-protocols-misc/protocols/input-method-unstable-v2.xml`. The XML contains the protocol's upstream copyright and MIT permission notice. CI runs `wayland-scanner` against this copy to build the test-only input-method client; the generated C source and header are written to a temporary directory and are not vendored.

This protocol is the compositor-facing companion used by the integration fixture to send real preedit, cancellation, and commit events to GPUI's `zwp_text_input_v3` client. It does not change the application's runtime protocol dependencies or network behavior.
