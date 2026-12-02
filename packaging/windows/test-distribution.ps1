<#
.SYNOPSIS
  Check real MSI/portable payloads against an exported baseline; optionally install/uninstall.
.DESCRIPTION
  Run with Windows PowerShell 5.1 or PowerShell 7. No source checkout, Git or Rust is needed.
  Default mode creates an administrative MSI image and
  extracts the portable ZIP without installing either. WorkDirectory must not already exist.
  InstallAndUninstall is for a disposable test VM with no existing NanoPDF installation.
  Logs and report.json stay under WorkDirectory; never publish them without review.
.EXAMPLE
  ./test-distribution.ps1
  Discovers the single MSI and portable ZIP beside this script; pass -Msi and -PortableZip to select explicit paths.
#>
[CmdletBinding()]
param(
  [string] $Msi,
  [string] $PortableZip,
  [string] $WorkDirectory,
  [switch] $InstallAndUninstall,
  [switch] $RequireSigned
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:OS -ne 'Windows_NT') { throw 'Run this check on Windows.' }
. (Join-Path $PSScriptRoot 'distribution-checks.ps1')
$baseline = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $PSScriptRoot 'expected-files.json') | ConvertFrom-Json
if (-not $Msi) {
  $candidates = @(Get-ChildItem -LiteralPath $PSScriptRoot -File -Filter '*.msi')
  if ($candidates.Count -ne 1) { throw 'Put exactly one MSI beside this script, or pass -Msi PATH.' }
  $Msi = $candidates[0].FullName
}
if (-not $PortableZip) {
  $candidates = @(Get-ChildItem -LiteralPath $PSScriptRoot -File -Filter '*-portable.zip')
  if ($candidates.Count -ne 1) { throw 'Put exactly one portable ZIP beside this script, or pass -PortableZip PATH.' }
  $PortableZip = $candidates[0].FullName
}
if (-not $WorkDirectory) {
  $WorkDirectory = Join-Path $PSScriptRoot ('results/' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
}
$msiPath = (Resolve-Path -LiteralPath $Msi).Path
$zipPath = (Resolve-Path -LiteralPath $PortableZip).Path
$work = [IO.Path]::GetFullPath($WorkDirectory)
if (Test-Path -LiteralPath $work) { throw 'WorkDirectory must be a fresh path; no existing files will be removed.' }
[void] (New-Item -ItemType Directory -Path $work)
$report = [ordered]@{
  sourceCommit = $baseline.sourceCommit
  sourceModified = $baseline.sourceModified
  cargoLockSha256 = $baseline.cargoLockSha256
  licenceManifestSha256 = $baseline.licenceManifestSha256
  baselineSha256 = (Get-FileHash -LiteralPath (Join-Path $PSScriptRoot 'expected-files.json')).Hash
  coverage = $baseline.coverage
  msiSha256 = (Get-FileHash -LiteralPath $msiPath -Algorithm SHA256).Hash
  portableSha256 = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash
  checks = [ordered]@{
    perUserInstallation = 'not run: opt in with InstallAndUninstall on a disposable VM'
    uninstallation = 'not run: opt in with InstallAndUninstall on a disposable VM'
  }
  result = 'incomplete'
}

function Invoke-Msi([string[]] $Arguments, [string] $LogName) {
  $log = Join-Path $work $LogName
  $line = Format-MsiCommandLine (@($Arguments) + @('/L*v', $log))
  $process = Start-Process -FilePath msiexec.exe -ArgumentList $line -Wait -PassThru
  if ($process.ExitCode -notin @(0, 3010)) { throw "msiexec failed ($($process.ExitCode)); see $log" }
  if ($process.ExitCode -eq 3010) { $report.checks['rebootRequired'] = $true }
}

function Check-Payload([string] $Directory) {
  Assert-PackageFiles $Directory $baseline
  foreach ($name in @('nanopdf.exe', 'nanopdf-cli.exe')) {
    $path = Join-Path $Directory $name
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing executable: $name" }
    $signature = Get-AuthenticodeSignature -LiteralPath $path
    if ($RequireSigned -and $signature.Status -ne 'Valid') { throw "Invalid or absent signature: $name ($($signature.Status))" }
  }
  & (Join-Path $Directory 'nanopdf-cli.exe') --version
  if ($LASTEXITCODE -ne 0) { throw 'The packaged CLI did not run; use a machine matching the package architecture.' }
}

$installed = $false
try {
  & (Get-Process -Id $PID).Path -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'test-msi.ps1') $msiPath
  if ($LASTEXITCODE -ne 0) { throw 'Compiled MSI contract failed.' }
  $report.checks['msiMetadata'] = 'passed'
  if ($RequireSigned -and (Get-AuthenticodeSignature -LiteralPath $msiPath).Status -ne 'Valid') { throw 'MSI signature is not valid.' }
  $admin = Join-Path $work 'administrative-image'
  Invoke-Msi @('/a', $msiPath, '/qn', '/norestart', "TARGETDIR=$admin") 'extract-msi.log'
  $msiPayload = Find-Payload $admin
  $portable = Join-Path $work 'portable'
  Expand-Archive -LiteralPath $zipPath -DestinationPath $portable
  $zipPayload = Find-Payload $portable
  Check-Payload $msiPayload
  Check-Payload $zipPayload
  foreach ($folder in @('licenses', 'models')) {
    Compare-Trees (Join-Path $msiPayload $folder) (Join-Path $zipPayload $folder)
  }
  foreach ($name in @('nanopdf.exe', 'nanopdf-cli.exe', 'LICENSE-MIT', 'LICENSE-APACHE', 'NOTICE', 'LICENSE-document.txt')) {
    if ((Get-FileHash -LiteralPath (Join-Path $msiPayload $name)).Hash -cne
        (Get-FileHash -LiteralPath (Join-Path $zipPayload $name)).Hash) { throw "MSI/portable bytes differ: $name" }
  }
  $report.checks['extractedPayloads'] = 'passed'
  $report.checks['craftFontSourceComparison'] = 'not run: optional craft-font build input is outside this baseline'
  if ($InstallAndUninstall) {
    # Refuse to upgrade, remove or alter an existing user's installation.
    $uninstallRoots = @('HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/*',
      'HKLM:/Software/Microsoft/Windows/CurrentVersion/Uninstall/*',
      'HKLM:/Software/WOW6432Node/Microsoft/Windows/CurrentVersion/Uninstall/*')
    $existing = @(Get-ItemProperty -Path $uninstallRoots -ErrorAction SilentlyContinue |
      Where-Object { $_.PSObject.Properties['DisplayName'] -and $_.DisplayName -eq 'NanoPDF' })
    if ($existing.Count) { throw 'Use a disposable Windows VM without an existing NanoPDF installation.' }
    $installation = Join-Path $work 'installed'
    Invoke-Msi @('/i', $msiPath, '/qn', '/norestart', 'ALLUSERS=', 'MSIINSTALLPERUSER=1',
      "INSTALLFOLDER=$installation", 'INSTALLDESKTOPSHORTCUT=0', 'INSTALLPDFCONTEXTMENU=0', 'INSTALLIMAGECONTEXTMENU=0') 'install.log'
    $installed = $true
    Check-Payload $installation
    Compare-Trees (Join-Path $msiPayload 'licenses') (Join-Path $installation 'licenses')
    Compare-Trees (Join-Path $msiPayload 'models') (Join-Path $installation 'models')
    $report.checks['perUserInstallation'] = 'passed'
  }
  $report.result = 'automated checks passed; GUI/account/clipboard acceptance remains manual'
} catch {
  $report.result = 'failed'
  $report['error'] = $_.Exception.Message
  throw
} finally {
  try {
    if ($installed) {
      Invoke-Msi @('/x', $msiPath, '/qn', '/norestart') 'uninstall.log'
      $installation = Join-Path $work 'installed'
      if ((Test-Path -LiteralPath $installation) -and @(Get-ChildItem -LiteralPath $installation -Recurse -File).Count) {
        throw 'Uninstall left packaged files behind in the fresh installation directory.'
      }
      $report.checks['uninstallation'] = 'passed'
    }
  } catch {
    $report.result = 'failed'
    $report['uninstallError'] = $_.Exception.Message
    throw
  } finally {
    $report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $work 'report.json') -Encoding utf8
    Write-Output "Report: $(Join-Path $work 'report.json')"
  }
}
