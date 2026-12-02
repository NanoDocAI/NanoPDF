# Windows clipboard inspection and regression checks

These contributor-original helpers are licensed under MIT OR Apache-2.0, like
the project. They do not install dependencies, access a network or modify the
system clipboard. Run them with PowerShell 7.

## Offline validator checks

```powershell
pwsh -NoProfile -File .\packaging\windows\test-clipboard-validation.ps1
```

This runs on Windows, macOS or Linux using only synthetic in-memory bytes. It
checks a complete 5x4 reference and rejects stale Unicode text, an RTF document
without a table, changed HTML cells and truncated TSV. It also rejects missing
formats, malformed encodings, incomplete references and invalid CF_HTML data.
It does not qualify the Win32 read boundary or a receiving application.

## Read actual Windows clipboard data

After copying in NanoPDF, run:

```powershell
pwsh -NoProfile -File .\packaging\windows\read-clipboard.ps1
```

Without a reference, the output explicitly says `content_verified: false` and
`validation_scope: format-inspection-only`. Presence, encoding and format counts
alone cannot sign off content. `CF_TEXT` is checked for presence and termination;
its code-page substitutions do not supersede `CF_UNICODETEXT`.

For strict verification, supply an independently reviewed JSON reference with
four string fields: `plain_text`, `html`, `rtf`, `tsv`. A matching headless copy
tool result already has these fields; preserve the same selection and inspect
the reference against its source before using it. Do not generate this reference
from the clipboard being tested. Clipboard/header metadata must not replace the
actual HTML fragment in the `html` field.

```powershell
pwsh -NoProfile -File .\packaging\windows\read-clipboard.ps1 `
  -ExpectedPayload .\expected-full-table.json -ExpectTable `
  -OutFile .\clipboard-strict-01.json
```

All four representations must match completely and case-sensitively, including
empty cells, Unicode, quoting and in-cell line breaks. Only plain-text LF is
normalized to Windows CRLF. `-ExpectTable` additionally requires 5 HTML rows and
20 cells, plus 5 RTF row definitions and 20 cell controls. It refuses to run
without a reference. Partial or prose selections use `-ExpectedPayload` without
`-ExpectTable`. This is an exact NanoPDF payload check, not a general equivalence
test for arbitrary HTML/RTF writers.

The normal successful five-format bundle is required. Expected rich-format
degradation, such as RTF exceeding 63 columns, requires a separate diagnostic
test and is not accepted by this helper. `-IncludeContent` explicitly includes
the clipboard body in the local report; otherwise only metadata is recorded.
Existing output files are never overwritten. Take screenshots after readback.

## Opt-in Windows system integration regression

```powershell
cargo test --locked -p nanopdf-ui-egui --lib -j 2 `
  os_clipboard::windows::tests::system_api_reads_every_format_and_replacement_removes_old_formats `
  -- --ignored --exact --test-threads=1
```

This separate Rust test **replaces the system clipboard** with synthetic data.
It reads and compares Unicode/ANSI text, CF_HTML, RTF and TSV bytes, including
empty cells, quoted/multiline TSV and supplementary Unicode. It then verifies
that a plain-text replacement removes all previous rich formats. Run before
manual copying and record the tested build identity with the result.

The 2026-11-10 Windows acceptance report already records a passing independent
production-module TSV harness and user-confirmed M01–M09. These helpers close
repeatability gaps; they do not require repeating those manual cases or extend
the acceptance to an installer, Linux GNOME/KDE or other architectures.
