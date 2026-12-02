# egui 0.37 integration

Status: reviewed 2026-11-18. The egui 0.37 integration is implemented. This document
records the compatibility decisions and repeatable validation requirements;
current package/platform acceptance is tracked in the [roadmap](roadmap.md).

## Scope and dependency sources

The UI stack serves the native desktop and the WASM frontend, with shared PDF
commands, automation tools, document generations, undo transactions and settings.

[Cargo.toml](../Cargo.toml) and [Cargo.lock](../Cargo.lock) are the source of truth
for the egui, winit and shared Craft library revisions. The workspace patches the
egui family and winit to pinned forks; inspect the whole resolved dependency
family when updating a pin. Do not mix registry and fork copies accidentally.
See [vendor/README.md](../vendor/README.md) for vendored changes and provenance.

The native app, UI crate and web frontend enable monochrome emoji fonts. The
native app disables eframe's general system-font provider and retains the
project's explicit fallback policy. Font sources and licences are recorded in
[ATTRIBUTION.toml](../ATTRIBUTION.toml).

## Lifecycle and rendering decisions

- Keep the existing `eframe::App` hooks. Background queues, recovery, file watching
  and control-request admission must keep progressing when a window is hidden.
- A repeated layout pass must not execute a command or create an undo step twice.
  Use command/document identity rather than treating a pass index as a frame clock.
- Input-dependent scrolling and zooming use the current UI pass. Keep document
  motion separate from egui widget kinetic scrolling so deltas are applied once.
- Rendering and texture uploads are scoped to document/render generations. A
  discarded layout pass must not lose the first valid page texture or duplicate
  a whole-image upload in the final output.
- Preserve bounded upload work, hidden-tab suspension, GPU surface-size checks,
  explicit renderer selection and the OpenGL initialization fallback.

## Panels and accessibility

The current UI uses shared Tools/inspector side panes and a fixed navigation rail
in [side_panels.rs](../crates/ui-egui/src/panels/side_panels.rs).

Validate panel visibility, rail selection, Read mode, resize boundaries,
persistence, F4/Shift+F4 and clipping on both panel sides. Persisted widget IDs
must remain stable; accessible names stay logical and describe the actual
control. Pane and splitter roles must remain available through AccessKit and
the opt-in UI control channel. F6 pane cycling and full RTL edge mirroring remain
unqualified in the recorded integration evidence.

## Screenshot and control requests

Screenshot capture is asynchronous. Each admitted request owns its completion
slot, deadline, viewport geometry and document/dialog epoch. Complete or cancel
it once; a late callback must not write a file or send another reply. Resize,
DPI and zoom changes require matching capture geometry or a bounded retry.

[The capture implementation](../crates/ui-egui/src/control/screenshot.rs) limits
pending requests to four, individual image buffers to 128 MiB and aggregate
reserved images to 256 MiB. Encoding work has separate limits. Test overflow,
timeout, cancellation, shutdown, region bounds and release of reservations.

Queued input in a hidden window needs a UI paint to be consumed. Keep the control
channel opt-in, loopback-only and authenticated; screenshot support does not
change those rules. See [AGENTS.md](../AGENTS.md).

## Text, fonts, input and clipboard

- Translation catalogs, copied text and AccessKit labels stay in logical order.
  Native bidi handles painting; do not reorder catalog text again. Explicit RTL
  direction remains necessary for labels with mixed Latin/Arabic content.
- Preserve script fallback baselines and the attributed embedded-font graph.
  `NANOPDF_SYSTEM_FONTS=0` must continue to work for published screenshots.
- Preserve grapheme-safe caret/deletion and UTF-8 byte boundaries for surrounding
  text. Test IME deletion-only batches, preedit exclusion, focus changes,
  passwords, stale events and bounded long selections.
- Preserve non-Latin shortcuts, modifier-release ordering and held-key behavior.
  A copy/paste shortcut alone does not establish general key-state correctness.
- The document owns its fling policy. Unknown wheel sources on non-macOS
  platforms retain their supported behavior; macOS momentum must not glide twice.
- Test ordinary clipboard and PRIMARY separately. Slow, oversized or cancelled
  transfers must not block the event loop. Do not add a second regular Wayland
  data device. Clipboard platform evidence is recorded in
  [NanoDoc clipboard compatibility](nanodoc-selection.md#platform-acceptance).

## Reproducible validation

Use synthetic fixtures and record the source revision, lockfile hash, resolved
features, OS/architecture, renderer, GPU/driver, DPI and selected test results.
Headless tests do not qualify native IME, focus, clipboard receivers or GPU
presentation. The following source suites cover the main regression boundaries:

| Area | Source and required behavior |
|---|---|
| Control lifecycle | [lifecycle_tests.rs](../crates/ui-egui/src/control/lifecycle_tests.rs): accepted-frame counting, timeouts, cancellation and capture-budget release. |
| Real UI control | [control.rs](../crates/ui-egui/tests/it/control.rs): window/region capture, injected input and scroll/zoom behavior. |
| Panels | [side_panels.rs](../crates/ui-egui/tests/it/side_panels.rs): visibility, layout, resize handles and persistence. |
| Viewer | [viewer.rs](../crates/ui-egui/tests/it/viewer.rs): scrolling, selection, zoom and document state. |
| Language | [i18n tests](../crates/ui-egui/src/i18n/tests.rs): logical Arabic catalogs and translation behavior. |
| Startup | [Windows renderer notes](windows-renderer-startup.md): initialization errors return cleanly and allow the OpenGL fallback. |

Run scoped tests/Clippy for the affected crates, formatting, layers, assets,
licence and parity checks. A UI dependency update also requires the WASM build
and hosted workspace CI. See [development](development.md) for prerequisites and
commands. Verify selected test counts; a filter selecting zero tests is not a pass.

Native acceptance must cover window controls and restore, mixed DPI, hidden-window
control, clipboard, IME, scrolling and shortcuts on every advertised platform.
For Web, exercise both Chromium and Firefox, including non-Latin shortcuts and
image paste. FreeBSD and other optional platforms need their own runtime evidence
before support is claimed.

## Performance protocol

Measure a baseline and candidate on the same quiet machine, with the same
fixtures, profile, renderer, DPI and font inputs. Alternate their order and
retain raw samples. Use at least 20 warm-up frames and 1,000 measured frames for
frame distributions, 10 warmups/30 timed operations and 20 fresh startup processes.
Include a 500-page document and a large comment list; test open/first frame,
zoom, scroll, save/reopen, idle CPU, RSS and texture uploads.

The retained acceptance targets below are **targets to measure**, not achieved
results. Stricter existing budgets take precedence.

| Metric | Candidate relative to baseline |
|---|---|
| Frame median / p95 / p99 | At most 1.05 / 1.10 / 1.15 times baseline |
| Peak RSS | At most 1.10 times baseline |
| Idle | At most 1% of one core; no repaints after three seconds once settled |
| Texture bytes/frame | At most 1.05 times baseline plus 1 MiB |
| Open/first frame and operation latency | Median at most 1.05; p95 at most 1.10 times baseline |

If baseline medians vary by more than 3%, repeat on a quieter machine. Investigate
failed targets instead of changing thresholds to match the result. Test-only
instrumentation must not alter product behavior.
