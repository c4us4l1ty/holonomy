# xim-ctext local patch

This crate is vendored from `zed-industries/xim-rs` commit `16f35a2c881b815a2b6cdfd6687988e84f8447d8` (MIT; see `LICENSE`). It is patched for the Linux XIM integration: if a server marks a malformed non-ASCII byte sequence as UTF-8 in COMPOUND_TEXT, decode that segment with the protocol's Latin-1 fallback rather than propagating an error into GPUI's native event loop. The regression test covers IBus's dead-key preedit and commit bytes as well as valid escaped UTF-8.
