# Windows renderer startup errors and the OpenGL fallback

## Startup behavior

Auto startup tries the GPU renderer and can retry with OpenGL when renderer
initialization returns an error. `RenderState::create` guards renderer creation
with `winit::catch_errors` and returns `WgpuError::CreateRenderer` to the app.
This allows the retry before an application window is created.

A DX12 shader compiler failure can include `0x80070057` and an
`egui_pipeline` validation error in the log. The fallback handles initialization
failure; it does not repair the driver's shader compilation.
Explicit `NANOPDF_RENDERER=wgpu` disables the retry, while
`NANOPDF_RENDERER=gl` selects OpenGL directly. See
[renderer configuration](development.md#environment-variables).

## Regression validation

`pipeline_creation_error_is_returned_and_device_remains_usable` invokes the real
constructor on a GPU device with sample counts `[3, 1, 3, 1]`. Three is invalid;
each error must return, and each subsequent valid initialization must succeed.
This checks error propagation and device reuse.

```powershell
$env:NANOPDF_TEST_REQUIRE_GPU = '1'
$env:WGPU_BACKEND = 'vulkan'
cargo test --locked -p nanopdf pipeline_creation_error_is_returned_and_device_remains_usable -- --nocapture
```

An ordinary run reports an unavailable GPU branch as skipped.
`NANOPDF_TEST_REQUIRE_GPU` makes that condition fail. A skipped branch provides
no GPU execution evidence.

## Native acceptance

Run startup acceptance with `NANOPDF_RENDERER` and `WGPU_BACKEND` unset. Record
the executable hash, architecture, Windows version, adapters and driver versions.
For a failed GPU initialization, confirm that the log reports
`Starting with OpenGL instead` and `renderer: OpenGL (glow)` and that the window
and PDF contents display.

Exercise page changes, 150% zoom, repeated opens and a nonexistent-file error
while keeping open documents intact. Include synthetic filenames containing
Chinese, spaces, `&`, parentheses and `#`. Check the installed shortcut and PDF
file association as well as direct executable startup. Repeat on each supported
architecture; one host does not qualify other GPU drivers or platforms.

## Windows confinement fixtures

The `hostile_args` fixture records whether its planted symbolic link was created.
The link path is tested only when the fixture exists, and creation failure is
explicitly reported. Other traversal and absolute-path attempts run independently.
A skipped link case provides no symbolic-link confinement evidence.
