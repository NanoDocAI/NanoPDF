# Releasing NanoPDF

[The NanoPDF release workflow](../.github/workflows/release.yml) runs on pushes
to `release` and on manual dispatch. macOS and Windows use NanoPDF's self-hosted
runners. Packages are distributed through
[NanoPDF GitHub Releases](https://github.com/NanoDocAI/NanoPDF/releases).

Package names use `nanopdf-<version>-<platform>-<arch>.<ext>`. The macOS bundle
and Freedesktop desktop entry use `com.nanopdf.NanoPDF`.
The workflow creates a draft for maintainer review. The desktop app has no automatic update feed.

Builds default to the regional NanoDoc production gateways in
[config.rs](../crates/nanodoc-client/src/config.rs). Before production
distribution, rebuild and validate signing,
package installation, real-provider sign-in and parsing.
Review source, documentation and Git history before making the repository public.

## NanoPDF version numbering

The `[workspace.package].version` field in the root [Cargo.toml](../Cargo.toml)
is the source of truth for the app, internal crates and default package version.
Read the current version with `cargo xtask version`. Use
`cargo xtask version set <version>` to update it together with internal dependency
pins and `Cargo.lock`. Current-version documentation links here or to the manifest;
package examples use `<version>` placeholders, so version bumps need no prose edits.

Increment the patch number for fixes and the minor number for a feature release;
append `-rc.1`, `-rc.2`, etc. for release candidates. Versions do not increase
automatically when code is merged into `release`. A manual workflow's version
override applies only to that build, not to the repository's committed version.
Keep the package version and Release tag aligned (`<version>` → `v<version>`); an existing
draft of that version can be updated, but a published version requires a new number.

## Cutting a release

1. **Bump the version** on `main`. Read the current version with `cargo xtask version`,
   then run `cargo xtask version set <version>` with the chosen release version.
   This updates the root manifest, internal dependency pins and `Cargo.lock`.
   Commit the version change through the normal review flow.
2. **Merge `main` into `release`** (or fast-forward it) and push. The workflow starts by itself.
3. **Wait for the draft.** When every job has finished (notarization is the slow part), the
   Releases page has a draft `NanoPDF v<version>` targeting the pushed commit, with every artifact
   and `SHA256SUMS.txt`. The notes are generated from the merged PRs.
4. **Check it.** Download the installers and verify their signatures and installation behavior.
   macOS and Windows signing must succeed before the workflow creates a draft.
5. **Publish** the draft in the GitHub UI. The workflow has already created and verified
   the `v<version>` tag before collecting packages. Versions with a pre-release suffix
   (`-rc.1`) are marked as pre-releases.

Retrying the same commit and version can replace an existing draft's assets.
Once the tag exists, a different commit requires a new version: the workflow refuses
to move a tag or upload packages from a different commit under it. Once the draft is
published, the workflow refuses to replace its assets, so bump the version first.

**Test runs:** *Actions ▸ Release ▸ Run workflow* accepts an optional `version`
override for that run. Use a distinct pre-release version for test packages.
The selected branch must be allowed to use the repository’s `release` environment.
A successful manual run also creates a Release draft.

**Reuse existing packages:** manual dispatch also accepts `source_run_id` and a
required `version`. The source must be a completed run of this repository's Release
workflow with all four `release-macos-aarch64`, `release-macos-x86_64`,
`release-windows-x64` and `release-windows-arm64` artifacts still available.
The existing `v<version>` tag must point to that run's source commit. This mode skips
dependency checks and builds, downloads the four artifacts, computes checksums and
creates or updates the draft. The source run may have failed during draft upload;
it does not need an overall successful conclusion if all four packages are available.

## Licence documents in packages

The packaging scripts copy every audited document in `LICENSES.toml` into a
`licenses/` directory, preserving the mapped paths, original copyright notices
and full texts. The directory also contains `ATTRIBUTION.md` and `LICENSES.toml`.
This includes the repository fonts, egui's embedded fonts, Lucide, CMap data and
the listed vendor notices. Optional craft-font notices and OCR model notices
continue to travel through their existing packaging steps.

The directory is at `NanoPDF.app/Contents/Resources/licenses` on macOS,
beside the executables in Windows MSI/portable packages and CLI archives, and
under `share/doc/nanopdf/licenses` in the FreeBSD tarball. The web archive includes it at its root.

Staging validates the source inventory and checks the copied bytes. Missing or
altered documents stop packaging; an existing destination is rejected to avoid
mixing notices from different builds. To verify an unpacked package against the
same source revision, run:

```sh
cargo xtask license-check --check /absolute/path/to/extracted/licenses
```

For a custom packaging route, create its parent directory and run
`cargo xtask license-check --stage /absolute/path/to/new/licenses` before archiving
or signing. Windows packaging also checks the compiled MSI's licence paths and
file sizes. Test an actual installation and its installed licence files on Windows.

**Coverage limit:** this inventory covers the audited project, asset and vendor
documents. It is not a complete licence-text inventory of the transitive Cargo
graph. That review remains a distribution gate; `cargo deny` checking SPDX licence
acceptability does not establish that the required notices accompany a binary.
Public test packages and website downloads need the same notice review as releases.

### Windows package verification

On the build machine, run `cargo xtask windows-check-kit NEW_DIRECTORY` to export
the current audited document and OCR model hashes with standalone scripts. Copy
the directory to a writable local directory on Windows and add exactly one MSI
and one `*-portable.zip` from the same build and architecture. The packages must
match the source inventory used to generate the hashes. Run `run-checks.cmd` after
extracting the files; no source checkout, Rust, Git or WiX is needed on Windows.
The scripts support Windows PowerShell 5.1 or PowerShell 7.

The default mode checks MSI metadata, extracts both formats, verifies source-based
hashes, compares MSI/ZIP contents and runs the packaged CLI. It does not install
the application. On a clean test VM, `run-checks.cmd -InstallAndUninstall` additionally
checks a real per-user installation and removes that test installation afterward.
Reports and logs stay under `results/`. Use `-RequireSigned` only for signed builds.

Generate a new kit when the source licence inventory or model inputs change. This
kit does not certify transitive dependency notice completeness or compare optional
craft-font notices against their external build input. Real Windows execution and
GUI/login/clipboard acceptance remain required. Preserve `results/*/report.json`
and the logs for failed steps; review local paths and other private data before
sharing them. Generated verification directories, packages and results stay outside
version control.

## Packaging formats

The release workflow produces the desktop packages listed below. Windows x86,
FreeBSD and Web have separate packaging recipes.

| Platform | Artifacts | Built on |
|---|---|---|
| macOS 11+ (Apple silicon) | `nanopdf-<v>-macos-aarch64.dmg`, `nanopdf-cli-<v>-macos-aarch64.zip` | `mac-arm64` (`x5`) |
| macOS 11+ (Intel) | `nanopdf-<v>-macos-x86_64.dmg`, `nanopdf-cli-<v>-macos-x86_64.zip` | `mac-arm64` (`x5`) |
| Windows 10+ x64 | `nanopdf-<v>-windows-x64.msi`, `nanopdf-<v>-windows-x64-portable.zip` | `win-x64` |
| Windows 11 on ARM64 | `nanopdf-<v>-windows-arm64.msi`, `nanopdf-<v>-windows-arm64-portable.zip` | `win-x64` (cross-compiled) |

The ARM64 Windows build is cross-compiled on the x64 runner, so signing and WiX work as for the
other Windows builds; `.github/workflows/windows-arm64.yml` installs and runs it on ARM64 hardware.

Every binary reports its version (`nanopdf --version`, `nanopdf-cli --version`, *Help ▸ About*).
The workflow sets `NANOPDF_BUILD_SHA` and `NANOPDF_BUILD_DATE` (`packaging/env.sh` fills them in
for local builds): the commit is recorded in the macOS `Info.plist` (`NanoPDFBuildCommit`) and the
date in the AppStream metadata. The binaries don't embed the commit yet.

**Fonts:** every job checks out [craft-fonts](https://github.com/storytold/craft-fonts) at the commit
pinned in `release.yml` and builds with `CRAFT_FONTS_DIR` and `CRAFT_FONTS_REQUIRED=1`, so releases
embed its Japanese fonts and fail rather than ship without them (`AGENTS.md` §1.4). Bump the pin
deliberately.

**OCR models:** desktop packaging stages the Scan & OCR models (#103).
The packaging scripts call `stage_models` (`packaging/env.sh`; `package.ps1` on Windows), which runs `cargo xtask models` to fetch every `kind = "model"` file in `ATTRIBUTION.toml` and verify its SHA-256.
The current detection and recognition files are `text-detection.onnx` and `text-recognition.onnx`.
Each model ships with its licence text and the directory's `ATTRIBUTION.txt`, so packaging needs the network.

Runtime discovery prefers a complete ONNX detection/recognition pair within each directory, then a complete `text-detection.rten` / `text-recognition.rten` pair.
An incomplete ONNX update can therefore use an intact RTEN pair in the same directory.
Discovery never combines model formats or files from different directories.
Directory precedence stays the same: `$NANOPDF_MODELS`, the release-package locations beside the executable, then the source tree's `assets/models/`.
The first directory with a complete supported pair wins, including when a directory containing RTEN models precedes one containing ONNX models.

The release-package locations are `models\` beside `nanopdf.exe` (MSI, portable zip), `NanoPDF.app/Contents/Resources/models` (macOS), and `share/nanopdf/models` beside `bin/` (FreeBSD).
The web build does not include these models, and OCR remains limited to the Latin alphabet without accents.

### macOS

Both macOS release jobs run on the ARM64 runner: the Apple silicon job builds natively,
and the Intel job cross-compiles for `x86_64-apple-darwin`.
Each uses `packaging/macos/package.sh` to assemble
`NanoPDF.app` from `Info.plist.in` (bundle id `com.nanopdf.NanoPDF`, macOS 11+, PDF declared
as a document type with rank Alternate, so NanoPDF is offered under Open With without taking over
from Preview). Files opened from Finder arrive as Apple events, which
`apps/nanopdf/src/apple_events.rs` receives.

- **Signing** uses the hardened runtime and a secure timestamp, executable first, then the bundle.
  The release runner uses the Developer ID Application identity in its login keychain.
- **Notarization:** the app is zipped and sent with `xcrun notarytool submit --wait`, the ticket is
  stapled, and the result is checked with `codesign --verify`, `stapler validate` and `spctl`. The
  app ships on a drag-to-Applications DMG, which is signed and notarized too.
  Its Finder window (background, icon size and positions) comes from
  [`packaging/macos/dmg/`](../packaging/macos/dmg/README.md), and its volume is named `NanoPDF`
  without the version, which the window's background needs; the DMG file name keeps the version.
- **CLI:** `nanopdf-cli` is signed and notarized as a zip. A bare executable can't hold a stapled
  ticket, so Gatekeeper looks it up online the first time a downloaded copy runs.

Without certificates (locally) the script signs ad-hoc and skips notarization:

```sh
packaging/macos/package.sh --arch aarch64     # quicker, host-only; --arch universal needs both targets
```

### Windows

`packaging/windows/package.ps1 -Arch x64|x86|arm64` builds with `-C target-feature=+crt-static`, so
neither the MSI nor the portable zip needs the Visual C++ redistributable.

- Before packaging, it reads both executables' PE headers: the machine type must match `-Arch`, and
  `nanopdf.exe` must be a GUI-subsystem program (no console window, #57) while `nanopdf-cli.exe`
  stays a console program.
- `nanopdf.wxs` (WiX v5) is a dual-scope package (per-user by default into
  `%LOCALAPPDATA%\Programs\NanoDoc\NanoPDF`, per-machine into `Program Files\NanoDoc\NanoPDF` (`Program Files (x86)` for the 32-bit build),
  see `packaging/windows/INSTALLATION.md`) with a Start Menu shortcut, a
  desktop shortcut (on by default) and an App Paths entry. Both shortcuts are plain links to
  `nanopdf.exe`, not advertised MSI shortcuts (#107, #143). The MSI version is the numeric `X.Y.Z`
  (MSI has no pre-release field), and same-version upgrades are allowed so release candidates replace
  each other. Icon ids end in `.ico` or `.exe` (Windows Installer requires it); packaging-lint checks
  this.
- `installer-ui.wxs` supplies native welcome, maintenance, progress, files-in-use and outcome
  dialogs. Full UI confirms success with Finish; failures and cancellations have distinct messages.
  The welcome dialog has a "Create a desktop shortcut" checkbox and an "Edit with NanoPDF"
  right-click menu checkbox, both ticked by default. `/qn` and `/qb` stay unattended and create
  both unless `INSTALLDESKTOPSHORTCUT=0` or `INSTALLPDFCONTEXTMENU=0` is passed;
  `INSTALLIMAGECONTEXTMENU=0` (no checkbox) leaves out the image menu. An update (the launcher runs
  `msiexec /passive` with no properties) keeps the desktop shortcut only if `NanoPDF.lnk` is still
  on the all-users desktop, so deleting it once keeps it away (#1058), and keeps each menu only if
  its key path is still in HKLM (#305). Both are AppSearch results read before the old version is
  removed. A value given on the command line wins.
- The PDF right-click entry (#682) is a classic verb under
  `HKLM\Software\Classes\SystemFileAssociations\.pdf\shell\NanoPDF.Edit`, so it shows whichever app
  is the default for `.pdf` and never changes that default. Several selected PDFs (up to 15, the
  limit for a `Document` verb) start one `nanopdf.exe "<file>"` each, and the single-instance
  hand-off opens them as tabs. On Windows 11 it is under "Show more options"; a first-level entry
  needs an `IExplorerCommand` handler and package identity (a sparse MSIX package), which the MSI
  doesn't have.
- The image right-click entry (#190) is the same kind of verb, `NanoPDF.CreatePdf`, for ten image
  types, in its own optional component (`NanoPdfImageContextMenu`). `MajorUpgrade`
  uses `afterInstallValidate` sequencing, which `test-msi.ps1` checks.
- `test-msi.ps1 <file.msi>` checks the compiled shortcut, context-menu and dialog tables, and
  evaluates the first-install and update conditions of the desktop shortcut and both menus. Packaging
  runs it in a child process before signing, so the MSI isn't held open when signtool runs. The ARM64 install
  smoke test checks that both all-users shortcuts point at the installed `nanopdf.exe` and are
  removed on uninstall, and that `INSTALLDESKTOPSHORTCUT=0` skips the desktop one.
- The portable zip holds both executables, the README, the licences, the OFL licence of each
  embedded craft-fonts family, and `portable.txt`. That marker beside `nanopdf.exe` keeps the
  settings, logs, crash recovery and new digital IDs in `NanoPDFData\` next to the exe instead of
  `%APPDATA%` and `%LOCALAPPDATA%` (`crates/ui-egui/src/platform/portable.rs`). The MSI carries the same
  OFL notices; `-SkipBuild` requires `CRAFT_FONTS_DIR` so they can be staged, or
  `-BuiltWithoutCraftFonts` for binaries built without that input, and `test-msi.ps1` checks that
  the compiled MSI has OFL notice rows when expected (and none for a no-font build).
  Before either package is created, `font-notices.ps1` validates every declared OFL notice in
  `fonts/manifest.txt` and the native `fonts/simplified-chinese-manifest.txt` when present
  (required when `CRAFT_FONTS_REQUIRED` is set). Missing or empty family notices fail packaging;
  one family's notice cannot cover another. The check conservatively includes declared faces
  omitted by build-time size caps. `test-font-notices.ps1` exercises these failures in CI.
  The supplied checkout must match the existing binaries when using `-SkipBuild`.
  That presence check does not establish byte-for-byte payload or installation coverage;
  final package qualification still checks all notices against the staged files.
- **Signing:** `packaging/windows/sign.ps1` signs both executables and the MSI with `signtool`
  (SHA-256, RFC 3161 timestamp) and verifies each result. The release runner
  selects its local certificate by thumbprint from `CurrentUser\My` and uses
  Sectigo RFC 3161 for timestamps. `WINDOWS_TIMESTAMP_URL` overrides the
  timestamp server for manual packaging. Local packaging also supports PFX
  and Azure Trusted Signing.

Locally: `dotnet tool install -g wix --version 5.0.2`, then `pwsh packaging/windows/package.ps1 -Arch x64`.

### FreeBSD

GitHub has no FreeBSD runners, so the `freebsd` job runs `packaging/freebsd/package.sh` in a FreeBSD
VM with the packages from `.github/workflows/freebsd.yml`. The tarball is a `/usr/local`-style tree
with a Freedesktop desktop entry, metainfo and icons. Verify the tarball against `SHA256SUMS.txt`.

### Web

`packaging/web/package.sh` runs `trunk build --release` in `apps/nanopdf-web` and zips the site
with sample `_headers` and `.htaccess` files. Hosting (MIME types, compression, caching, iframes) is
covered in [`packaging/web/README.md`](../packaging/web/README.md).

## Release environment

Configure **Settings ▸ Environments ▸ release** in `NanoDocAI/NanoPDF`. The jobs
that build packages and create the draft use this environment.

| Type | Setting | Purpose |
|---|---|---|
| Variable | `MACOS_SIGN_IDENTITY` | Developer ID Application identity available to the macOS runner user. |
| Variable | `WINDOWS_CERT_SHA1` | Thumbprint of the code-signing certificate available to the Windows runner user. |
| Secret | `MAC_KEYCHAIN_PASSWORD` | Unlocks the macOS runner’s login keychain if it is locked. |
| Secret | `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` | Apple notarization account, app-specific password and team ID. |

The mac-arm64 runner needs the Developer ID Application identity and its private key.
Both macOS jobs use the `x5` runner label. The Intel job cross-compiles for `x86_64-apple-darwin`.

The Windows runner needs PowerShell 7, WiX, the Windows SDK and x64/ARM64 MSVC
tools. Verify unattended eToken signing as the runner user. GitHub grants the
final draft job `contents: write` through its job token.

## Checks

`.github/workflows/packaging-lint.yml` runs on changes to `packaging/` and the workflows: actionlint, shellcheck,
a PowerShell parse, xmllint (WiX, plist, MIME), `desktop-file-validate`, `appstreamcli validate`, and
the MSI icon-id check. The FreeBSD and Windows ARM64 workflows also exercise their packaging before a
release does.

## Scanner detections

Antivirus and reputation scanners sometimes flag a released file. Check the facts before you change
code or answer publicly. An upstream example is [issue #747](https://github.com/storytold/pdfcraft/issues/747),
a match of the `CobaltStrikeBeacon` family rule.

1. **Confirm the file is the release.** Compare its SHA-256 with `SHA256SUMS.txt` on the GitHub
   Release. Only a file whose hash matches the release says anything about that release.
2. **Record the signature.** `packaging/windows/security-audit.ps1` prints the Authenticode status:
   - `Valid`: the signature verifies.
   - `NotSigned`: no signature, as in developer and test builds. Not evidence of compromise by itself.
   - `HashMismatch`: the file changed after it was signed. Investigate.
   - `NotTrusted` or `UnknownError`: a signature exists but did not validate on this machine. Compare
     the signer and the hash with the release.
3. **Extract the payloads without running them.** Scan the executables inside the MSI and the
   portable zip, not only the outer installer. `7z x -oDIR nanopdf-<version>-windows-x64.msi`
   extracts them. The payload names are WiX-internal, so tell the executables apart by their file
   type. Don't install or run the MSI or the extracted files.
4. **Scan with YARA and keep every match.** Use your own copies of YARA and the rule. NanoPDF
   bundles neither, and the helper never runs in the app, the installer or CI:

   ```powershell
   pwsh packaging/windows/security-audit.ps1 -Path .\nanopdf.exe, .\nanopdf-cli.exe -YaraExe C:\tools\yara64.exe -YaraRule C:\rules\CobaltStrikeBeacon.yar
   ```

   The output lists each matched identifier with its offset, and the SHA-256 of the rule file.
   Record where the rule came from and its revision. For CAPEv2's `CobaltStrikeBeacon` rule, that is
   the commit that last changed `data/yara/CAPE/CobaltStrikeBeacon.yar`.
5. **Find the condition branch.** Family rules usually have alternative branches, such as
   `all of ($x*) or 2 of ($a*) or ...`. Copy the rule, make one rule per branch with only the strings
   it uses, and scan again to see which branch fired.
6. **Interpret with care.** A match on generic repeated-byte patterns says much less than a match on
   distinctive code or strings, and it does not show that the software belongs to the family. Rules
   change too: CAPEv2 commit `9b599185` (2024-12-05) lengthened this rule's two repeated-byte patterns
   from 4 to 16 bytes to reduce false positives, so an older rule revision can match files that the
   current one does not. Don't alter NanoPDF's binaries to change a scanner's result. That changes
   nothing about the software.
7. **Report.** To the scanner, send the file's SHA-256, the release URL, the rule name and revision,
   and the matched identifiers and offsets. Report NanoPDF problems at
   <https://github.com/NanoDocAI/NanoPDF/issues> with the same facts.
