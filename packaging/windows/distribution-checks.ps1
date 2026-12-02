# Shared, offline checks; compatible with Windows PowerShell 5.1 and PowerShell 7.
function Format-MsiCommandLine([string[]] $Arguments) {
  # msiexec parses switches and PROPERTY="value" itself; quoting every token hides them.
  return ($Arguments | ForEach-Object {
    if ($_ -match '["\r\n\x00]') { throw 'Invalid character in MSI argument.' }
    if ($_.StartsWith('/')) {
      $_
    } elseif ($_ -match '^([A-Z][A-Z0-9_]*)=(.*)$') {
      $Matches[1] + '="' + $Matches[2] + '"'
    } else {
      '"' + $_ + '"'
    }
  }) -join ' '
}

function Get-PayloadRelativePath([string] $Directory, [string] $Path) {
  $prefix = [IO.Path]::GetFullPath($Directory).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
  $full = [IO.Path]::GetFullPath($Path)
  if (-not $full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'Payload path escapes its directory.' }
  return $full.Substring($prefix.Length).Replace('\', '/')
}

function Assert-PackageFiles([string] $Directory, $Baseline) {
  if ($Baseline.format -ne 1 -or @($Baseline.files).Count -eq 0) { throw 'Invalid verification baseline.' }
  $root = (Get-Item -LiteralPath $Directory).FullName
  $seen = @{}
  foreach ($entry in $Baseline.files) {
    if ($entry.path -notmatch '^[a-zA-Z0-9_.-]+(/[a-zA-Z0-9_.-]+)*$' -or
        @($entry.path.Split('/') | Where-Object { $_ -eq '.' -or $_ -eq '..' }).Count -or
        $entry.sha256 -notmatch '^[a-fA-F0-9]{64}$' -or $seen.ContainsKey($entry.path)) { throw 'Invalid or duplicate baseline path/hash.' }
    $seen[$entry.path] = $true
    $file = Get-Item -LiteralPath (Join-Path $root $entry.path) -ErrorAction Stop
    if ($file.PSIsContainer) { throw "Required file is a directory: $($entry.path)" }
    $item = $file
    while ($null -ne $item) {
      if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "Unexpected reparse point: $($entry.path)" }
      if ($item.FullName -eq $root) { break }
      $item = $(if ($item -is [IO.FileInfo]) { $item.Directory } else { $item.Parent })
    }
    if ((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ine $entry.sha256) {
      throw "Missing or altered packaged file: $($entry.path)"
    }
  }
}

function Find-Payload([string] $Directory) {
  $binaries = @(Get-ChildItem -LiteralPath $Directory -Recurse -File -Filter 'nanopdf-cli.exe')
  if ($binaries.Count -ne 1) { throw "Expected exactly one CLI in $Directory; found $($binaries.Count)." }
  return $binaries[0].Directory.FullName
}

function File-Inventory([string] $Directory) {
  if (-not (Test-Path -LiteralPath $Directory -PathType Container)) { throw "Missing directory: $Directory" }
  $inventory = @{}
  foreach ($item in Get-ChildItem -LiteralPath $Directory -Recurse -Force) {
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "Unexpected reparse point: $($item.Name)" }
    if (-not $item.PSIsContainer) {
      $relative = Get-PayloadRelativePath $Directory $item.FullName
      $inventory[$relative] = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash
    }
  }
  if ($inventory.Count -eq 0) { throw "Empty payload directory: $Directory" }
  return ,$inventory
}

function Compare-Trees([string] $Expected, [string] $Actual) {
  $a = File-Inventory $Expected
  $b = File-Inventory $Actual
  if ($a.Count -ne $b.Count) { throw "Payload file count differs: $Actual" }
  foreach ($name in $a.Keys) {
    if (-not $b.ContainsKey($name) -or $a[$name] -cne $b[$name]) { throw "Missing or altered payload file: $Actual/$name" }
  }
}
