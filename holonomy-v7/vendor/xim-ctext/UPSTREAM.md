# Local XIM COMPOUND_TEXT decoder patch

This is the `xim-ctext` 0.3.0 source at upstream revision
[`eaf4ee2fc3b414bb5e609751c70d1ef4d1ec14c5`](https://github.com/Riey/xim-rs/tree/eaf4ee2fc3b414bb5e609751c70d1ef4d1ec14c5).
An earlier hosted XIM smoke observed `UnsupportedEncoding` while libpinyin was
composing. With this revision patched in, hosted run 47910735032 delivered
Chinese marked preedit (`你好`) and matching caret bounds without the decoder
panic. The exact earlier XIM charset/bytes were not captured, so the raw decoder
gap is not byte-for-byte diagnosed, but this is end-to-end evidence that the
patch decodes the runner's IBus/libpinyin preedit. Keep the local crate version
at 0.3.0 so it transparently patches the transitive crates.io dependency. The
upstream MIT license is included.
