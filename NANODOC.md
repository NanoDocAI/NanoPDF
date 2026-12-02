# NanoDoc integration

NanoPDF is based on the PdfCraft Rust workspace (MIT OR Apache-2.0).
The desktop app uses native Rust/egui.

## Complete-element copying

NanoDoc recognizes complete paragraphs and logical tables. Hovering a block
highlights every visible location included in its copy result, including linked
same-page and cross-page table parts. The hovered block shows its parsed type and
one copy button at its right outer edge, aligned with the top. The button stays
screen-sized and can extend into the reading area beyond the paper at low zoom.

Native PDF selection, its action bar and annotation tools remain available with
enhancement on or off. Dragging a block selects native text. The NanoDoc button
copies the complete paragraph or logical table.

## Shared client and engine

`crates/nanodoc-client` handles region-selected WeChat/Google browser OAuth,
authenticated file uploads, bounded job polling, ZIP results and element parsing.
`crates/engine/src/nanodoc` maps block locations, checks snapshot validity and
prepares complete-element clipboard content. Table locations share a logical
source; bounded rows and spans expand only when copying. UI and automation use
the same engine data.

Block caches use `blocks-v1-` identities scoped to snapshot, account and gateway.
Completed results survive reopen/restart; task receipts support bounded recovery.
Explicit reparse requests a fresh task.

## Account and service configuration

The desktop signs in through browser OAuth. A protected local account file stores
the refresh token; access tokens stay in memory. Secrets are never committed,
logged or returned by tools. WeChat authorization is performed by the user.
On startup, saved accounts must belong to one of the current configured gateways.
Changing deployments clears an obsolete local sign-in and requires login again;
the old gateway is not contacted. Either current regional site remains valid.

Both production gateway addresses live in `crates/nanodoc-client/src/config.rs`:
domestic `https://nanodoc.paodingai.com/nanodoc/` and international
`https://nanodoc.ai/nanodoc`. Production distribution still requires rebuilding
and completing service/package acceptance. Headless hosts configure
`NANODOC_API_BASE` and `NANO_DOC_ACCESS_TOKEN`.

Uploads send only multipart `file` to `/web/parse`. Polling and result downloads
use its job endpoints with OAuth Bearer tokens; login and refresh use `/oauth/*`.

See the [reading guide](docs/nanodoc.md) and
[technical contract](docs/nanodoc-selection.md) for usage, APIs, limits and validation.
