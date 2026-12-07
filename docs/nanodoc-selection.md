# Optional NanoDoc element copying

> **Last updated:** 2026-12-03

For sign-in and daily use, see the [reading guide](nanodoc.md).

## Native selection and element copying

Native PDF text extraction, find, selection and text markup always use the native
layer. Enabling NanoDoc adds a separate element-copy layer. Dragging selects native text and opens the existing
action bar for copy, comment, highlight, underline, strikeout and replace-text.
Disabling enhancement hides its blocks/buttons without discarding native selection.
Pending/failed/uncovered pages remain usable through native text. A scanned page
without native text can still offer complete NanoDoc block copying after parsing.
While enhancement is enabled, the native selected-picture outline and tint are hidden,
including on pending/failed/uncovered pages. Image selection and copying remain available;
disabling enhancement restores the highlight of a still-selected picture.

With enhancement available, hovering a recognized element outlines and lightly
shades every visible block belonging to its copy scope, including explicitly linked
table parts on the same page or across pages. Independent tables stay separate.
The hovered location shows its element type and a single copy button at its right
outer edge, aligned with the top. The button copies the complete paragraph or logical table. The block body takes no press; only the button does.
Dragging hides the hover decoration. Links, form fields and existing annotations
retain their routed interactions. Buttons stay screen-sized and can extend past the page into
the reading viewport, so low zoom does not remove them. Placement prefers the element's
right outer edge, then another visible outer edge; if no outer edge fits, the button stays
inside the reading viewport. The hover remains active across the
small gap to the button. Missing element text disables copying; missing location data creates no
invented page target. Copy permissions apply before content is serialized.

Reading correction remains view-only. Full-angle service correction composes with
manual rotation; fractional deskew retains rectangular paper. Selection and blocks
use the same view transform. Unchanged saves retain current correction; edits and
full rewrites invalidate stale results. No NanoDoc text or overlays enter a PDF.

## Local parse cache and task recovery

The block cache uses `blocks-v1-<digest>` file identities derived from snapshot,
account scope and gateway. Login and refresh-token persistence are separate.
Block results use bounded memory/disk storage, keyed worker locks and OS
file locks. Concurrent tabs/processes share one request. Renamed/reopened identical
snapshots reuse results; account/gateway/content changes use separate entries.
Budget eviction of completed block results retains current block-task receipts, so the
existing task can be downloaded again. Clearing the cache removes both completed results
and task receipts (retaining active tasks), so reopening creates a new task; explicit
reparse also creates a new task.
Missing/failed jobs and rejected results receive bounded recovery; transient errors
retain resumable receipts. CLI `--root` confines all cache access.

## Desktop account and configuration

Enhancement is opt-in. The toolbar switch highlights when enabled. A new login
queries region discovery: CN uses domestic WeChat browser OAuth; other regions use
international Google browser OAuth. Existing accounts retain their selected site
only while it matches a current configured gateway. Desktop restoration compares
canonical URLs without region discovery, accepts either current regional site,
and clears obsolete-deployment credentials locally before requiring a new login.
It never refreshes or revokes credentials against the obsolete service; a local
deletion failure still leaves the account signed out.
The browser flow uses PKCE/state and a temporary authenticated loopback callback;
access tokens stay in memory, protected refresh credentials use the host store.
Rust hosts use `NanoDocSettings::access_token` and `EnhancementMode` to configure
enhancement independently of native selection. Account files require OAuth refresh
credentials; unrecognized fields or missing required fields make the file invalid.
Token refresh retries a failed authenticated request once.

Desktop and account-tool login default to the regional production gateways:
`https://nanodoc.paodingai.com/nanodoc/` for the domestic site and
`https://nanodoc.ai/nanodoc` for the international site.
Gateway constants are in `nanodoc-client/src/config.rs`; production service and
installed-package acceptance remain open. Login hosts can supply a dedicated
`NanoDocLoginConfig`. Headless OAuth-token parsing uses the domestic default unless
`NANODOC_API_BASE` is supplied. Headless hosts can configure
`NANO_DOC_ACCESS_TOKEN` and `NANODOC_API_BASE`. Never put credentials in tool args.
Desktop `ui.set nanodoc` supports on/off/login/browser/google/cancel/logout/reparse;
`ui.set nanodoc-overlay on|off` toggles all-block diagnostics, independently of hover.
`ui.state.active.nanodoc_geometry` lists current-page element IDs and copy capability.

## Element content and tables

A complete HTML/Markdown table payload with several page locations is copied once;
explicit page-split cell text is reconstructed only when provided.

Block payloads come directly from the same result element as its locations:
complete `text`, `content`, ordered line text or child content.
Paragraphs copy in full, including Unicode and line breaks. Tables use sanitized
HTML/Markdown or logical cell text; empty cells, blank rows and known spans retain
their grid positions.
Available source column proportions are retained; absent proportions use defaults.

Locations of one service element share an element ID. Explicit table source identity
and logical row positions join cross-page fragments into one copied table, including
continued text in a cell. Independent elements are never joined by visual proximity.
Repeated continuation headers remain a possible service-content limitation.

Each logical table retains one source payload and sparse cell/merge data. Its page
locations share that source; reading state does not retain expanded grids or empty
strings for covered slots. The engine charges shared sources once within its
32 MiB document / 64 MiB session retained-memory budgets. Parsing also bounds
nesting and node visits. Retained-memory budgets cover prepared element/table data;
PDF bytes, page images, raw JSON and temporary copy buffers also contribute to process memory.

Copying materializes only the requested table. A copy is limited to 4096 table
rows, 32768 expanded slots (including blanks/merge coverage) and 8 MiB of content.
An oversized copy returns an actionable error without truncation, modifying the
PDF or discarding loaded blocks; other paragraphs/tables remain copyable.

The shared clipboard builder returns readable plain text and independently bounded
HTML, RTF and quoted TSV. Remote HTML is rebuilt from sanitized cell text. Missing
optional formats produce diagnostics; empty/oversized primary content returns an
error without publishing a truncated copy. Desktop and automation use the same
complete-element fragments. Receiving-app compatibility remains platform-specific.

## Inspect layout blocks

Hover decoration needs no debug switch. **Show NanoDoc layout blocks** additionally
draws block quads and reading-order/type labels. All-block diagnostics clip to the page, cap 20,000 visible blocks
and 500 labels, and show a notice on truncation. `nanodoc_layout` paginates all blocks.
Entering Edit a PDF, Edit text & images or Add text turns off this diagnostics switch
with a notification. It stays off while editing. The Edit panel's Back and Close buttons
end text editing, after which layout blocks can be enabled directly without choosing Select.
Opening a paragraph without changing it preserves the PDF snapshot and its recognized blocks.
Enhancement remains enabled and recognized blocks are retained until a document edit invalidates them.

## Result failure messages

Invalid data, structure/work/memory limits and invalid PDF geometry remain distinct
errors. A rejected replacement retains any usable prior blocks and native text.
A failure badge remains until successful parsing or an explicit new attempt; saving
and reparsing use the current snapshot. Late responses never install on edited,
closed, disabled or differently authenticated documents.

## API contract

- `POST /nanodoc/web/parse` sends multipart `file` only, including after OAuth refresh.
- Poll `GET /nanodoc/web/parse/{job_id}?wait_seconds=1`, then download
  `GET /nanodoc/web/parse/{job_id}/result` as bounded ZIP with `result.json`.
- Snapshots are 1 byte–200 MiB. Connections time out after ten seconds; uploads and
  result downloads allow ten minutes; polling/results share a one-hour deadline.
- HTTPS uses the operating-system trust store; loopback HTTP is allowed for tests.
  Redirects are disabled, errors do not echo server secrets, and tokens are redacted.
- Parsing caps nesting, node visits, pages, blocks and retained bytes; dense table
  row/cell limits are checked only when copying.
  Engine preparation maps block quads through CropBox/Rotate/UserUnit/correction.

## Headless API

| Tool | Contract |
| --- | --- |
| `nanodoc_account` | Opt-in browser OAuth, enhancement switch and logout. Network actions require `accept_network:true`. |
| `nanodoc_parse {doc, accept_upload:true, force?}` | Prepare current-snapshot blocks; explicit upload consent required even when cache/task reuse is possible. |
| `nanodoc_status {doc}` | Block coverage, table regions, correction angles and retained bytes; `native_selection:true`. |
| `nanodoc_layout {doc,page,offset?,limit?}` | Blocks with `element`, type, order, full text, rect/quad and `can_copy`. Offset starts at 0; limit defaults to 2000, maximum 5000; follow `next_offset`. Requires copy permission. |
| `nanodoc_copy_element {doc,element}` | Copy the entire paragraph/logical table, in the shared formats. IDs start at 1 and come from layout. |
| `nanodoc_copy_table {doc,table}` | Explicit page-local whole-table copy by 1-based status table index. |
| `nanodoc_select {doc,page,rect?}` | Native PDF text only, independent of enhancement. Also supports 1-based inclusive `from`/`to`, `all_pages:true`, or `from_page/from/to_page/to` cross-page ranges. |
| `nanodoc_clear {doc}` | Remove current block metadata; native selection remains available. |
| `nanodoc_cache {action,path?}` | Local status/clear/configure; `--root` confinement applies. |

Normal `text_extract` also remains native. Layout/copy/select require copy permission.
No inspection/copy tool uploads or modifies the PDF. `page_render` optionally applies
current reading correction with `nanodoc_upright:true`, without changing PDF bytes.

## Verification

Focused regressions cover complete paragraph/table payloads, Unicode, blanks,
spans, source widths, explicit cross-page tables, shared-source storage, copy-size
errors, cache/task recovery, OAuth retries and snapshot validity. UI regressions
check full-copy highlighting, one button at the hovered location, button visibility
and clicks beyond the page at 20% and 8% zoom, and independent native selection.
The low-zoom layout has also been inspected in a rendered synthetic UI screenshot.

Run scoped checks for the affected crate. For the element-copy UI:

```sh
cargo test -p nanopdf-ui-egui -j 2 --lib canvas::nanodoc_overlay
cargo test -p nanopdf-ui-egui -j 2 --test it nanodoc_
cargo clippy -p nanopdf-ui-egui -j 2 --all-targets -- -D warnings
```

For desktop acceptance, launch with opt-in `--control` and follow the manual
checklist below. Synthetic tests and screenshots do not qualify live services,
installed packages or receiving applications.

### Platform acceptance

Complete-element copying is `partial` in the feature checklist. Current-service
results, installed packages and the receiving-app matrix require acceptance on
macOS, Windows and Linux. Validate both native-selection copy and the complete
block button on each target build. Record the OS, architecture, display protocol,
receiver/version and consumed clipboard representation with each result.

Known spans, blank cells and available source column proportions have synthetic
parser/engine/serializer coverage. Broad source styling, repeated continuation
headers and merged-table behavior in receiving applications remain limitations.
Test default paste and isolated HTML, RTF and TSV separately; a successful default
paste does not establish support for every offered format.

### Clipboard backend contract and compatibility

macOS offers the four representations in one pasteboard item. Windows opens and
empties the clipboard once, then publishes CF_UNICODETEXT, CF_TEXT, CF_HTML, RTF
and TSV. CF_HTML offsets count UTF-8 bytes. CF_TEXT follows the system ANSI code
page, while Unicode text retains characters outside that page. Optional format
failures are reported independently after readable text succeeds.

Linux serves an immutable bundle containing plain text, HTML, RTF and TSV. X11
uses bounded INCR transfers for large content. Wayland retains its data source
until cancellation or exit; if data-control is unavailable, it can use XWayland
when `DISPLAY` exists, otherwise copying reports an error. Persistence after app
exit depends on a clipboard manager and is not guaranteed.

Receiving applications choose their own format and paste mode. Validate explicit
RTF Paste Special and strict TSV MIME receiving separately on Linux. Where a
receiver imports TSV as plain text, verify Tab separation and quoted fields.
Browser editors need rich-text mode to consume HTML tables; Markdown/source mode
has its own syntax and whitespace rules.

For protocol readback tests, use a dedicated display/compositor without a
clipboard manager; they replace the clipboard on that session. On Wayland,
unset `DISPLAY` so an X11 fallback cannot mask failure.

```sh
# X11: configure DISPLAY for a dedicated X server first.
env -u WAYLAND_DISPLAY cargo test -p nanopdf-ui-egui -j 2 --lib \
  os_clipboard::linux::tests::x11_targets -- --ignored --test-threads=1
# Wayland: configure WAYLAND_DISPLAY for a data-control-capable compositor first.
env -u DISPLAY cargo test -p nanopdf-ui-egui -j 2 --lib \
  os_clipboard::linux::tests::wayland_ -- --ignored --test-threads=1
# Windows: run on an interactive test desktop; replaces the real clipboard.
cargo test -p nanopdf-ui-egui -j 2 --lib \
  os_clipboard::windows::tests::system_api -- --ignored --test-threads=1
```

### Manual reproduction checklist

1. Load synthetic paragraphs, two independent tables and a logical table with
   same-page and cross-page locations through a loopback test service. Include
   merged cells, blanks, multiline text, supplementary Unicode and literal markup.
2. Hover each block. Confirm its type is shown; every visible part in its copy
   scope is highlighted, independent tables remain separate and one button follows
   the hovered location at its right outer edge, aligned with the top.
3. Repeat at 100%, 20% and 8% zoom. The button stays screen-sized, visible and
   clickable in the reading area, including beyond the paper. Move across the
   gap, press and release; confirm the complete-copy highlight remains consistent.
4. Copy paragraphs and tables with the block button. Inspect each clipboard
   format and saved receiver cell values, spans, blanks and in-cell line breaks.
   Check default paste and isolated HTML/RTF/TSV receiving separately.
5. With enhancement both on and off, drag native text and use its action bar for
   copy, comments, highlights, underline, strikeout and replace-text. Hover an
   annotation and a block together; both decorations should remain usable.
   Native-selection copy includes only the selected text.
6. Exercise PDF copy permission denial, unavailable services, oversized table
   copies, optional-format errors and cancellation during edits/tab closure.
   Copy a different block and native text in succession; check clipboard replacement.
7. Close/reopen and restart to check cache reuse, task recovery, explicit reparse
   and logout. Record build identity, platform, receiver version and expected/actual
   results. Keep captures, user documents and credentials local.

## Fork licensing

NanoPDF retains PdfCraft's MIT/Apache licence texts, copyrights and required
third-party notices. Restricted upstream ArtCraft logos and promotional
screenshots are not shipped. The authorized NanoDoc SVG and derived application
icons are recorded in [the asset manifest](../ATTRIBUTION.toml); see
[branding](branding.md) and [the asset policy](../AGENTS.md) for provenance and use.
