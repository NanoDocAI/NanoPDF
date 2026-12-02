# PDF processing behavior and limits

The engine exposes PDF editing and optimization through the desktop UI and
headless automation. The [feature checklist](../parity/acrobat-features.toml)
records per-feature status and regression evidence. Platform and package
acceptance use the [release gates](roadmap.md#delivery-gates).

## Page backdrops

Backdrop detection shares a strict 64 KiB decoding budget across content streams,
including intermediate filter outputs, and caps content-stream entries. A fill
stream executed more than once on the page is ambiguous and stays untouched.

See [backdrop detection](../crates/edit/src/backdrop.rs),
[synthetic regressions](../crates/edit/src/backdrop_tests.rs) and
[automation coverage](../crates/automation/tests/it/backdrop.rs).

## Monochrome images

The optimizer supports lossless CCITT Group 4 and JBIG2 encoding, including JBIG2
generic and exact-copy symbol coding. It does not use lossy symbol substitution.
Independent-decoder qualification on representative documents is required for
interoperability claims.

Downsampling preserves Indexed/custom color-space images when polarity cannot
be established. Such images can be recompressed losslessly while retaining their
resolution. A local two-by-two patch of mixed output samples conservatively
preserves the source image, even when white margins dominate it.

See the [optimizer contract](../crates/optimize/README.md),
[image implementation](../crates/optimize/src/images.rs) and
[JBIG2 render checks](../crates/render/tests/it/jbig2_invariants.rs).

## Text alignment

Existing PDF text supports whole-paragraph alignment. The UI disables alignment
for a partial text selection, and the editing API refuses per-row alignment
intent before mutation. Added text supports independently persisted row
alignments. See [text editing](editing-existing-text.md) for the current editing
contract and fidelity limits.

## Validation

Use synthetic fixtures to exercise the relevant edit or optimization through
the CLI, save and reopen the result, and inspect `page_render` output. Compare
encoded images with independent decoders. Scoped tests establish regression
coverage; native GUI, receiving-application and installed-package acceptance
require their own checks.
