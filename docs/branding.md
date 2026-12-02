# NanoPDF fork identity

Status: documentation reviewed 2026-11-30. Current release qualification is tracked
in [releasing](releasing.md).

## Product identifiers

| Surface | NanoPDF identity |
| --- | --- |
| Window, menus, About, welcome page | NanoPDF |
| Desktop / CLI | `nanopdf` / `nanopdf-cli` |
| First-party Cargo crates | `nanopdf-*` (Rust imports `nanopdf_*`) |
| macOS bundle, Freedesktop desktop entry | `com.nanopdf.NanoPDF` |
| Windows document class | `NanoPDF.Document` |
| Windows MSI UpgradeCode | `87752F3F-B7F9-530D-BEC9-FAD193589334` |
| Desktop settings / portable storage key | `nanopdf` |
| First-party environment prefix | `NANOPDF_*` |

NanoDoc service configuration uses `NANO_DOC_ACCESS_TOKEN` and `NANODOC_API_BASE`.
NanoPDF uses its own settings, recovery and installation locations.

## Authorized logo

The NanoDoc project owners provided the logo and confirmed ownership and
authorization for its use in NanoPDF on 2026-11-04. The unchanged original SVG
is included at `assets/app-icon/nanopdf.svg`.
The original vector SHA-256 is
`89199c30174558c65dc2dcf8cd2919ce640f4c2072c89e3a3e24900cab4dc9f4`.

It is used in the tab bar, welcome page, About dialog, application/document icons,
and installer background. `packaging/icons.sh` generates the raster/platform
variants. The DMG background is original layout work containing the same logo.
The asset manifest and license files record the source and project license.
No other NanoDoc assets or service terms are imported or relicensed.

## Attribution and PDF interoperability

The project preserves required attribution and readable PDF metadata:

- Copyrights, license texts, NOTICE and upstream source URLs remain accurate.
- About explicitly credits PdfCraft and its contributors.
- Existing `%PdfCraft` graphics wrappers and `PdfCraftImageCrop` markers remain
  readable; new files use NanoPDF markers. Internal PDF dictionary keys stay
  compatible.
- Vendor packages and contributor identities are not renamed.
- Root AGENTS.md/CLAUDE.md retain the upstream safety and asset policies, with
  current NanoPDF command and crate names. Inherited workflow and packaging
  recipes require the release qualification described below.

## Updates and release qualification

NanoPDF packages are distributed through
[NanoDocAI/NanoPDF Releases](https://github.com/NanoDocAI/NanoPDF/releases).
The desktop updater is inactive until an update feed is configured.

The NanoPDF release workflow builds and signs packages on project-owned macOS and
Windows runners. GitHub-hosted Linux jobs check dependencies and upload the release
draft; Linux packages are not produced. See [releasing](releasing.md) for signing
inputs and package qualification.

## Verification

Run `cargo xtask assets` to check asset identities, hashes and licences. Inspect
NanoPDF's home, About, update and Preferences surfaces in an isolated portable
session. Use only synthetic documents and permitted assets for screenshots.

Branding checks do not qualify the NanoDoc service, block copying, platform
clipboard behavior or installers. Those requirements are described in the
[element-copy contract](nanodoc-selection.md#verification) and
[release guide](releasing.md).
