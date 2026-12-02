# NanoPDF milestones and delivery plan

> **Last reviewed:** 2026-11-30 · **Last updated:** 2026-12-01
>
> **Current status:** Native text selection and its action bar work alongside NanoDoc whole-paragraph and linked-table copying. Browser OAuth, parse caching and task recovery are implemented. Real-service, clipboard-receiver and installed-package acceptance remain open.

The [roadmap](../ROADMAP.md) describes delivered capabilities, current engineering
work and longer-term directions. This page expands the technical workstreams,
milestones and release evidence. Important public progress remains available in
the roadmap and linked technical guides.
Crashes, data loss, incorrect saves and security defects take priority.

## NanoPDF reading workstream

Native text selection remains active with enhancement on or off. NanoDoc supplies
an independent full-element copy layer and view-only reading correction.

| Area | Implemented behavior | Evidence and remaining work |
| --- | --- | --- |
| Native selection | Existing visual-row, partial/cross-page selection, action-bar copy and text markup use native PDF text only. | Native drag/copy/markup regressions remain; grouping is heuristic. |
| NanoDoc blocks | Hover outlines all visible blocks in the copy scope, including linked table parts, and shows the hovered element type; the fixed-size button at the right outer edge copies an entire paragraph/logical table and remains accessible outside the paper at low zoom. Copy tooltips name the content type (table, paragraph, formula and others). Block bodies keep native drags. | Block parser/engine/public-tool/UI regressions; real-service/package acceptance pending. |
| Tables and clipboard | Whole blocks preserve known spans, blanks and available column proportions. Explicit source IDs join cross-page parts. Formats fail independently. | Receiver/backend requirements are in [platform acceptance](nanodoc-selection.md#platform-acceptance); repeated continuation headers and broad styling remain open. |
| Accounts/cache | Browser OAuth with refresh-token-only account credentials, explicit enhancement state and session access tokens, snapshot/account/gateway-scoped block results and resumable tasks. Desktop restoration rejects obsolete deployments and clears their local sign-ins. Uploads use only the file field, including retries. | Login, deployment-change, task recovery, cache reuse and confinement regressions. Real providers and Windows/Linux persistence require acceptance. |
| Website links | Home/About/Help provide one NanoDoc website entry; the duplicate NanoPDF web-page entry is removed. CLI/MCP provides `nanodoc_website` through the same resolver. | Synthetic HTTP and UI checks cover both destinations, failures and retries. Website opening requires the native client. Interface messages describe opening the website and offer a simple retry on failure. |
| Reading aids | View-only correction and optional block diagnostics; native glyph coordinates use the same view transform. | Rotation/snapshot tests and real desktop checks; installed-package acceptance remains open. |
| Resource handling | 200 MiB upload limit, bounded ZIP/results and retained memory, shared logical table sources, copy-time grid limits, classified errors. | Scoped transport/parser/engine tests; process-wide peak memory is not guaranteed by retained estimates. |

The [client](../crates/nanodoc-client/README.md) owns transport/structured parsing;
the [engine](../crates/engine/README.md#optional-nanodoc-element-copying) prepares block
quads and complete clipboard fragments. UI and automation share these methods.
Native PDF selection stays independent of NanoDoc element copying.

## Native PDF workstreams

The inherited workspace is an active part of the public plan. Its history includes
parser/writer repairs, signed and encrypted saving, safe image decoding, editing
geometry, form appearances, redaction, lossless monochrome optimization, exports
and platform behavior. The roadmap's [progress log](../ROADMAP.md#progress-log)
summarizes important outcomes, including work predating the NanoPDF fork.

- **Rendering and text:** hayro remains the rasterizer; lazy COS/lopdf inspection
  and compatibility repairs remain in use. Continue independent pixel, reading-order
  and save/reopen comparisons before deciding on renderer replacement.
- **Saving and editing:** retain unknown PDF data, signatures, permissions and
  metadata. Continue transactional edits and atomic-write checks, font/subset
  reuse, partial-text/image changes and neighboring-content preservation.
- **Forms and review:** deepen script/actions and cross-reader appearances, keeping
  field values, calculation state, threaded comments and interchange consistent.
- **Conversion and specialist tools:** extend OCR languages/layouts, Office exchange,
  standards validation, signature verification and accessibility structure editing
  against external evidence. Existing tool paths do not imply full compliance.
- **Platform quality:** measure rendering/editing memory and latency, exercise real
  printer/clipboard paths and qualify localization, keyboard and screen-reader use.

## Delivery gates

All gates below remain open. Existing code and synthetic regressions establish
specific behavior; each gate needs the stated real-service, platform or release evidence.

| Gate | Available evidence | Required before closing |
| --- | --- | --- |
| Public source | English README, user/technical guides, branding attribution and asset inventory checks; production gateway defaults. | Complete independent secret scanning, external source availability and the separately deferred Git-history review before public access. |
| Accounts | Synthetic browser OAuth, refresh, cancellation, credential rejection and callback-retry regressions. | Exercise domestic WeChat and international Google login, restoration, logout and authentication failures on each advertised desktop platform. |
| Parsing and cache | Synthetic and native UI checks for cache reuse, resumed tasks, missing/failed-task recovery and unusable results. | Confirm real-service upload idempotency, interrupted tasks, Windows/Linux recovery and production compatibility. Distinguish file transfer from submission-response waiting and correlate the reported delay. |
| Selection and clipboard | Native visual-row selection and separate complete NanoDoc block/table copying, known merged ranges and blank-cell preservation; synthetic engine/tool/UI regressions. | Complete the receiving-app/platform matrix. Record Linux RTF/TSV limits, original-width limitations and merged-table behavior. See [clipboard acceptance](nanodoc-selection.md#platform-acceptance). |
| Production services | Production gateway configuration is centralized; transport and element-copy contracts have local tests. | Rebuild and accept both sites against the production backend. Scan artifacts for obsolete deployment addresses. |
| Packages and notices | Packaging stages audited project/asset/vendor notices, with copied-byte and MSI path/size checks. | Complete hosted Gate/Release runs and install/launch/open/save/login/parse/copy tests for each advertised OS/architecture. Verify installed notices, signing, associations and uninstall behavior; finish the transitive Cargo licence-text inventory before external distribution. |
| Dependencies | Local checks and an explicit temporary advisory exception. | Confirm hosted advisory checks and resolve or explicitly track the `RUSTSEC-2026-0543` chrono exception in [deny.toml](../deny.toml). The exception is not a resolved advisory. |

The gateway constants live in [config.rs](../crates/nanodoc-client/src/config.rs).
Production gateways are configured, but the backend remains unqualified.
Desktop restoration keeps saved accounts only on a current configured gateway;
obsolete deployments require a new sign-in and their local credentials are cleared
without contacting the previous service. Git-history review remains a separate task.

## Validation and release evidence

Use the [release guide](releasing.md) for build, package, signing and notice checks.
Current source version and minimum Rust requirements come from
[Cargo.toml](../Cargo.toml); read the version with `cargo xtask version`.

- Local unit/integration tests and native control checks are scoped evidence.
  They do not replace a hosted workspace run or tests of the distributed packages.
- Real OAuth/provider and backend acceptance must be recorded separately from mocks.
  Preserve the platform, package revision, receiving application and observed limits.
- Release configuration builds macOS aarch64/x86_64 and Windows x64/ARM64 packages
  on self-hosted runners and supports reusing completed build artifacts for draft upload.
  Linux packaging is removed; FreeBSD and Web retain separate recipes. Configured
  targets still need package acceptance.
- NanoPDF has no configured automatic update feed. Manual checks do not establish
  automatic update delivery.

## Milestones

M0–M14 are inherited scope identifiers. They are not consecutive releases.
Counts are **shipped / partial / planned**, excluding `na` and `N/A`.
They describe implementation breadth, not production readiness.

| ID | Scope | S / P / T | Implemented foundation | Remaining focus |
| --- | --- | ---: | --- | --- |
| M0 | Workspace and quality gates | — | Build tooling, public capability/progress documentation, layer/asset/parity checks and opt-in manual acceptance entry points. Locked `curve25519-dalek` upgraded to 5.1.0 for RUSTSEC-2026-0620; all four `cargo deny` checks, signature tests, Clippy and scoped WASM validation pass locally. | Hosted Gate, package qualification and temporary workflow/dependency exceptions. |
| M1 | COS, parser and writer | 25 / 2 / 2 | Reading, writing, repairs, filters and encryption tests. | Hostile inputs, resource bounds, unknown-data preservation and cross-reader save fidelity. |
| M2 | Model, rendering and text | 5 / 6 / 4 | Hayro rasterization, lazy COS/lopdf inspection with compatibility repairs, model/font foundations and visual-row selection with stable blank-space/cross-page boundaries. | Independent fidelity measurements, heuristic reading order and an owner decision on renderer replacement. |
| M3 | Viewer and frontends | 62 / 8 / 6 | Native viewer and inherited Web frontend; NanoDoc OAuth/Web parsing with shared 200 MiB upload validation, snapshot/account caches, bounded recovery, whole-element copying, shared table storage with bounded expansion on copy, merged/blank table cells, snapshot-bound correction retained across unchanged saves, overlays and state feedback. Home/About/Help provide a single NanoDoc website entry. See the [reading workstream](#nanopdf-reading-workstream). | Real-provider/platform acceptance, delayed-response feedback, continuation-table headers, original widths and broader clipboard fidelity. Web code does not imply a qualified Web release. |
| M4 | Engine, history and pages | 68 / 4 / 7 | Undo/redo, atomic/incremental saves, page operations and macOS attribute-length fixes with refusal/metadata regressions. | Recovery, complex-document save/reopen, signed/encrypted preservation and independent cross-reader qualification. |
| M5 | Comments and XFDF | 48 / 7 / 6 | Annotations, replies and interchange. | Remaining cases and cross-reader appearance/geometry fidelity. |
| M6 | Forms and JavaScript | 53 / 5 / 9 | AcroForms and a bounded subset of script behavior. | Object model, actions, submission and interoperability depth. |
| M7 | Content editing | 31 / 10 / 12 | Text/image editing and related tools. | Font/subset reuse, CJK/RTL, reflow and preservation of neighboring content. |
| M8 | Security and redaction | 23 / 2 / 11 | Password protection and redaction paths with tests. | Certificate security, remaining protection features and independent redaction validation. |
| M9 | Signatures | 24 / 10 / 13 | Signing and partial timestamp/DSS/LT/LTA with caller-supplied inputs. | Timestamp configuration, online revocation, hardware tokens and automation coverage. |
| M10 | OCR, creation, export and print | 33 / 12 / 29 | Basic OCR, document creation, export and printing paths. | More OCR languages, Office fidelity and platform print acceptance. |
| M11 | Optimization and standards | 18 / 13 / 52 | Optimization and partial PDF/A support. | General Preflight, PDF/X, PDF/UA and production-print depth. |
| M12 | Accessibility and analysis | 51 / 20 / 55 | Checkers, partial tagging, compare, measurement, search and XFA tools. | Structure editing, complex-document fidelity and remaining checklist cases. |
| M13 | Automation and AI providers | 10 / 2 / 23 | Shared CLI/MCP tool table and opt-in control. | Missing-tool audit and end-to-end evidence; local AI providers remain backlog. |
| M14 | Performance and distribution | 2 / 7 / 37 | Localization, self-hosted macOS/Windows release builds with reusable artifacts, audited-notice staging and reusable Windows package checks. Unified `com.nanopdf.NanoPDF` identity; Linux remains source-only. | Memory/latency budgets, large files, RTL/accessibility, transitive notice completeness, installed notices and real packages. |

Counts were revalidated on **2026-11-30** against
[parity/acrobat-features.toml](../parity/acrobat-features.toml).
Totals and the missing-tool count live in the [summary](../ROADMAP.md#headline-numbers).
Run `cargo xtask parity --json` for totals, `cargo xtask parity --partial` for
partial entries and `cargo xtask parity` for missing-tool reports.

The reading workstream above retains NanoPDF's specific engineering progress;
the [technical reference](nanodoc-selection.md) holds full contracts and verification.

## Longer-term priorities

Choose work from current regressions and measured user needs after the delivery gates.
No calendar or agent-hour estimate is assigned.

| Order | Priority | Evidence to develop |
| --- | --- | --- |
| 1 | Fidelity and stability | Independent rendering, text-order and save/reopen comparisons; fix crashes and wrong results first. |
| 2 | Editing reliability | Font/subset handling, CJK/RTL, reflow and preservation of surrounding content and unknown PDF data. |
| 3 | OCR and conversion | Representative language/layout fixtures, Office exchange and external validators. |
| 4 | Professional workflows | Standards, signatures/revocation/tokens, redaction and accessibility tagging with end-to-end checks. |
| 5 | Performance and platform polish | Measured memory/latency budgets, large files, localization, keyboard/screen-reader access and package acceptance. |

The dated [gap assessment](gaps.md) and [target-app assessment](target-app-parity.md)
provide backlog context. Revalidate old claims and estimates before scheduling.
Full Acrobat parity and Office conversion are outside the initial reading-release gate.

## Alpha gate

The **2026-10-10** upstream assessment judged inherited core workflows alpha on macOS.
It does not qualify current NanoPDF providers, services or packages. Current release
decisions use the delivery gates above.

## Risks and decisions

- Installed system-font fallbacks are display-only. Exports and printing must not
  depend on proprietary machine fonts; published screenshots follow [AGENTS.md](../AGENTS.md).
- Self-round-trips alone do not prove interoperability, standards compliance or
  redaction safety. Independent validation remains necessary.
- A model crate, a large-page-count test or an enabled packaging target does not
  establish renderer replacement, a performance budget or platform acceptance.

## Revision history

| Date | Change |
| --- | --- |
| 2026-12-01 | Reject remembered accounts from obsolete NanoDoc deployments, clear their local credentials and require a new login without contacting the previous service. Startup notices follow the saved UI language, including Simplified/Traditional Chinese. |
| 2026-12-01 | Removed the duplicate NanoPDF web-page entry restored by the release merge; Home, About and Help retain the NanoDoc website entry. |
