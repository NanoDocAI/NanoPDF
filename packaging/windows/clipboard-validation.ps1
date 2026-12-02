# Pure validation of already-read bytes. No Win32 calls or clipboard writes.
function Test-NanoPDFClipboardData {
    [CmdletBinding()]
    param(
        [Parameter(Mandatory)][System.Collections.IDictionary] $Data,
        [System.Collections.IDictionary] $Expected,
        [switch] $ExpectTable,
        [switch] $IncludeContent
    )
    $required = @('CF_UNICODETEXT', 'CF_TEXT', 'HTML Format', 'Rich Text Format', 'text/tab-separated-values')
    foreach ($format in $required) {
        if (@($Data.Keys) -cnotcontains $format) { throw "Missing clipboard format: $format" }
        if ($Data[$format] -isnot [byte[]] -or $Data[$format].Length -gt 16MB) {
            throw "Invalid or over-limit clipboard bytes: $format"
        }
    }
    if ($ExpectTable -and $null -eq $Expected) {
        throw '-ExpectTable requires -ExpectedPayload: format counts alone cannot verify table content.'
    }
    if ($null -ne $Expected) {
        foreach ($field in 'plain_text', 'html', 'rtf', 'tsv') {
            if (@($Expected.Keys) -cnotcontains $field -or $Expected[$field] -isnot [string]) {
                throw "Expected payload requires a string field: $field"
            }
        }
    }
    $wide = $Data['CF_UNICODETEXT']
    $wideEnd = -1
    for ($index = 0; $index + 1 -lt $wide.Length; $index += 2) {
        if ($wide[$index] -eq 0 -and $wide[$index + 1] -eq 0) { $wideEnd = $index; break }
    }
    if ($wideEnd -lt 0) { throw 'CF_UNICODETEXT has no UTF-16 NUL terminator.' }
    try { $plain = [Text.UnicodeEncoding]::new($false, $false, $true).GetString($wide, 0, $wideEnd) }
    catch { throw 'Invalid UTF-16 in CF_UNICODETEXT.' }
    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    function Get-Utf8Field([byte[]] $Bytes) {
        $end = [Array]::IndexOf($Bytes, [byte]0)
        if ($end -lt 0) { throw 'Missing UTF-8 NUL terminator.' }
        try { return [Text.UTF8Encoding]::new($false, $true).GetString($Bytes, 0, $end) }
        catch { throw 'Invalid UTF-8 clipboard field.' }
    }
    if ([Array]::IndexOf($Data['CF_TEXT'], [byte]0) -lt 0) { throw 'CF_TEXT has no NUL terminator.' }
    $htmlBytes = $Data['HTML Format']
    $html = Get-Utf8Field $htmlBytes
    $htmlEnd = [Array]::IndexOf($htmlBytes, [byte]0)
    $offsets = @{}
    foreach ($name in 'StartHTML', 'EndHTML', 'StartFragment', 'EndFragment') {
        $matches = [regex]::Matches($html, ('(?m)^' + $name + ':(\d+)\r?$'))
        if ($matches.Count -ne 1) { throw "CF_HTML needs exactly one $name." }
        $offsets[$name] = [long]::Parse($matches[0].Groups[1].Value)
    }
    if (-not (0 -le $offsets.StartHTML -and $offsets.StartHTML -le $offsets.StartFragment -and
        $offsets.StartFragment -le $offsets.EndFragment -and $offsets.EndFragment -le $offsets.EndHTML -and
        $offsets.EndHTML -eq $htmlEnd)) {
        throw 'CF_HTML offsets are invalid or EndHTML does not match the terminator.'
    }
    $fragment = $utf8.GetString($htmlBytes, [int]$offsets.StartFragment, [int]($offsets.EndFragment - $offsets.StartFragment))
    $prefix = $utf8.GetString($htmlBytes, [int]$offsets.StartHTML, [int]($offsets.StartFragment - $offsets.StartHTML))
    $suffix = $utf8.GetString($htmlBytes, [int]$offsets.EndFragment, [int]($offsets.EndHTML - $offsets.EndFragment))
    if (-not $prefix.EndsWith('<!--StartFragment-->') -or -not $suffix.StartsWith('<!--EndFragment-->')) {
        throw 'CF_HTML fragment offsets do not align with the fragment markers.'
    }
    $rtf = Get-Utf8Field $Data['Rich Text Format']
    $tsv = Get-Utf8Field $Data['text/tab-separated-values']
    if (-not $rtf.StartsWith('{\rtf1')) { throw 'Invalid RTF prefix.' }
    $rows = [regex]::Matches($fragment, '<tr(?:\s|>)', 'IgnoreCase').Count
    $cells = [regex]::Matches($fragment, '<t[dh](?:\s|>)', 'IgnoreCase').Count
    $rtfRows = [regex]::Matches($rtf, '(?<!\\)\\trowd\b').Count
    $rtfCells = [regex]::Matches($rtf, '(?<!\\)\\cell(?=\s|[{}\\]|$)').Count
    if ($null -ne $Expected) {
        $expectedPlain = [regex]::Replace($Expected['plain_text'], '(?<!\r)\n', "`r`n")
        foreach ($entry in @(
            @('CF_UNICODETEXT', $plain, $expectedPlain),
            @('HTML Format', $fragment, $Expected['html']),
            @('Rich Text Format', $rtf, $Expected['rtf']),
            @('text/tab-separated-values', $tsv, $Expected['tsv'])
        )) {
            if (-not [string]::Equals($entry[1], $entry[2], [StringComparison]::Ordinal)) {
                throw "Complete content mismatch: $($entry[0])"
            }
        }
    }
    if ($ExpectTable -and ($rows -ne 5 -or $cells -ne 20 -or $rtfRows -ne 5 -or $rtfCells -ne 20)) {
        throw "Expected 5 rows and 20 cells in both formats; HTML=$rows/$cells, RTF=$rtfRows/$rtfCells."
    }
    $sizes = [ordered]@{}
    foreach ($name in $required) { $sizes[$name] = $Data[$name].Length }
    $report = [ordered]@{
        read_only = $true
        formats = $sizes
        cf_html_offsets = $offsets
        html_rows = $rows
        html_cells = $cells
        rtf_rows = $rtfRows
        rtf_cells = $rtfCells
        content_verified = ($null -ne $Expected)
        validation_scope = $(if ($null -ne $Expected) { 'complete-reference-content' } else { 'format-inspection-only' })
        expected_table_checked = [bool]$ExpectTable
        ansi_content_verified = $false # ACP may replace characters; Unicode is authoritative.
    }
    if ($IncludeContent) { $report.content = @{plain_text=$plain; html_fragment=$fragment; rtf=$rtf; tsv=$tsv} }
    return $report
}
