# Offline tests: synthetic byte arrays only; never opens or replaces a clipboard.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'clipboard-validation.ps1')
$utf8 = [Text.UTF8Encoding]::new($false, $true)
function Utf8Bytes([string] $value) { return ,([byte[]]($utf8.GetBytes($value) + [byte[]]@(0))) }
function HtmlBytes([string] $fragment) {
    $prefix = '<html><body><!--StartFragment-->'
    $suffix = '<!--EndFragment--></body></html>'
    $template = "Version:1.0`r`nStartHTML:{0:D10}`r`nEndHTML:{1:D10}`r`nStartFragment:{2:D10}`r`nEndFragment:{3:D10}`r`n"
    $start = $utf8.GetByteCount(($template -f 0,0,0,0))
    $fragmentStart = $start + $utf8.GetByteCount($prefix)
    $fragmentEnd = $fragmentStart + $utf8.GetByteCount($fragment)
    $end = $fragmentEnd + $utf8.GetByteCount($suffix)
    return ,(Utf8Bytes (($template -f $start,$end,$fragmentStart,$fragmentEnd) + $prefix + $fragment + $suffix))
}
$rows = @(
    @('ID','Item','Qty','Note'),
    @('A1','Apple','12','中文😀'),
    @('B2','Banana','',"line one`nline two"),
    @('C3','Cherry','7','<tag> & "Q"'),
    @('D4','Date','3','END_TABLE')
)
$html = '<table><tbody>'
$rtf = '{\rtf1\ansi\uc1 '
$tsvRows = @()
$plainRows = @()
foreach ($row in $rows) {
    $html += '<tr>'
    $rtf += '\trowd\cellx1000\cellx2000\cellx3000\cellx4000 '
    $fields = @()
    foreach ($value in $row) {
        $html += '<td>' + [Net.WebUtility]::HtmlEncode($value).Replace("`n", '<br style="mso-data-placement:same-cell">') + '</td>'
        foreach ($ch in $value.ToCharArray()) {
            $unit = [int]$ch
            if ($unit -gt 127) {
                if ($unit -gt 32767) { $unit -= 65536 }
                $rtf += '\u' + $unit + '?'
            } elseif ($ch -eq "`n") { $rtf += '\line ' }
            elseif ($ch -in '\','{','}') { $rtf += '\' + $ch }
            else { $rtf += $ch }
        }
        $rtf += '\cell '
        $field = $value
        if ($value.IndexOfAny([char[]]"`t`r`n`"") -ge 0) { $field = '"' + $value.Replace('"','""') + '"' }
        $fields += $field
    }
    $rtf += '\row '
    $html += '</tr>'
    $plainRows += $row -join "`t"
    $tsvRows += $fields -join "`t"
}
$expected = @{plain_text=($plainRows -join "`n");html=($html+'</tbody></table>');rtf=($rtf+'}');tsv=($tsvRows -join "`n")}
$baseline = @{
    'CF_UNICODETEXT' = [Text.Encoding]::Unicode.GetBytes(($expected.plain_text.Replace("`n","`r`n") + [char]0))
    'CF_TEXT' = [byte[]]@(63,0) # Deliberately lossy ACP text must not replace authoritative Unicode.
    'HTML Format' = HtmlBytes $expected.html
    'Rich Text Format' = Utf8Bytes $expected.rtf
    'text/tab-separated-values' = Utf8Bytes $expected.tsv
}
$script:checks = 0
function Must-Reject([string] $name, [scriptblock] $action, [string] $message) {
    $caught = $null
    try { & $action | Out-Null } catch { $caught = $_.Exception.Message }
    if (-not $caught -or -not $caught.Contains($message)) { throw "Negative case failed: $name; expected $message; got $caught" }
    $script:checks++
    Write-Output "PASS reject: $name"
}
$report = Test-NanoPDFClipboardData -Data $baseline -Expected $expected -ExpectTable
if (-not $report.content_verified -or $report.rtf_rows -ne 5 -or $report.rtf_cells -ne 20) { throw 'Baseline not fully validated.' }
$script:checks++
$nativeShape = [Collections.Generic.Dictionary[string,byte[]]]::new()
foreach ($key in $baseline.Keys) { $nativeShape.Add($key, $baseline[$key]) }
if (-not (Test-NanoPDFClipboardData -Data $nativeShape -Expected $expected -ExpectTable).content_verified) {
    throw 'Win32 reader dictionary shape failed.'
}
$script:checks++
$inspection = Test-NanoPDFClipboardData -Data $baseline
if ($inspection.content_verified -or $inspection.validation_scope -ne 'format-inspection-only') { throw 'Inspection falsely certified content.' }
$script:checks++
Must-Reject 'table without reference' { Test-NanoPDFClipboardData -Data $baseline -ExpectTable } 'requires -ExpectedPayload'
$bad = $baseline.Clone(); $bad['CF_UNICODETEXT'] = [Text.Encoding]::Unicode.GetBytes("UNRELATED OLD TEXT`0")
Must-Reject 'stale Unicode body' { Test-NanoPDFClipboardData -Data $bad -Expected $expected -ExpectTable } 'CF_UNICODETEXT'
$bad = $baseline.Clone(); $bad['Rich Text Format'] = Utf8Bytes '{\rtf1 WRONG}'
Must-Reject 'RTF with no table' { Test-NanoPDFClipboardData -Data $bad -Expected $expected -ExpectTable } 'Rich Text Format'
$bad = $baseline.Clone(); $bad['HTML Format'] = HtmlBytes $expected.html.Replace('Apple','WRONG')
Must-Reject 'HTML wrong cell with valid byte offsets' { Test-NanoPDFClipboardData -Data $bad -Expected $expected -ExpectTable } 'HTML Format'
$bad = $baseline.Clone(); $bad['HTML Format'] = HtmlBytes $expected.html.Replace([Net.WebUtility]::HtmlEncode('中文😀'), 'WRONG')
Must-Reject 'HTML changed Chinese and emoji' { Test-NanoPDFClipboardData -Data $bad -Expected $expected -ExpectTable } 'HTML Format'
$bad = $baseline.Clone(); $bad['text/tab-separated-values'] = Utf8Bytes "B2`tBanana`t`t`"line one`nline two`""
Must-Reject 'TSV missing four rows' { Test-NanoPDFClipboardData -Data $bad -Expected $expected -ExpectTable } 'text/tab-separated-values'
$bad = $baseline.Clone(); $bad['Rich Text Format'] = Utf8Bytes $expected.rtf.Replace('Apple','WRONG')
Must-Reject 'RTF wrong cell with unchanged counts' { Test-NanoPDFClipboardData -Data $bad -Expected $expected -ExpectTable } 'Rich Text Format'
$bad = $baseline.Clone(); $bad.Remove('text/tab-separated-values')
Must-Reject 'missing TSV format' { Test-NanoPDFClipboardData -Data $bad -Expected $expected } 'Missing clipboard format'
$bad = $baseline.Clone(); $bad['HTML Format'] = Utf8Bytes 'Version:1.0'
Must-Reject 'missing CF_HTML offsets' { Test-NanoPDFClipboardData -Data $bad -Expected $expected } 'StartHTML'
$bad = $baseline.Clone(); $bad['Rich Text Format'] = [byte[]]@(255,0)
Must-Reject 'malformed UTF-8' { Test-NanoPDFClipboardData -Data $bad -Expected $expected } 'Invalid UTF-8'
$bad = $baseline.Clone(); $bad['CF_UNICODETEXT'] = [byte[]]@(65,0)
Must-Reject 'missing Unicode terminator' { Test-NanoPDFClipboardData -Data $bad -Expected $expected } 'NUL terminator'
$badExpected = $expected.Clone(); $badExpected.Remove('tsv')
Must-Reject 'incomplete reference' { Test-NanoPDFClipboardData -Data $baseline -Expected $badExpected } 'string field: tsv'
$one = @{plain_text='one';html='<p>one</p>';rtf='{\rtf1 one}';tsv='one'}
$oneData = @{'CF_UNICODETEXT'=[Text.Encoding]::Unicode.GetBytes("one`0");'CF_TEXT'=[byte[]]@(111,110,101,0);'HTML Format'=(HtmlBytes $one.html);'Rich Text Format'=(Utf8Bytes $one.rtf);'text/tab-separated-values'=(Utf8Bytes $one.tsv)}
if (-not (Test-NanoPDFClipboardData -Data $oneData -Expected $one).content_verified) { throw 'Text selection failed.' }
$script:checks++
Must-Reject 'prose falsely claimed as full table' { Test-NanoPDFClipboardData -Data $oneData -Expected $one -ExpectTable } 'Expected 5 rows and 20 cells'
Write-Output "$script:checks offline clipboard validation checks passed; no system clipboard accessed."
