# Linux screen-reader qualification — pending

This checklist is preparation for the next qualification gate, not test evidence. Current hosted checks inspect the AT-SPI tree and native text interface; they do **not** launch a screen reader, capture speech output, or evaluate usability. No screen-reader result is claimed.

## Required evidence

Run an interactive Linux session with Orca and the built GPUI shell. Start from the current active branch revision and its committed `holonomy-v7/Cargo.lock`; do not regenerate or commit a lockfile from an unlocked `cargo run`. The workspace pins Rust `1.99.1` in `rust-toolchain.toml`, matching CI, so check `rustc --version` after entering `holonomy-v7`. Launch with `cargo run --locked -p holonomy-v7-gpui-core-check`. If registry packages are not cached, the first locked build may need registry access; after dependencies are cached, you can try `--offline --locked`. Record the OS/session type, Orca version, speech synthesizer/output device, app commit, test date, and any screen/audio recording reference. Do not include private document content in the recording. If testing only in CI with a silent/dummy output, label it protocol/announcement-text evidence, not usability or spoken-output qualification.

| Check | Procedure | Record |
| --- | --- | --- |
| Entry point and focus | Start Orca before the shell. Navigate to the editor and back out, then return. | Actual spoken role, accessible name/description, value exposure, focus/blur announcements; note duplicate or missing announcements. |
| Caret and text navigation | Use screen-reader navigation and application caret movement on the starter text, then on text containing a supplementary character and a combining sequence. | Spoken context and caret behavior; verify no UTF-8/UTF-16 offset confusion or unbounded text dump. |
| Selection direction | Create forward and reversed selections with keyboard commands and inspect/read the selected text. | Whether the selected content and active end are understandable; capture AT-SPI anchor/focus and spoken output separately. |
| Editing and multiline text | Insert ordinary text and a newline, then exercise Backspace and Delete. | Whether changed content/caret feedback is timely, comprehensible, and not excessively verbose. |
| IME | Use a real input method to begin composition, update preedit, cancel/unmark, and commit. | Spoken/announced preedit and committed value; note whether transient composition is misleading or repeated. |
| Preview limit / rejected edit | Fill the exposed preview to its 4 KiB limit and attempt another edit. | Confirm the AT-SPI value remains bounded and unchanged; determine whether the rejection is announced clearly. A stable value alone is not an announcement. |
| Usability pass | Repeat the common focus, read, edit, selection, and rejection flow without relying on visual inspection. | Whether a user can locate the editor, understand its limit, recover from rejected input, and continue editing. Record blockers and follow-up fixes. |

## Gate status

**Pending — explicitly deferred by the user.** The user cannot perform a real screen-reader test now and directed that this gate remain pending; no Orca observation or spoken-output evidence exists. The automated AT-SPI smoke is useful as a structural baseline but cannot satisfy any spoken-announcement or screen-reader usability claim. Per that decision, do not advance to the SBOM/license review, production confinement/security review, or editor-scope expansion until the user resumes this gate with actual Orca evidence.
