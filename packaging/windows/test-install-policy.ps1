<#
.SYNOPSIS
  Build non-executable installer metadata fixtures; never install them.
#>
param(
  [Parameter(Mandatory = $true)] [string] $OutputDirectory,
  [ValidateSet('x64', 'x86', 'arm64')] [string[]] $Architectures = @('x64', 'x86', 'arm64')
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$policy = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'install-policy.json') | ConvertFrom-Json
[void](New-Item -ItemType Directory -Force -Path $OutputDirectory)
$output = (Resolve-Path -LiteralPath $OutputDirectory).Path
$sources = @($policy.sources | ForEach-Object { Join-Path $PSScriptRoot $_ })
$extensions = @($policy.extensions | ForEach-Object { '-ext'; "WixToolset.$_.wixext" })
$icon = Join-Path $root $policy.icon
$powershell = (Get-Process -Id $PID).Path

foreach ($architecture in $Architectures) {
  $stage = Join-Path $output $architecture
  [void](New-Item -ItemType Directory -Force -Path $stage)
  foreach ($name in $policy.payloads) {
    $destination = Join-Path $stage $name
    [void](New-Item -ItemType Directory -Force -Path ([IO.Path]::GetDirectoryName($destination)))
    Set-Content -LiteralPath $destination -Encoding Ascii -Value 'NON-EXECUTABLE MSI METADATA TEST FIXTURE'
  }

  $docs = Join-Path $stage 'docs'
  [void](New-Item -ItemType Directory -Force -Path $docs)
  Set-Content -LiteralPath (Join-Path $docs 'docs-fixture.txt') -Value 'Metadata test fixture, not a user file.'

  $msi = Join-Path $stage "$($policy.id)-NOT-INSTALLABLE.msi"
  & wix build @sources -arch $architecture @extensions `
    -d 'Version=0.0.1' -d "BinDir=$stage" -d "IconPath=$icon" `
    -d "DocsDir=$docs" -o $msi
  if ($LASTEXITCODE -ne 0) { throw "WiX validation failed for $architecture (exit $LASTEXITCODE)." }

  & $powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'check-install-policy.ps1') -MsiPath $msi
  if ($LASTEXITCODE -ne 0) { throw "Compiled installer policy failed for $architecture (exit $LASTEXITCODE)." }
  Write-Output "PASS $architecture metadata-only package. This is not an executable installer."
}
