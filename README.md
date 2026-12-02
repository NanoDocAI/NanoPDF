<p align="center">
  <img src="assets/app-icon/nanopdf.svg" alt="NanoPDF logo" width="88">
</p>

<h1 align="center">NanoPDF</h1>

<p align="center">
  <b>A fast, native open-source PDF reader and editor in Rust — enhanced with optional AI layout &amp; table understanding via NanoDoc.</b>
</p>

<p align="center">
  <a href="https://github.com/NanoDocAI/NanoPDF/releases"><img src="https://img.shields.io/github/v/release/NanoDocAI/NanoPDF?include_prereleases&amp;label=release" alt="Release"></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License: MIT OR Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.95%2B-orange.svg" alt="Rust 1.95+">
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey.svg" alt="Platforms: macOS | Windows">
</p>

<p align="center">
  <b>English</b> | <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <a href="#whats-new-in-nanopdf">What's New</a> ·
  <a href="#core-pdf-capabilities">Core PDF Capabilities</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#cli--mcp-automation">CLI &amp; MCP</a> ·
  <a href="#documentation--contributing">Docs</a> ·
  <a href="#license--credits">License</a>
</p>

---

**NanoPDF** is a native desktop PDF reader, editor, and automation toolkit built in Rust with `egui`. Derived from the open-source [PdfCraft](https://github.com/storytold/pdfcraft) engine, NanoPDF delivers full local PDF workflows offline with no account required — and adds **upgraded native text selection**, **cross-platform structured table copying**, and optional **NanoDoc** cloud parsing for one-click whole-paragraph and cross-page table copying on complex or scanned documents.

## What's New in NanoPDF

Building on top of PdfCraft's native Rust PDF engine, NanoPDF focuses on solving the hardest daily pain points in reading, selecting, and extracting content from complex PDFs:

### 1. Optional NanoDoc AI Reading & Whole-Element Copy
- **Hover-to-copy complete blocks**: Hover any recognized paragraph or table to highlight its full copy scope and display its content type (e.g., `paragraph`, `table`). Click the fixed-size copy button outside the block's top-right edge to copy the entire element — usable even at low zoom levels.
- **Native selection stays untouched**: Dragging inside a recognized block still performs native PDF text selection with the standard action bar (highlight, comment, underline, strikeout, replace).
- **Works on scanned PDFs**: Scanned pages without an embedded text layer support whole-block copying once parsed.
- **Strict opt-in & privacy**: Offline or signed-out reading makes zero network requests. Unsaved, encrypted, and dynamic XFA documents are never uploaded (supports files up to 200 MiB).

### 2. Structured & Cross-Page Table Copying
- **Multi-format clipboard output**: Copies tables simultaneously as **HTML**, **RTF**, **TSV**, and **plain text** across macOS and Windows for clean pasting into Word, Excel, WPS, Notion, or code editors.
- **Fidelity for complex tables**: Preserves merged cells (`rowspan`/`colspan`), empty cells, blank rows, and available source column width proportions.
- **Cross-page continuation tables**: Explicitly linked multi-page tables are highlighted together across visible pages and copied as a single logical table.

### 3. Upgraded Native Text Selection (100% Offline)
- **Visual-row ordering**: Selection follows visual rows in wrapped table cells and multi-column prose, with blank-start drag support.
- **Clean highlights**: Keeps wide inter-cell gaps clear instead of bleeding across table columns.
- **Cross-page selection & running-matter filtering**: Select and copy smoothly across pages while automatically omitting recognized headers, footers, and page numbers.

### 4. Non-Destructive Reading Correction & Layout Inspection
- **View-only rotation & deskew**: Applies NanoDoc orientation/deskew corrections to the reading view, thumbnails, and selection while keeping pages rectangular — without rewriting the underlying PDF, and preserved across repeated saves.
- **Layout block overlay**: Toggle **Show NanoDoc layout blocks** to inspect recognized element boundaries and reading-order labels. Overlays are view-only and never written to saved PDFs.

### 5. Smart Caching, Task Recovery & Transparent Feedback
- **Snapshot-scoped caching**: Reuses parsed results locally by document snapshot, account, and gateway across restarts and reopens.
- **Resumable tasks & reparse**: Automatically resumes in-flight jobs, re-uploads missing remote tasks, and provides one-click **Reparse current file** after edits or failures.
- **Real-time status**: Toolbar badges and status bar indicators show current-page availability, processing stages (prepare → upload → parse → download), and actionable guidance.

### 6. Region-Aware Browser Sign-In & Production Packaging
- **Zero-friction OAuth**: Browser-based sign-in automatically selects WeChat (CN) or Google (other regions) by IP region. Refresh tokens are stored in protected local storage; access tokens remain in memory only.
- **Independent packaging & CJK support**: Independent NanoPDF branding, signed desktop installers for macOS (Apple Silicon & Intel) and Windows, audited license bundles, and bundled Korean UI fallback fonts alongside optional `craft-fonts` CJK support.

---

## Core PDF Capabilities

NanoPDF inherits a comprehensive pure-Rust PDF engine from [PdfCraft](https://github.com/storytold/pdfcraft). Every local workflow works completely offline. Feature maturity and test coverage are tracked in [`parity/acrobat-features.toml`](parity/acrobat-features.toml).

| Workflow | Capabilities |
| --- | --- |
| **Read & Navigate** | Zoom, continuous / single-page / two-page layouts, view rotation, thumbnails, bookmarks, full-text search, light/dark themes, and reading mode. |
| **Organize Pages** | Rotate, reorder, insert, delete, combine, extract, and split pages with full undo/redo. |
| **Review & Fill** | Highlights, sticky notes, drawing annotations, threaded comments, AcroForm filling, layers, attachments, and XFDF import/export. |
| **Edit Content** | Text and image editing, page cropping, headers/footers, watermarks, and backgrounds. *(Complex layout fidelity remains under active development.)* |
| **Protect & Save** | Passwords and document permissions, redaction tools, digital signatures, atomic saving, and incremental saves where applicable. |
| **Create & Exchange** | Image/text-to-PDF creation, local OCR, export, PDF optimization, and printing. |
| **Automate** | Headless CLI batch scripts, shared engine tool table, opt-in MCP server, and opt-in desktop `--control` channel. |

---

## Quick Start

### Download Pre-built Releases

Download desktop installers for **macOS** and **Windows** from [GitHub Releases](https://github.com/NanoDocAI/NanoPDF/releases).

> **Note:** Builds default to the regional NanoDoc production gateways. NanoPDF does not configure an automatic update feed.

### Build from Source

Install **Rust 1.95+** and your platform's native build prerequisites (see [`docs/development.md`](docs/development.md#prerequisites)), then run:

```sh
git clone https://github.com/NanoDocAI/NanoPDF.git
cd NanoPDF
cargo build --locked -p nanopdf -p nanopdf-cli -j 2
cargo run --locked -p nanopdf -- /path/to/document.pdf
```

Built binaries are placed in `target/debug/nanopdf` and `target/debug/nanopdf-cli` (`.exe` on Windows). For optional Japanese font bundling via [`craft-fonts`](https://github.com/storytold/craft-fonts), see [font setup](docs/development.md#build-and-run).

### Enable NanoDoc Enhancement

1. Open a saved PDF and click the **NanoDoc** icon on the toolbar (between Select and Hand).
2. Complete the region-selected WeChat or Google sign-in in your browser.
3. Hover any recognized paragraph or table and click the copy button outside its top-right edge to copy the complete element.
   - Click the **NanoDoc** icon again to toggle enhancement off at any time.
   - Right-click the icon for account actions, **Show NanoDoc layout blocks**, or **Reparse current file**.

See the [NanoDoc Reading Guide](docs/nanodoc.md) and [Technical Contract](docs/nanodoc-selection.md) for upload rules, caching, and clipboard compatibility details.

---

## CLI & MCP Automation

Every core engine operation is accessible headlessly through `nanopdf-cli`:

```sh
# Common PDF batch operations
nanopdf-cli combine report.pdf appendix.pdf --out combined.pdf
nanopdf-cli extract report.pdf --pages 1,3,5-8 --out highlights.pdf
nanopdf-cli split report.pdf --every 10 --out-dir parts/

# Inspect available engine tools & run scripted workflows
nanopdf-cli tools
nanopdf-cli run --script steps.json --root /trusted/workspace

# Start the opt-in MCP server (never started automatically)
nanopdf-cli mcp --root /trusted/workspace
```

- The MCP server runs only when explicitly launched via `nanopdf-cli mcp`.
- The desktop UI control channel runs only when launched with `--control <file>` (loopback-only, per-launch random token).
- Headless NanoDoc parsing requires explicit account/token configuration and `accept_upload: true`.

See [Automation README](crates/automation/README.md), [MCP Setup](docs/mcp.md), and [Headless NanoDoc API](docs/nanodoc-selection.md#headless-api).

---

## Documentation & Contributing

- **Documentation Index**: [`docs/README.md`](docs/README.md) — user guides, architecture, development, and release procedures.
- **Contributing**: Read [`AGENTS.md`](AGENTS.md) and [`CLAUDE.md`](CLAUDE.md) before opening a PR.
- **Issues**: Report bugs or request features in [NanoPDF Issues](https://github.com/NanoDocAI/NanoPDF/issues).

---

## License & Credits

NanoPDF is derived from **[PdfCraft](https://github.com/storytold/pdfcraft)** by the ArtCraft Team and PdfCraft contributors. Upstream copyright notices and source references are retained; NanoPDF is independently branded and does not ship ArtCraft's restricted brand artwork.

- **Code**: Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
- **Notices & Assets**: Required notices are in [NOTICE](NOTICE). Bundled assets and their licenses are tracked in [ATTRIBUTION.toml](ATTRIBUTION.toml) (generated summary in [ATTRIBUTION.md](ATTRIBUTION.md)).
- **Branding**: NanoPDF logo provenance is documented in [`docs/branding.md`](docs/branding.md).
