# nanopdf-engine

The façade every frontend talks to. It holds the open documents, their edit history and the tool
catalogue; frontends never reach past it into the parsing, rendering or editing crates.

`word_count::count` provides cancellable, page-at-a-time Unicode word and character statistics
with optional semantic exclusions; see [word-count behavior and limits](../../docs/word-count.md).

- **Layer:** L6. It depends on most of L1–L4 and on nothing above itself. **No UI toolkit** —
  `egui`, `winit`, `eframe` and `rfd` are forbidden below L7, and `xtask layers` enforces it.
- The crate denies `unwrap`/`expect`/`panic!`/`todo!`. Entry points that run untrusted-document
  code keep a last-resort `catch_unwind` guard so an escaped panic becomes an error and the user
  keeps their document.

Two frontends exist on top of it today: `nanopdf-ui-egui` (desktop and web) and
`nanopdf-automation` (headless tools, the CLI and MCP). Anything one can do, the other must be
able to do — see AGENTS.md §3.

## Clipboard payload foundation

`clipboard::build(&[ClipboardFragment])` serializes an immutable snapshot of selected
prose and table cells, without requiring NanoDoc, a UI toolkit or a system clipboard.
Callers must check document copy permission **before** extracting the selected fragments.
The builder does not expand cells to their source text or infer a selection from HTML.

`ClipboardBuild` returns a `ClipboardPayload` with required readable `plain_text` and
optional `html`, `rtf` and `tsv`, plus a diagnostic for each omitted format. Every format
has an independent 8 MiB output budget, checked before appending escaped text and
delimiters. Plain-text overflow, an empty selection or excessive fragment/table counts
returns an actionable error; no representation is silently truncated. HTML preserves
paragraphs and tables; table-cell breaks carry Excel's `mso-data-placement:same-cell`
hint so a multiline cell does not create another worksheet row or adjacent merges.
Prose breaks remain ordinary HTML breaks. TSV quotes embedded delimiters. RTF preserves Unicode, paragraphs,
actual table rows/cells, empty cells and in-cell line breaks. Table columns use equal
default widths rather than original PDF geometry. `SpannedTable` retains validated
row/column spans: HTML emits one anchor with `rowspan`/`colspan`, RTF marks horizontal
and vertical merge starts/continuations, and text/TSV keep empty covered slots.
Overlapping, out-of-bounds or nonempty covered slots return an actionable error.
HTML and RTF use the same fixed 450 pt table width and column boundaries. HTML
repeats widths on each cell for WPS compatibility; RTF explicitly disables autofit
so content differences between continuation fragments do not resize their columns.
RTF rows require 1–63 cells for Word compatibility. Wider selections or rows without
cells omit RTF with a diagnostic while retaining the other successful formats.

`ClipboardSelection` assembles a bounded snapshot across pages and consumes itself
on extension failure, so a failed later page cannot accidentally publish a prefix.
Native text, selected table cells, whole-table actions and whole-document UI copying
use this payload. UI generation/write diagnostics name omitted formats; edits,
closure and newer copies discard pending results. The macOS writer publishes the
successful formats together in one pasteboard item. Windows/Linux have multi-format writers and retained Linux owners; full desktop
and receiving-application qualification remains pending. The web currently publishes plain text only.

Headless `nanodoc_select` exposes the same formats for native selections;
`all_pages: true` selects the entire document without a `page` argument. Optional
formats are null on failure, with `diagnostics` containing format/reason pairs.
UI and automation use the independent-failure API directly. Explicit `markup` export
keeps HTML source separate from readable clipboard text.

Verify the serializers with `cargo test -p nanopdf-engine -j 2 --lib clipboard::tests`.
On macOS this includes system-reader checks that recover table rows/cells and
surrounding paragraphs from generated RTF, rather than merely extracting plain text.

`text_selection::DocumentSelection` shares inclusive page/glyph endpoints between
UI and automation. It derives half-open page ranges with an open end for interior
pages, so uncached pages need no guessed glyph count. Normalization preserves
ascending page order for forward and reverse drags. UI copies freeze the same ranges
with native page layers before background extraction. `CrossPageCopyFilter`
observes bounded margin-line signatures before extracting partial ranges, omitting
repeated running lines and margin page numbers for multi-page selections. Highlights and `selected_fragments` consume
the same finalized indexes; serialization performs no running-matter recognition.
Fully loaded UI copies reuse the cached selection; missing pages complete selection
preparation before serialization. Single-page selection keeps all selected text;
NanoDoc never changes the source glyph indexes or omissions. See the [element-copy contract](../../docs/nanodoc-selection.md)
for heuristic boundaries and resource limits.

## Optional NanoDoc element copying

`NanoDocSelection` holds snapshot-bound element blocks, shared logical table sources
and view-only reading correction. Native PDF
text alone supplies find, partial/cross-page selection and text markup.

Table locations reference one shared payload and sparse cell structure. Dense
rows, covered merge slots and clipboard text are built only on a copy request;
the clipboard's row/cell limits do not constrain the whole reading document.
Shared source storage is charged once against the document memory budget.

`from_result` reads complete text and locations from `result.json`; preparation
maps block rectangles/quads using CropBox, rotation, UserUnit and service correction.
Malformed/oversized results return classified `SelectionFailure` without replacing
valid prior blocks. `whole_element_fragments(element)` returns a complete paragraph
or explicitly linked logical table. The shared clipboard builder handles Unicode,
HTML/RTF/TSV, table spans and available column proportions. `layout_regions`,
`layout_pages`, `element` and `can_copy_element` support UI and headless inspection.
Copy callers must check permissions before extracting any content.

The native `TextSelection` helper remains independent. Unchanged saves retain
current blocks/correction; edits, closure and disabling enhancement discard them.
See [the NanoDoc contract](../../docs/nanodoc-selection.md) and the
[client README](../nanodoc-client/README.md) for transport/cache/account behavior.

## The editing model

Each open document holds a `nanopdf_cos::Document`: the object graph plus a copy-on-write overlay.

1. An edit runs **on a clone**. On success the previous state is pushed onto the undo stack. Clones
   share all unchanged data, so a snapshot is cheap — this is what makes 100 levels of undo
   affordable on a 200 MB file.
2. After every edit the **working file** is produced by an incremental write: the original bytes
   plus one appended revision.
3. The view is refreshed from those bytes, so **what you see is exactly what Save will write**.
4. Saving rebases onto the written bytes, so the next save appends only new edits.

Consequences worth preserving: the original bytes of an opened file are never rewritten in place; a
full rewrite happens only where it must (redaction, PDF/A conversion, print imposition, a changed
password); and unknown data survives a round trip because nothing is reconstructed that wasn't
understood.

## API

```rust
let mut s = Session::new();
let id = s.open("report.pdf", Some(path), bytes, None)?;   // -> DocId

s.apply(id, Edit::RotatePages { pages: vec![0], degrees: 90 })?;
let label = s.undo(id)?;                                    // "Rotate pages"
s.redo(id)?;

let doc = s.get(id).ok_or("gone")?;                         // &Document: queries, never edits
doc.can_undo(); doc.editable(); doc.allows_printing();
doc.text_blocks(page); doc.page_boxes(page); doc.security_summary();

let bytes = s.save_bytes(id)?;        // incremental: keeps signatures over earlier revisions valid
let bytes = s.save_full_bytes(id)?;   // full rewrite, garbage-collected
s.mark_saved(id, bytes.clone(), path)?;
```

`Edit` is one enum of 75 variants — every undoable change in the product, from
`RotatePages` to `AddAnnotation`, `SetFieldValue`, `ApplyRedactions` and `AddWatermark`. Adding a
feature means adding a variant and handling it in `apply`, which is what keeps undo, the dirty
flag, autosave and the automation tools consistent for free.

`Session` also owns the operations that produce a *new* document rather than editing one:
`create_blank`, `create_from_images`, `create_from_text`, `combine`, `extract`, `split`,
`split_by_size`, `reduced_bytes`, `optimized_bytes`, `print_pdf`, `export_data`, and the signing
family (`sign`, `sign_with_timestamp`, `timestamp_document`, `embed_ltv`).

## Modules

| Module | What it holds |
|---|---|
| `commands` | The command registry: id, label, menu, shortcut, and a `Needs` precondition encoding document security. Menus, the ⌘K palette, shortcuts and the control channel all read it, so every surface agrees on what exists and when it is enabled |
| `catalog` | Acrobat's "All tools" information architecture as data — groups, sections, icons, hues, and an `Availability` of `Ready`, `Planned(milestone)` or `Provider`. The UI renders what is *not* built yet, honestly |
| `actions` | PDF action dispatch (go-to, URI, named, set-layer-state, JavaScript) |
| `links` | Link creation, properties, and finding URLs in page text |
| `js` | The bridge to `nanopdf-js`. `forms` never depends on `js` directly; the engine injects it, so a build without JavaScript is possible |
| `xfa`, `ocr`, `compare`, `export` | Façades over the L3/L4 crates of the same names |

## Not done here

- **Rendering is still borrowed.** `nanopdf-render` wraps `hayro` and inspects through `lopdf`
  (ADR-0004). The engine only sees `inspect() -> DocInfo`, `RenderPool` and `text::PageText`, and
  that API stays frozen while M2 replaces what is behind it.
- Performance budgets (`misc.performance-budgets`) are not set or enforced.
- Some shipped features are still reachable only from the UI, not through an `automation` tool;
  `cargo xtask parity` lists them; closing that gap is tracked in the execution plan (D4).

`doc.text_edit_preview(page, block)` prepares a read-only page background with the selected
paragraph’s glyphs removed, preserving text positioning, images and colours. It shares the
working document’s render configuration and never enters the undo history.
