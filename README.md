<p align="center"><img src="assets/app-icon/nanopdf.svg" alt="NanoPDF logo" width="80"></p>
<h1 align="center">NanoPDF</h1>

<p align="center">
  <b>An open-source, native PDF reader and editor with optional NanoDoc-enhanced reading.</b><br>
  Built in Rust with egui.
</p>

<p align="center">
  <a href="#pdf-workflows">PDF workflows</a> ·
  <a href="#what-nanopdf-adds">NanoPDF additions</a> ·
  <a href="#get-started">Get started</a> ·
  <a href="docs/README.md">Documentation</a>
</p>

NanoPDF combines local PDF tools with NanoDoc recognition of
complete paragraphs and structured tables for whole-element copying. The desktop uses a native
Rust renderer and interface. Local PDF workflows require no NanoDoc account;
the optional enhancement uses an online service.

## PDF workflows

Individual features have different levels of completeness; the
[feature checklist](parity/acrobat-features.toml) records their status and tests.

| Workflow | Capabilities |
| --- | --- |
| Read and navigate | Zoom, continuous/single-page/two-page layouts, view rotation, thumbnails, bookmarks, document search, text selection, light/dark themes and reading mode. |
| Organize pages | Rotate, reorder, insert, delete, combine, extract and split pages, with undo/redo. |
| Review and fill | Highlights, notes, drawing annotations, threaded comments, form filling, layers, attachments and XFDF interchange. |
| Edit content | Text and image editing, cropping, headers/footers, watermarks and backgrounds. Complex text and layout fidelity remain limited. |
| Protect and save | Passwords and document permissions, redaction tools, digital signatures, atomic saving and incremental saves where applicable. Advanced security and signature validation remain partial. |
| Create and exchange | Image/text-to-PDF creation, local OCR, export, optimization and printing. OCR languages, Office conversion and platform printing need further qualification. |
| Automate | CLI scripts, a shared engine tool table, opt-in MCP and an opt-in desktop control channel. |

### Read, select and copy

Search and select native PDF text without signing in. Selection follows visual
rows, including wrapped table text and multi-column prose. Highlights keep wide
cell gaps clear. Multi-page copying omits recognized headers, footers and page
numbers; native recognition is heuristic and continuation-table headers may repeat.

### Organize and combine

Use the desktop page tools or the command line:

```sh
nanopdf-cli combine report.pdf appendix.pdf --out combined.pdf
nanopdf-cli extract report.pdf --pages 1,3,5-8 --out highlights.pdf
nanopdf-cli split report.pdf --every 10 --out-dir parts/
```

The source build below places these executables in `target/debug`; use that
path if they are not on your `PATH`.

## What NanoPDF adds

Our development focuses on reading and copying complex documents, alongside
NanoPDF branding and independent packaging.

| Addition | Behavior |
| --- | --- |
| Native selection improvements | Follow visual rows in wrapped tables and multi-column text, keep inter-cell gaps clear and share running-matter filtering between multi-page highlights and copies. |
| Optional NanoDoc reading | Hover recognized blocks to highlight their complete copy scope; copy entire paragraphs/tables from a fixed-size button at the right outer edge, aligned with the top, including at low zoom; native selection and its action bar remain available whether enhancement is on or off. |
| Structured table copying | Copy entire NanoDoc tables as plain text, HTML, RTF and TSV; preserve known spans, empty cells, blank rows and available source widths. Explicitly linked cross-page parts are copied together. |
| Browser sign-in | New logins select WeChat for CN and Google for other countries using the current IP region. The desktop remembers the account and enhancement switch. |
| Cache and task recovery | Reuse block results/tasks for the same document/account/gateway, with resumable tasks and explicit reparse. |
| Reading correction | Apply NanoDoc rotation/deskew to the reading view, thumbnails and selection without rewriting PDF pages. |
| Layout inspection | Inspect element blocks through an optional layout overlay and headless tools. Hover highlighting is automatic; overlays stay out of the saved PDF. |
| Reading feedback | Show the current page's block-copy availability, processing stage and actionable save/reparse/failure guidance. |

### Enable NanoDoc

1. Open a saved PDF and click the NanoDoc icon between Select and Hand.
2. Complete the selected WeChat or Google authorization in your browser. Successful
   sign-in enables enhancement for eligible saved, unmodified snapshots.
3. Hover a recognized block and click the button outside its right edge, aligned with the top to copy the entire
   paragraph/table. Drag normally for native selection and its existing action bar.
   Click the NanoDoc icon to disable enhancement; right-click for account actions
   and **Reparse current file**.

Enhancement sends the eligible PDF to the selected NanoDoc service. Login alone
does not upload a document. Signed-out or switched-off reading makes no NanoDoc
parse request. The desktop stores a protected local refresh token; access tokens
stay in memory. See the [NanoDoc guide](docs/nanodoc.md) for uploads, caching,
troubleshooting and limitations.

NanoDoc copies complete elements. Native text selection
and annotations remain independent. Known merged ranges and available source column
widths are preserved; broader source styling remains limited. Clipboard behavior
varies by receiving application and platform; see the
[clipboard compatibility](docs/nanodoc-selection.md#platform-acceptance).

## Get started

Install Rust 1.95 or later and your platform's native build prerequisites from
the [development guide](docs/development.md#prerequisites), then:

```sh
git clone https://github.com/NanoDocAI/NanoPDF.git
cd NanoPDF
cargo build --locked -p nanopdf -p nanopdf-cli -j 2
cargo run --locked -p nanopdf -- /path/to/document.pdf
```

The executables are `target/debug/nanopdf` and `target/debug/nanopdf-cli`
(`.exe` on Windows). Version and minimum Rust requirements come from
[Cargo.toml](Cargo.toml). Optional Japanese fonts use the external
[craft-fonts](https://github.com/storytold/craft-fonts) build input; see
[font setup](docs/development.md#build-and-run).

### Downloads and platform status

GitHub Releases provides desktop packages for macOS and Windows. The workspace also
includes FreeBSD and WebAssembly code. Actual package installation, signing,
real-provider login and production-service acceptance remain release gates.
Builds default to the domestic and international NanoDoc production gateways;
see the [release checks](docs/releasing.md) before distribution.
Download packages from [NanoPDF Releases](https://github.com/NanoDocAI/NanoPDF/releases).
NanoPDF has no configured automatic update feed.

## CLI and MCP

After building, list tools or run a JSON script within a trusted directory:

```sh
target/debug/nanopdf-cli tools
target/debug/nanopdf-cli run --script steps.json --root /trusted/workspace
target/debug/nanopdf-cli mcp --root /trusted/workspace
```

MCP starts only when explicitly requested. The desktop control channel requires
`--control FILE`. NanoDoc headless parsing separately requires account/token
configuration and `accept_upload: true`. See [automation](crates/automation/README.md),
[MCP setup](docs/mcp.md) and the [NanoDoc tool contract](docs/nanodoc-selection.md#headless-api).

## Documentation and contributing

Start with the [documentation index](docs/README.md) for user guides, development,
architecture, releases and feature status. [ROADMAP.md](ROADMAP.md) tracks current
priorities and known delivery gaps. Read [AGENTS.md](AGENTS.md) and
[CLAUDE.md](CLAUDE.md) before contributing; report problems in
[NanoPDF issues](https://github.com/NanoDocAI/NanoPDF/issues).

## License and credits

NanoPDF is derived from [PdfCraft](https://github.com/storytold/pdfcraft), by the
ArtCraft Team and PdfCraft contributors. Upstream copyright notices and source
references are retained. NanoPDF is independently branded and does not ship
ArtCraft's restricted brand artwork.

Code is dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
Required notices are in [NOTICE](NOTICE). Bundled assets retain their recorded
licenses: [ATTRIBUTION.toml](ATTRIBUTION.toml) is the source of truth and
[ATTRIBUTION.md](ATTRIBUTION.md) is generated from it. NanoPDF logo provenance
is recorded in [branding](docs/branding.md).
