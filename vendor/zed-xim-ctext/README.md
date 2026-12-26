# zed-xim-ctext 0.3.0, patched

A copy of [zed-xim-ctext](https://crates.io/crates/zed-xim-ctext) 0.3.0 (MIT,
see `LICENSE`), the decoder GPUI's X input method client (`zed-xim`) uses. It
is taken through `[patch.crates-io]` in the workspace `Cargo.toml`.

Two changes in `compound_text_to_utf8`:

- Text without an escape sequence is ISO 8859-1 (Latin-1) by the X11 standard,
  but some input methods send UTF-8 that way. It is taken as UTF-8 if it is
  valid UTF-8, and as Latin-1 otherwise. The original always takes Latin-1, so
  a UTF-8 `ü` arrives as `Ã¼`.
- `ESC ( B` switches back to ASCII, for example after Japanese text. The
  original leaves `(B` in the text; its own test `iso_2022_jp_long` fails.

Drop this copy once a release with both is used.
