# NanoDoc reading guide

NanoDoc adds optional recognition of complete paragraphs and tables. Native PDF
selection and annotation tools stay available whether enhancement is on or off.

## Enable enhancement

1. Open a saved PDF and click the NanoDoc toolbar icon between Select and Hand.
2. Sign in using the region-selected WeChat or Google browser flow.
3. Enable enhancement to submit the current saved snapshot. The status bar reports
   preparation, upload, parsing and result download; cached block results are reused.

Unsaved, encrypted and dynamic XFA documents are not uploaded. Edits invalidate parsed
blocks; save, then right-click NanoDoc and choose **Reparse current file**.
Signing out or disabling enhancement hides its blocks and copy buttons.
After a service environment change, NanoPDF clears a saved sign-in whose gateway
is no longer configured and asks you to sign in again. Accounts on either current
regional gateway stay signed in across restarts.

## Two ways to copy

- **Select native text:** drag normally, then use the existing selection action bar
  or Copy shortcut. Copy includes only the selected text. Comment, highlight,
  underline, strikeout and replace-text actions keep their existing behavior.
- **Copy a complete NanoDoc element:** hover a recognized block, then click its
  copy icon outside its right edge, aligned with the top. This copies the entire
  paragraph or logical table. Explicitly linked cross-page
  table parts are copied together and highlighted together on every visible page.
  Only the hovered part shows the copy button. The button keeps its size when zooming out
  and can extend into the reading area beside the page. Dragging the block body still selects native text.

Tables offer rich HTML/RTF and plain text/TSV through the existing clipboard backend.
Merged cells, blanks and available column proportions are preserved. Results vary
by receiving application; see [platform acceptance](nanodoc-selection.md#platform-acceptance).
A block without recognized content cannot be copied. A scanned page without native
text can use complete-block copying after recognition.

## Inspect layout

Hover highlights the complete copy scope automatically and shows the hovered element type (for example,
`paragraph` or `table`) above the block. **Show NanoDoc layout blocks** additionally
shows the recognized layout and reading-order labels. These view-only decorations
never enter the saved PDF.

## Cache and troubleshooting

Block results are reused after reopening the same document or restarting the app.
Cache entries are scoped to the document snapshot, account and gateway. Choose
**Reparse current file** to request a fresh result.

If parsing is pending, unavailable or fails, continue using native text where the
PDF has it. Hover the NanoDoc status badge for the reason and use **Reparse current
file** to retry. Disable enhancement at any time without losing native selection.

For cache/task details, CLI/MCP tools, resource limits and current service/platform
limitations, see the [technical contract](nanodoc-selection.md). NanoPDF defaults to
the regional production gateways. Release qualification includes real-provider sign-in,
parsing and installed-package acceptance on each supported platform; see
[release procedures](releasing.md).
