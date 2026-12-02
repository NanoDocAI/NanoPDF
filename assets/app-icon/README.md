# NanoPDF brand resources

The NanoDoc project owners provided the logo and authorized its use in NanoPDF
on 2026-11-04. `nanopdf.svg` preserves the original artwork. The small and
PDF-document SVGs are identical source copies; all PNG/ICO/ICNS icons are
deterministic renders.
No upstream lion artwork or ArtCraft brand marks remain in these resources.

The logo retains its original gradient, proportions and transparent background.
The macOS PNG/ICNS uses the existing 824-pixel content area on a 1024-pixel canvas.
The Windows and Linux files are sized from the same vector; no font is needed.

Ownership and use were confirmed by the project owner on 2026-11-04. See
[LICENSE.txt](LICENSE.txt) and the per-file entries in `ATTRIBUTION.toml`.

Run `packaging/icons.sh` with `resvg`, Python 3, and (for ICNS) macOS `iconutil`.
Update the manifest hashes, then run `cargo xtask assets --write` and
`cargo xtask assets`. Normal app builds need none of these conversion tools.
