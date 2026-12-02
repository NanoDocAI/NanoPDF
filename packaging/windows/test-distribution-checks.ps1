# Synthetic command-line and filesystem checks. Does not install software or execute package binaries.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'distribution-checks.ps1')
function Expect-Failure([scriptblock] $Action) {
  $failed = $false
  try { & $Action } catch { $failed = $true }
  if (-not $failed) { throw 'Expected verification to reject the fixture.' }
}
foreach ($verb in @('/a', '/i', '/x')) {
  $arguments = @($verb, 'D:\checks with spaces\NanoPDF.msi', '/qn', '/norestart')
  $expected = $verb + ' "D:\checks with spaces\NanoPDF.msi" /qn /norestart'
  if ($verb -eq '/a') {
    $arguments += 'TARGETDIR=D:\checks with spaces\image'
    $expected += ' TARGETDIR="D:\checks with spaces\image"'
  } elseif ($verb -eq '/i') {
    $arguments += @('ALLUSERS=', 'MSIINSTALLPERUSER=1', 'INSTALLFOLDER=D:\checks with spaces\installed')
    $expected += ' ALLUSERS="" MSIINSTALLPERUSER="1" INSTALLFOLDER="D:\checks with spaces\installed"'
  }
  $arguments += @('/L*v', 'D:\checks with spaces\operation.log')
  $expected += ' /L*v "D:\checks with spaces\operation.log"'
  $actual = Format-MsiCommandLine $arguments
  if ($actual -cne $expected) { throw "Invalid MSI command line for ${verb}: $actual" }
}
Expect-Failure { Format-MsiCommandLine @('/a', 'D:\bad"path.msi') }
$fixtureRoot = Join-Path ([IO.Path]::GetTempPath()) ('nanopdf-check-' + [Guid]::NewGuid().ToString('N'))
try {
  $left = Join-Path $fixtureRoot 'left with spaces'
  $right = Join-Path $fixtureRoot 'right'
  [void] (New-Item -ItemType Directory -Path (Join-Path $left 'licenses') -Force)
  [void] (New-Item -ItemType Directory -Path (Join-Path $right 'licenses') -Force)
  $notice = Join-Path $left 'licenses/NOTICE'
  [IO.File]::WriteAllText($notice, 'original notice')
  Copy-Item -LiteralPath $notice -Destination (Join-Path $right 'licenses/NOTICE')
  $baseline = [pscustomobject]@{ format = 1; files = @([pscustomobject]@{ path = 'licenses/NOTICE'; sha256 = (Get-FileHash -LiteralPath $notice).Hash }) }
  Assert-PackageFiles $left $baseline
  Compare-Trees $left $right
  if ((Get-PayloadRelativePath $left $notice) -cne 'licenses/NOTICE') { throw 'Relative paths changed.' }
  [IO.File]::WriteAllText($notice, 'altered notice')
  Expect-Failure { Assert-PackageFiles $left $baseline }
  Expect-Failure { Compare-Trees $left $right }
  Remove-Item -LiteralPath $notice
  Expect-Failure { Assert-PackageFiles $left $baseline }
  Copy-Item -LiteralPath (Join-Path $right 'licenses/NOTICE') -Destination $notice
  Assert-PackageFiles $left $baseline
  $baseline.files[0].path = '../NOTICE'
  Expect-Failure { Assert-PackageFiles $left $baseline }
  $baseline.files[0].path = 'licenses/NOTICE'
  $baseline.files += $baseline.files[0]
  Expect-Failure { Assert-PackageFiles $left $baseline }
  Expect-Failure { Get-PayloadRelativePath $left (Join-Path $right 'licenses/NOTICE') }
  Expect-Failure { Assert-PackageFiles $left ([pscustomobject]@{ format = 1; files = @() }) }
  Write-Output 'PASS: MSI command lines, hashes, missing/changed notices, tree comparisons, duplicate/traversing paths and empty baselines.'
} finally {
  if (Test-Path -LiteralPath $fixtureRoot) { Remove-Item -LiteralPath $fixtureRoot -Recurse -Force }
}
