<#
.SYNOPSIS
  Authenticode-sign files with signtool using a certificate in CurrentUser/My.

.DESCRIPTION
  WINDOWS_CERT_SHA1 selects the certificate by thumbprint. When absent, test builds
  still produce unsigned installers and print a warning.
  Optional overrides: WINDOWS_TIMESTAMP_URL, SIGNTOOL (path to signtool.exe).

.EXAMPLE
  pwsh packaging/windows/sign.ps1 dist/nanopdf.exe dist/NanoPdf.msi
#>
param(
  [Parameter(Mandatory = $true, ValueFromRemainingArguments = $true)]
  [string[]] $Files
)
$ErrorActionPreference = 'Stop'

function Write-Warn([string] $Message) {
  if ($env:GITHUB_ACTIONS) { Write-Output "::warning::$Message" } else { Write-Warning $Message }
}

function Find-SignTool {
  if ($env:SIGNTOOL) { return $env:SIGNTOOL }
  $onPath = Get-Command signtool.exe -ErrorAction SilentlyContinue
  if ($onPath) { return $onPath.Source }
  $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
  $found = Get-ChildItem -Path $kits -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\x64\\signtool\.exe$' } |
    Sort-Object FullName -Descending | Select-Object -First 1
  if (-not $found) { throw 'signtool.exe not found (install the Windows SDK)' }
  return $found.FullName
}

function Invoke-SignTool([string[]] $Arguments) {
  & $script:SignTool @Arguments
  if ($LASTEXITCODE -ne 0) { throw "signtool $($Arguments[0]) failed with exit code $LASTEXITCODE" }
}

$Files = $Files | ForEach-Object { (Resolve-Path $_).Path }
if (-not $env:WINDOWS_CERT_SHA1) {
  Write-Warn "WINDOWS_CERT_SHA1 is not set: leaving unsigned: $($Files -join ', ')"
  exit 0
}

$script:SignTool = Find-SignTool
$common = @('sign', '/v', '/fd', 'SHA256', '/d', 'NanoPDF', '/du', 'https://nanodoc.paodingai.com')
$ts = if ($env:WINDOWS_TIMESTAMP_URL) { $env:WINDOWS_TIMESTAMP_URL } else { 'http://timestamp.sectigo.com/rfc3161' }
Invoke-SignTool ($common + @('/tr', $ts, '/td', 'SHA256', '/sha1', $env:WINDOWS_CERT_SHA1) + $Files)
Invoke-SignTool (@('verify', '/pa', '/v', '/tw') + $Files)
