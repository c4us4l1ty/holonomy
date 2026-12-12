# Linux screen-reader qualification — pending

This checklist is preparation for the next qualification gate, not test evidence. The hosted AT-SPI smoke inspects `holonomy-v7-gpui-core-check`'s exposed accessibility tree and native text interface inside a private D-Bus session. It does **not** launch a screen reader, capture speech output, or evaluate usability. **No screen-reader result is claimed.**

The automated smoke and this checklist answer different questions. The smoke proves the tree has a focused, correctly labelled `TextInput` whose value tracks native edits and stays bounded at the 4 KiB native query limit. It cannot tell you whether a blind user can find the editor, understand the limit, or hear a rejection. Only a real session with Orca can.

## Required evidence

Run an interactive Linux session with Orca and the built GPUI shell. Start from the current active branch revision and its committed `holonomy-v7/Cargo.lock`; do not regenerate or commit a lockfile from an unlocked `cargo run`. CI pins Rust `1.99.1` (`.github/workflows/holonomy-v7.yml`, matched by `holonomy-v7/rust-toolchain.toml`), so check `rustc --version` after entering `holonomy-v7`. Launch with `cargo run --locked -p holonomy-v7-gpui-core-check`. If registry packages are not cached, the first locked build may need registry access; after dependencies are cached, you can try `--offline --locked`.

Record the OS/session type, Orca version, speech synthesizer/output device, app commit, test date, and any screen/audio recording reference. Do not include private document content in the recording. If testing only in CI with a silent/dummy output, label it protocol/announcement-text evidence, **not** usability or spoken-output qualification.

| Check | Procedure | Record |
| --- | --- | --- |
| Entry point and focus | Start Orca before the shell. Navigate to the editor and back out, then return. | Actual spoken role, accessible name/description, value exposure, focus/blur announcements; note duplicate or missing announcements. |
| Caret and text navigation | Use screen-reader navigation and application caret movement on the starter text, then on text containing a supplementary character and a combining sequence. | Spoken context and caret behavior; verify no UTF-8/UTF-16 offset confusion or unbounded text dump. |
| Selection direction | Create forward and reversed selections with keyboard commands and inspect/read the selected text. | Whether the selected content and active end are understandable; capture AT-SPI anchor/focus and spoken output separately. |
| Editing and multiline text | Insert ordinary text and a newline, then exercise Backspace and Delete. | Whether changed content/caret feedback is timely, comprehensible, and not excessively verbose. |
| IME | Use a real input method to begin composition, update preedit, cancel/unmark, and commit. | Spoken/announced preedit and committed value; note whether transient composition is misleading or repeated. |
| Preview limit / rejected edit | Fill the exposed preview to its 4 KiB limit and attempt another edit. | Confirm the AT-SPI value remains bounded and unchanged; determine whether the rejection is announced clearly. A stable value alone is not an announcement. |
| Protected document prompts | Create a `.wavefunction` document, then exercise the passphrase prompt, a failed unlock, a save, and a passphrase change. | Whether each prompt is reachable and announced, whether a rejected passphrase is reported as an error rather than silence, and whether focus returns to the editor afterwards. |
| Usability pass | Repeat the common focus, read, edit, selection, and rejection flow without relying on visual inspection. | Whether a user can locate the editor, understand its limit, recover from rejected input, and continue editing. Record blockers and follow-up fixes. |

## What the automated smoke covers

`scripts/native_accessibility_smoke.sh` (wrapped by `scripts/native_x11_accessibility_smoke.sh` in CI) drives the real AT-SPI bus and asserts, under Xvfb:

- a `TextInput` node labelled `Markdown source editor` is present and exposed as focused;
- the tree carries the initial value, updates after a native keystroke, and still holds it across a multiline edit and backward/forward deletion;
- forward and reversed selections report the expected `(anchor, focus)` and caret offsets;
- in `limit` mode the value reaches exactly 4 KiB and an over-limit keystroke does not change it.

That is a structural baseline. It is explicitly **not** announcement-text or usability evidence, and it does not cover the protected-document prompts in the table above, which only have reachability by test today.

## Gate status

**Pending.** No Orca observation or spoken-output evidence exists. Do not record this gate as qualified, and do not treat the automated smoke as a substitute.
