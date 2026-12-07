# Local XIM COMPOUND_TEXT decoder patch

This is the `xim-ctext` 0.3.0 source at upstream revision
[`eaf4ee2fc3b414bb5e609751c70d1ef4d1ec14c5`](https://github.com/Riey/xim-rs/tree/eaf4ee2fc3b414bb5e609751c70d1ef4d1ec14c5).
The XIM smoke observed `UnsupportedEncoding` while libpinyin was composing. This
revision contains regression-tested GB2312 and KS C 5601 COMPOUND_TEXT decoding;
the exact rejected XIM charset/bytes were not captured, so the decoder gap is a
strong lead rather than a proven diagnosis. Keep the local crate version at
0.3.0 so it transparently patches the transitive crates.io dependency. The
upstream MIT license is included.
