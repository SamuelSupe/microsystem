# Desktop fonts

The precomputed `.glyphs` files contain four-bit coverage masks for the 95
printable ASCII characters. They are embedded in windowd. Normal builds do
not need a font renderer, a font download or Python packages.

- `body`, `label`, `caption` and `number` use Lato Regular, Bold, Semibold
  and Heavy. Copyright (c) 2010–2011, Łukasz Dziedzic. The masks are
  distributed under the [SIL Open Font License 1.1](OFL-1.1.txt).
- `mono` uses DejaVu Sans Mono. Copyright (c) 2003 by Bitstream, Inc.
  DejaVu changes are in the public domain. See the
  [Bitstream Vera license](Bitstream-Vera.txt).
- The existing GNU Unifont 17.0.05 archive supplies the on-disk Unicode
  glyphs. Its checksum is in `UNIFONT.sha256`. The build converts this
  archive to the indexed UFB file used by windowd.

To regenerate the masks inside OrbStack, use `fonts-lato` 2.015,
`fonts-dejavu-core` 2.37 and Pillow 13.0.0. From the repository root run
`python3 assets/fonts/rasterize-ui.py`. The optional first argument points
to an alternative TrueType directory containing `lato/` and `dejavu/`.
The script records each mask's pixel bearing and advance. Keep the
nine-pixel terminal advance in sync with `gui::ASCII_ADVANCE`.
