# AcroForm JavaScript performance

This guide describes the form calculation path, its allocation strategy and a
reproducible synthetic workload. Measure the current build on the target machine;
engine timings alone do not establish document rendering or GUI input latency.

## Architecture

- `crates/ui-egui/src/tools/forms_ui.rs` queues `Edit::SetFieldValue` for a text commit or checkbox
  toggle. `crates/automation/src/forms.rs::form_fill` uses the same edit API.
- `crates/engine/src/session.rs::Session::apply` runs edits on a copy, preserving rollback and
  undo. `run_edit` (`crates/engine/src/edit.rs`) calls `nanopdf_forms::set_value_with` with an
  engine `JsRunner`.
- `crates/forms/src/lib.rs` validates and writes the edited value, then runs one calculation
  pass. `/CO` precedes calculated fields omitted from `/CO`. Each script sees prior writes.
  There is no dependency graph or dependency-based filtering: dynamic references and script
  side effects are evaluated on every pass.
- `crates/engine/src/js.rs::JsRunner::run` snapshots the fields, invokes `nanopdf_js::run_shared`,
  then converts changed JavaScript field states into form updates.
- `crates/js/src/lib.rs::run_shared` starts a scoped worker per script. `run_here` builds a fresh Boa
  context, installs the API, evaluates document scripts and evaluates the action. No script or
  bytecode cache is present in this AcroForm path. XFA uses a separate session implementation.
- `crates/forms/src/scripting.rs::apply_changes` applies script side effects before the next
  calculation. It rereads the field snapshot when side effects occur. Calculation results
  equal to the existing value skip value writes and appearance generation.
- Checkboxes write the field `/V` and widget `/AS`; they enter the same calculation pass as
  text edits. JavaScript exposes the export value or `Off`, and `isBoxChecked`.
- `Session::refresh_scoped` writes an incremental working revision, rereads fields and rebuilds
  the render pool. `crates/ui-egui/src/editing.rs::apply_edit` compares old/new fields and
  invalidates affected pages (including dependent fields on other pages). It does not blindly
  invalidate every page for an ordinary AcroForm fill. Rendering uses page/tile requests;
  widget appearance streams are separate from cached page rasters.

## Snapshot and update handling

`JsRunner` compares only the sparse `Outcome::changed`, using an indexed original
snapshot when needed. Empty outcomes return immediately, and unchanged writes
produce no form updates. Console and button actions use the same conversion.

Scalar widget display flags are memoized by widget reference within one edit.
Each edit creates a fresh runner; current values, read-only/required flags and
options come from the current field snapshot. This cache is local to the runner.

`nanopdf_js::run_shared` accepts an immutable shared field snapshot.
`Arc::make_mut` detaches it on the first field write, while the engine retains the
initial snapshot for comparing effects. Read-only calculations share the fields.
Each script gets a fresh context and thread; exceptions, globals and uncommitted
writes remain isolated. The borrowed `run` API is also available.

All calculation actions execute in order, including dynamic field references
and script side effects. Equal calculated values skip appearance regeneration.
Constructing field snapshots and creating isolated JavaScript contexts are part
of each calculation pass and should be included in performance measurements.

## Reproduce

Use the same compiler, build profile and machine for before/after runs. The default development
profile optimizes workspace crates at level 1 and dependencies at level 2. Build with two jobs
and a separate target directory, then run the benchmark without concurrent compilation:

```sh
CARGO_TARGET_DIR=target/acroform-benchmark cargo test -p nanopdf-engine -j 2 --features manual-tests --lib benchmarks::acroform_interaction_benchmark --no-run
CARGO_TARGET_DIR=target/acroform-benchmark cargo test -p nanopdf-engine -j 2 --features manual-tests --lib benchmarks::acroform_interaction_benchmark -- --ignored --nocapture
```

The benchmark creates a six-page, 3,129-field/190-calculation workload from contributor-original
PDF objects in memory and times five synchronous edits with `Instant`. It also checks the final
calculated chain and an independent field. Widgets overlap on page one; this is an engine stress
test, not a realistic page layout. There is no machine-dependent timing threshold in CI.

To export a synthetic fixture for a standalone comparison, set `NANOPDF_BENCH_EXPORT` to a new
filename when running the ignored benchmark. Its parent must exist; export refuses to overwrite
any existing file. The ordinary benchmark writes no PDF.

## Validation

Regression coverage includes shared-snapshot write/error/global isolation, duplicate field names,
scripted display changes with a warm cache and a fresh edit, ordered checkbox/rank calculations,
dynamic field lookup, property/value side effects, undo/save/reopen, and unchanged appearances.
The JavaScript and engine suites cover public scripting behavior.

Use `cargo test -p nanopdf-js -p nanopdf-engine -p nanopdf-forms -j 2` for the
scripting and form suites. Exercise `javascript_through_tools`, then fill, save,
reopen and render a synthetic form through the CLI to check the complete path.
Run the ignored benchmark explicitly; an ordinary suite run does not measure it.
Representative documents and native UI measurements are required to assess
real-world input latency.
