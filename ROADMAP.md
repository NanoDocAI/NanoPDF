# NanoPDF roadmap

> **Last reviewed:** 2026-11-30 · **Latest progress:** Native text selection and its action bar remain independent. NanoDoc hover buttons copy complete paragraphs and linked tables; desktop and CLI/MCP share the same copying behavior.

NanoPDF builds on PdfCraft's native Rust PDF workspace and adds optional
NanoDoc-enhanced reading. This roadmap records delivered capabilities, current
engineering work and future scope. The current version is defined in
[Cargo.toml](Cargo.toml).

Native PDF tools and NanoDoc integration have implementation and regression
evidence. Real-provider login, production services and installed desktop packages
still require acceptance. Crashes, data loss, incorrect saves and security
defects take priority over feature work.

## Delivered capabilities

“Delivered” here describes implemented behavior with feature-specific evidence.
Individual workflows can still be partial; see the
[feature checklist](parity/acrobat-features.toml) and limitations below.

### Native PDF foundation

The inherited PdfCraft workspace provides:

| Area | Available capabilities | Work still needed |
| --- | --- | --- |
| Reading and navigation | Native rendering, tiled zoom, page layouts, bookmarks, search, text selection and document properties. | Independent rendering/text-order comparisons and complex-document fidelity. |
| Pages and saving | Combine, split, extract, reorder, rotate and insert pages; undo/redo, atomic saves, incremental writing and recovery. | Representative save/reopen, metadata, encryption and signed-document acceptance. |
| Review and forms | Annotation tools, replies, XFDF interchange, AcroForm filling/authoring and a bounded JavaScript subset. | Cross-reader appearances, actions, script-object coverage and complex forms. |
| Content editing | Existing-text and image editing, crops, transforms, headers/footers, watermarks and backgrounds. | Font/subset reuse, CJK/RTL, reflow and preservation of adjacent content. |
| Security and analysis | Passwords, permissions, redaction, signing, accessibility checks, comparison and measurement tools. | Independent redaction/standards validation, online signature validation and hardware tokens. |
| Creation and exchange | Image/text-to-PDF, local OCR, export, image optimization and print paths. | OCR languages, Office layout fidelity and physical/platform print acceptance. |
| Automation and platforms | Shared CLI/MCP tool table, opt-in desktop control, localization and packaging infrastructure. | Missing-tool audit, installed-package checks and platform/accessibility qualification. |

Rendering still uses the patched hayro family. Inspection uses lazy COS with a
read-only lopdf adapter and compatibility-repair fallback. The model crate is
a foundation for future work, not a completed renderer replacement.
See [architecture](docs/architecture.md) and [milestone scope](docs/roadmap.md#milestones).

### NanoPDF additions

Our development extends reading and copying while retaining native selection:

- **Native text selection:** visual-row ordering for wrapped tables and multi-column
  text, cross-page boundaries, glyph-piece highlights and native running-matter filtering.
- **Optional NanoDoc reading:** complete paragraph/table blocks with hover outlines
  and copy buttons outside their right edges, aligned with the top, alongside native selection and its existing action bar.
- **Structured copying:** complete service table grids preserve known merges, empty
  cells and available column proportions; explicitly linked cross-page parts copy together.
  Native partial copying stays independent of enhancement.
- **Accounts and recovery:** region-selected browser OAuth, protected refresh storage,
  snapshot/account/gateway-scoped block caches, resumable current tasks and bounded recovery.
- **Reading aids:** display-only correction, matching block geometry, optional block
  diagnostics and parse/save/failure guidance. Unchanged saves retain current correction.
- **Headless support:** account, parse, cache, native selection, complete-element/table
  copying, status, layout and upright rendering through the shared engine.

These enhancements do not write service text, overlays or reading corrections
into the PDF. See the [user guide](docs/nanodoc.md) and
[technical contracts and evidence](docs/nanodoc-selection.md).

## Current focus

### Reading reliability

| Work | Current state | Next step |
| --- | --- | --- |
| Submission feedback | A delayed submission response can leave the UI showing upload after the file has arrived. The issue is reproduced with a synthetic service. | Distinguish transfer from response waiting and correlate real-service behavior. |
| Table continuity | Reading retains shared logical table sources; grids expand only on copy. Whole-element copying joins explicitly linked page continuations, preserving logical cells and known merges. Repeated continuation headers can still appear. | Add continuation-header handling and qualify current-service results. |
| Clipboard fidelity | Native selection and complete NanoDoc blocks use the shared clipboard builder; table spans/available widths survive rich formats. | Qualify the new hover interaction and complete the receiving-app matrix. |
| Cache and login recovery | Restart, relogin, failed caches and missing tasks have synthetic/public-tool checks. Saved desktop accounts from obsolete deployments are cleared and require a new login. | Verify real providers, interrupted tasks, Windows/Linux persistence and server upload idempotency. |

### Initial release

| Order | Work | Completion condition |
| --- | --- | --- |
| 1 | Prepare public source | Review source, asset/dependency licences, endpoints and secrets; finish the deferred Git-history review before public access. |
| 2 | Qualify desktop test packages | Install and exercise native reading, saves, real login, parsing, cache recovery and copying for each advertised OS/architecture. |
| 3 | Accept production services | Rebuild against the configured production gateways and verify backend compatibility and domestic/international workflows. |
| 4 | Publish | Complete release checks and provide accepted packages, installation instructions, platform evidence and known limitations. |

Production gateways are configured in the [shared configuration module](crates/nanodoc-client/src/config.rs).
Official desktop release packages target macOS and Windows; Linux remains available
as a source build. Other inherited platform code does not establish an accepted release. NanoPDF has no configured
automatic update feed. See [delivery gates](docs/roadmap.md#delivery-gates) and
[release procedures](docs/releasing.md).

## Headline numbers

The [feature checklist](parity/acrobat-features.toml), revalidated on **2026-11-30**,
contains **850 entries**: **827 in scope** and **23 excluded**.

| Status | In scope | P0 subset |
| --- | ---: | ---: |
| Shipped | 453 | 228 |
| Partial | 108 | 21 |
| Planned | 266 | 3 |
| Total | 827 | 252 |

These are feature counts across inherited PDF scope, not a release-completion
score. “Shipped” means implementation with cited evidence, not full Acrobat
equivalence. **99 shipped entries have no listed automation tool** and need an
audit against [AGENTS.md](AGENTS.md#3-agent-control-automation-and-mcp).

Reproduce with `cargo xtask parity --json`; use `cargo xtask parity` for the
missing-tool report and `cargo xtask parity --partial` for unfinished behavior.
[Milestone counts](docs/roadmap.md#milestones) use the same checklist.

## Longer-term milestones

Work continues across inherited M0–M14 scopes; they are not sequential releases.

| Priority | Direction | Expected result |
| --- | --- | --- |
| 1 | Fidelity and stability | Independent render/text/save comparisons and fixes for malformed-input failures or wrong output. |
| 2 | Editing and fonts | More reliable text/image editing, font reuse, CJK/RTL and layout preservation. |
| 3 | OCR and conversion | Broader languages/layouts and better Office import/export against representative fixtures. |
| 4 | Professional PDF workflows | Deeper standards validation, signatures, revocation/token support, redaction verification and accessibility tagging. |
| 5 | Performance and platform polish | Measured memory/latency budgets, large-file behavior, localization, keyboard/screen-reader access and package acceptance. |

The [detailed plan](docs/roadmap.md#longer-term-priorities) describes evidence
needed for each direction. Full Acrobat parity is a longer-term goal rather than
a gate for the first reading release. No new release dates or effort estimates
are assigned.

## Progress log

The NanoDoc entries describe complete-element copying and its validation. Native
PDF milestones are tracked separately.

| Date | Delivered progress | Remaining limit |
| --- | --- | --- |
| 2026-12-01 | Desktop account restoration checks both current regional gateways after URL normalization. Obsolete-deployment credentials are discarded locally without contacting the old service; storage deletion failure cannot enable the old session. Startup notices use the saved UI language, with Simplified/Traditional Chinese translations. | Existing installed packages require rebuilding; real-provider and package acceptance remain open. |
| 2026-12-01 | Removed the duplicate NanoPDF web-page entry restored by release merge a11a6aa. Home, About and Help retain the NanoDoc website entry, with regression checks for the removed entry. | Existing installed packages require rebuilding to include this fix. |
| 2026-11-30 | Configured the domestic and international production gateways, clarified demo font provenance and retained upstream notices. | Git-history review, independent secret scanning, external source availability and transitive binary dependency notices remain open. |
| 2026-11-30 | Integrated the self-hosted macOS/Windows release workflow while preserving both branches' commit history and main's NanoDoc, font and security fixes. Adopted `com.nanopdf.NanoPDF`, the release branch's help entries and removal of Linux packaging. The NanoDoc website entry retains region routing. | Real runner signing, installation and service acceptance remain open. |
| 2026-11-30 | Removed the duplicate NanoPDF web-page entry. The desktop NanoDoc website link opens the official website; CLI/MCP exposes the same resolver as `nanodoc_website`. | Website opening requires the native client; failures prompt retry. Clear opening and retry messages. |
| 2026-11-30 | Updated the locked `curve25519-dalek` dependency from 5.0.0 to 5.1.0 for RUSTSEC-2026-0620. All four `cargo deny` checks pass, along with 143 signature tests, Clippy and the signature crate's WASM check. | Hosted Gate and package qualification remain open; existing advisory exceptions remain tracked in `deny.toml`. |
| 2026-11-27 | NanoDoc retains one source per logical table and expands grids only when copying. Shared cross-page payloads count once toward retained memory; the 32,768-slot limit applies to a requested copy. | Synthetic parser/engine/public-tool regressions cover capacity and copy errors; current-service results remain unverified. |
| 2026-11-27 | NanoDoc hover highlights every visible part of the complete copy scope, including linked table parts, and shows the hovered content type. A fixed-size button beside the hovered content copies the entire paragraph, formula or logical table, with a tooltip naming the content type; at low zoom it remains visible and clickable beyond the paper in the reading viewport. Native selection and its action bar remain available. Desktop and CLI/MCP share complete-element copying, including explicitly linked cross-page tables. | Unknown types use a generic copy-all-content action. Current-service results, installed packages and broader clipboard receiver acceptance remain open. |
| 2026-11-23–26 | Repaired macOS attribute-size queries for safe saves. | Platform and installed-package acceptance remain separate. |
| 2026-11-01–02 | Improved atomic page marks, annotation controls, image transforms, recent-file settings and macOS printing metadata. | Individual fidelity and platform limitations still apply. |
| 2026-10-23–31 | Inherited work extended lossless monochrome optimization, CJK rendering checks, export and font/resource isolation. | Independent fidelity and Office layout remain broader workstreams. |
| 2026-10-12–22 | Inherited work hardened parser/writer repairs, atomic output, editing geometry, forms, redaction and save interoperability. | Regression evidence covers specific cases, not all documents. |
| 2026-10-05–11 | Inherited work expanded signatures, printing, localization, memory handling and platform robustness. | Advanced validation, performance targets and real-platform qualification remain open. |
| 2026-09-30–10-07 | Inherited foundations established COS, encryption, page operations, viewer, editing, forms, OCR, signing and opt-in CLI/MCP/control. | Later checklist entries and current acceptance determine readiness. |

Maintenance: update the relevant capability, current work or milestone when evidence
changes. Keep public technical progress accessible; consolidate repeated test-run
logs and document-edit history. Record current element-copying outcomes and known gaps.
