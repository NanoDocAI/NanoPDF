# NanoPDF architecture

> **Last reviewed:** 2026-11-27 · **Last updated:** 2026-11-27

NanoPDF inherits the PdfCraft workspace and adds optional NanoDoc-enhanced reading.
This page describes the implemented structure; the [roadmap](roadmap.md) tracks
planned work. Crate READMEs and linked source files provide implementation detail
without requiring local planning files.

## Shape

One Cargo workspace ([Cargo.toml](../Cargo.toml), edition 2024, Rust ≥ 1.95,
`MIT OR Apache-2.0`), with libraries in `crates/`, three applications in `apps/`,
build tooling in `xtask/` and patched third-party crates in `vendor/`.
Product and build code are Rust, with no handwritten JS/TS.

| Binary | What it is |
|---|---|
| `apps/nanopdf` | The desktop app (macOS, Windows, Linux, FreeBSD): eframe/egui on wgpu, single instance, Apple events, update check on request |
| `apps/nanopdf-cli` | `inspect`, `edit`, `combine`, `extract`, `split`, `run` (any automation tool or a JSON script), `tools`, `ui` (drive the running app), and the opt-in `mcp` server |
| `apps/nanopdf-web` | The same egui shell compiled to WebAssembly |

Platform code and packaging targets do not establish release acceptance. See
[releasing](releasing.md) for the qualified-package requirements. NanoPDF has no
configured automatic update feed.

## Layers

`cargo xtask layers` enforces the layering (`xtask/src/layers.rs`). A crate may depend only on
crates in lower layers; nothing below L7 may depend on egui, winit, eframe or rfd; L0–L1 crates are
standalone and publishable.

| Layer | Crates today | Role |
|---|---|---|
| L0 foundation | `geom`, `filters`, `crypt` | Geometry; stream filters (Flate, LZW, predictors, ASCII85, ASCIIHex, RunLength); standard security handler R2–R6 (RC4, AES-128/256, SASLprep) |
| L1 objects | `cos` | Lazy, tolerant parser with xref repair; copy-on-write object graph; incremental and full writers with object streams; decryption on load and re-encryption on save |
| L2 core model | `content`, `model`, `fonts` | Content-stream operators with source spans and a serializer; typed page tree with inherited attributes and display geometry (`/UserUnit`, `/Rotate`); font metrics and encodings for generated appearances |
| L3 core services | `render`, `annot`, `forms`, `js`, `xfa` | Rendering and inspection (bootstrap: vendored `hayro`, `lopdf`); annotation builders and appearance streams; AcroForm model, filling, appearances; sandboxed JavaScript (boa) and FormCalc; XFA template layout and data |
| L4 features | `edit`, `organize`, `redact`, `audit`, `xfdf`, `sign`, `ocr`, `nanodoc-client`, `create`, `export`, `optimize`, `preflight`, `a11y`, `compare`, `measure`, `print` | PDF feature services and the UI-independent NanoDoc client |
| L6 façade | `engine` | Session, open documents, edit history, the command registry and tool catalogue. Frontends never reach past it |
| L7 platform and frontends | `platform`, `ui-egui`, `automation` | OS services; the egui shell (desktop and web); headless JSON-Schema tools, CLI and MCP |

Planned crates that the layer table already reserves (`arlington`, `color`, `ops`, `text`, `ml`,
`security`, `prepress`, `search`, `media`, `ai`, `viewport`, `tools`, `ui-common`) don't exist yet.

## Data model and editing

The PDF object graph *is* the model (`crates/engine/README.md` §The editing model):

1. Each open document holds a `nanopdf_cos::Document`: the parsed objects plus a copy-on-write
   overlay. Unknown data is preserved because nothing is rebuilt that wasn't understood.
2. An edit runs on a clone; on success the previous state goes onto the undo stack. Clones share
   unchanged data, so snapshots are cheap.
3. After every edit an incremental write produces the working file (original bytes plus one
   revision); the view is refreshed from those bytes, so what you see is what Save writes.
4. Saves are incremental and atomic. A full rewrite happens only where it must: redaction, PDF/A
   conversion, print imposition, a changed password, Save As to another file (garbage-collected,
   unless the document is signed).
5. Autosave and crash recovery keep encrypted documents encrypted. Signed documents are protected
   from rewrites.

## Rendering and text

- Pages are rasterized on the CPU by the vendored `hayro` family (`hayro`, `hayro-interpret`,
  `hayro-syntax`, `hayro-jbig2`), with local patches for appearance states, layers, resource
  limits, cancellation, tiles and `/UserUnit` (`vendor/README.md`). A render pool renders visible
  pages first, then neighbours and thumbnails; tiles keep deep zoom sharp; a watchdog skips
  pathological pages.
- The raster is uploaded to the GPU as a texture; egui draws the interface through wgpu (OpenGL
  fallback when a device can't be configured).
- Native text extraction feeds find, select, copy, redaction, export and compare.
  Selection uses visual rows and shared glyph-piece geometry. Reading-order and
  running-matter recognition remain heuristic.
- The planned renderer replacement uses the `model` crate, a font engine and
  DisplayList devices; only the first pieces of `model` exist. See
  [milestone M2](roadmap.md#milestones) and the dated [gap assessment](gaps.md).

## NanoDoc-enhanced reading

- L4 `nanodoc-client` owns opt-in browser OAuth, HTTP/ZIP, bounded block/table parsing
  and snapshot/account/gateway-scoped block-cache/task recovery.
- L6 `NanoDocSelection` retains complete element content, transformed locations,
  logical table structure and view-only correction. Complete-element fragments use
  the shared clipboard builder.
- L7 UI highlights every visible part of the complete copy scope and shows one
  full-element copy button at the hovered block's right outer edge, aligned with its top.
  The button stays screen-sized and can extend into the reading area beyond the paper.
  The block
  body does not capture selection. Native extraction, find, selection and text markup
  stay independent whether enhancement is on or off. CLI/MCP expose the same block
  listing/copy capability alongside native text selection.
- Uploads and account networking remain opt-in; tokens never enter logs/tool output.
  Correction/blocks never modify PDF bytes. See the [current contract](nanodoc-selection.md).

## File I/O

- PDF in: any revision chain, xref tables or streams, hybrid files, damaged files (repaired and
  logged), all standard-security revisions. Image codecs (DCT, JPX) decode through the bootstrap
  renderer; CCITT and JBIG2 decode through `nanopdf-filters` (`decode_ccitt_within`,
  `decode_jbig2_within`, behind `ImageBudget::decode`, the only way to decode an image outside
  the renderer, which shares one allowance across an operation's images) for export, redaction
  and the optimizer, and through the renderer for display. Export ▸ Images decodes JPEG itself.
- PDF out: incremental or full saves, object streams, re-encryption, resource de-duplication when
  combining.
- Other formats: images and text in (`create`); PNG/JPEG/TIFF, text, RTF, Word and HTML out
  (`export`, `render`); FDF/XFDF/XML/CSV/TXT form and comment data (`xfdf`); PKCS #12, X.509,
  PEM/DER certificates (`sign`). Full matrix: [file-format-parity.md](file-format-parity.md).

## Agent control

[AGENTS.md §3](../AGENTS.md#3-agent-control-automation-and-mcp) requires headless
access and an end-to-end test for every user-facing feature. The channels are:

- the **command registry** (`crates/engine/src/commands.rs`) generates menus,
  shortcuts and the command palette;
- the **automation tool table** (`crates/automation`) is shared by `nanopdf-cli run`
  and the opt-in **MCP server** (stdio only; `nanopdf-cli mcp`), confined to `--root`;
- the opt-in **UI control channel** (`nanopdf --control FILE`; loopback, per-launch token) lets an
  agent inspect, click, type, run commands and take screenshots of the real interface.

Coverage is still being audited; a shared tool table does not establish complete
UI/tool parity. Use `nanopdf-cli tools` for the current surface and
`cargo xtask parity --json` for checklist evidence and missing-tool reports.

## Safety

- `unsafe_code = "forbid"` workspace-wide; crates deny `unwrap`/`expect`/`panic!`; engine entry
  points keep a last-resort `catch_unwind` (`AGENTS.md` §4).
- Every input-derived size is bounded (decompression, images, recursion, content per page).
- `cargo xtask fuzz` runs nightly; every finding becomes a synthetic regression test.

## Build and quality gates

`cargo xtask ci` runs fmt, clippy (`-D warnings`), a check of `nanopdf-cli` without default
features, the tests (`xtask test`: cargo-nextest when installed, else `cargo test`, then the
doctests), `xtask i18n-report` (the strings each interface language has no translation for; it
never fails), the layering check, the WASM check (one `cargo check` over every crate below L8),
`xtask assets` (asset licences and hashes), `xtask parity` (checklist claims must cite real commands,
tools and tests) and `xtask deny` (dependency licences). Other tasks: `xtask fuzz`, `xtask corpus` and `xtask check` (robustness
sweep over the pinned pdf.js corpus), `xtask text-oracle` (word F1 and reading order against `pdftotext`),
`xtask demo-pdf`, `xtask screenshots`, `xtask models` (OCR models), `xtask version`. Releases are
built by `.github/workflows/release.yml` ([releasing.md](releasing.md)).
