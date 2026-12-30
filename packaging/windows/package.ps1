<#
.SYNOPSIS
  Build, sign and package MaterialCraft for Windows.

.DESCRIPTION
  Produces, in $env:DIST (default: dist/release):
    materialcraft-<version>-windows-<arch>.msi            per-user or per-machine installer (WiX v5)
    materialcraft-<version>-windows-<arch>-portable.zip   materialcraft.exe + materialcraft-cli.exe + licences

  The binaries link the C runtime statically (+crt-static), so neither the MSI nor the portable
  zip needs the Visual C++ redistributable. Signing is delegated to sign.ps1 (skipped with a
  warning when no signing secrets are set).

  Needs: Rust (MSVC toolchain + the target), the Windows SDK (rc.exe, signtool.exe),
  and WiX v5: dotnet tool install --global wix --version 5.0.2; wix extension add -g WixToolset.UI.wixext/5.0.2

.EXAMPLE
  pwsh packaging/windows/package.ps1 -Arch x64
  pwsh packaging/windows/package.ps1 -Arch x86 -SkipBuild
  pwsh packaging/windows/package.ps1 -Arch arm64     # cross-compiled; needs the MSVC ARM64 build tools
#>
param(
  [ValidateSet('x64', 'x86', 'arm64')] [string] $Arch = 'x64',
  [switch] $SkipBuild,

  # Nightly ships only the x86_64 GUI ZIP
  [switch] $Nightly,
  [switch] $BuildOnly
)

$ErrorActionPreference = 'Stop'
if ($BuildOnly -and -not $Nightly) { throw '-BuildOnly is only for secret-free nightly compilation' }

$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path

function Invoke-Native([string] $What, [scriptblock] $Block) {
  Write-Output "==> $What"
  & $Block
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

# Fall back to the workspace version for local builds
$Version = $env:MATERIALCRAFT_VERSION
if (-not $Version) {
  $inWorkspacePackage = $false
  foreach ($line in Get-Content (Join-Path $Root 'Cargo.toml')) {
    if ($line -match '^\s*\[') { $inWorkspacePackage = ($line.Trim() -eq '[workspace.package]'); continue }
    if ($inWorkspacePackage -and $line -match '^\s*version\s*=\s*"([^"]+)"') { $Version = $Matches[1]; break }
  }
}
if (-not $Version) { throw 'could not read [workspace.package] version from Cargo.toml' }

# MSI ProductVersion permits only numeric version components
$MsiVersion = ($Version -split '-')[0]

$Target = switch ($Arch) { 'x64' { 'x86_64-pc-windows-msvc' } 'x86' { 'i686-pc-windows-msvc' } 'arm64' { 'aarch64-pc-windows-msvc' } }
$Dist = if ($env:DIST) { $env:DIST } else { Join-Path $Root 'dist\release' }
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root 'target' }
New-Item -ItemType Directory -Force -Path $Dist | Out-Null

# Nightly requires the prepared commit and original run date
if (-not $Nightly) {
  if (-not $env:MATERIALCRAFT_BUILD_SHA) { $env:MATERIALCRAFT_BUILD_SHA = (git -C $Root rev-parse HEAD 2>$null) }
  if (-not $env:MATERIALCRAFT_BUILD_DATE) { $env:MATERIALCRAFT_BUILD_DATE = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd') }
}

Write-Output "MaterialCraft $Version for Windows $Arch ($Target)"

if ($Nightly) {
  & (Join-Path $PSScriptRoot 'nightly.ps1') -Arch $Arch -Version $Version -Target $Target -TargetDir $TargetDir -Dist $Dist -SkipBuild:$SkipBuild -BuildOnly:$BuildOnly
  return
}

if (-not $SkipBuild) {
  $env:MATERIALCRAFT_BUILD_CHANNEL = 'stable'

  # Link the CRT statically for the app without changing host tools
  $targetFlagsVariable = 'CARGO_TARGET_' + ($Target.ToUpper() -replace '-', '_') + '_RUSTFLAGS'
  [Environment]::SetEnvironmentVariable($targetFlagsVariable, '-C target-feature=+crt-static')

  # Release builds require the embedded icon and version information
  $env:MATERIALCRAFT_REQUIRE_WINRES = '1'
  Invoke-Native "cargo build ($Target)" { cargo build --release --locked -p materialcraft -p materialcraft-cli --target $Target }
}

$Bin = Join-Path $TargetDir "$Target\release"

# Match the COFF machine field to the requested package architecture
# The optional header distinguishes the GUI app from the CLI that needs a console
function Get-PeHeader([string] $Path) {
  $stream = [IO.File]::OpenRead($Path)
  try {
    $reader = [IO.BinaryReader]::new($stream)

    # The DOS header stores the offset to the PE signature at 0x3C
    $stream.Position = 0x3C
    $headerOffset = $reader.ReadInt32()

    # Machine follows the four-byte signature and Subsystem is at PE offset 0x5C in both formats
    $stream.Position = $headerOffset + 4L
    $machine = $reader.ReadUInt16()
    $stream.Position = $headerOffset + 0x5CL
    $subsystem = $reader.ReadUInt16()

    return @{ Machine = $machine; Subsystem = $subsystem }
  } finally {
    $stream.Dispose()
  }
}

$Machine = switch ($Arch) { 'x64' { 0x8664 } 'x86' { 0x14C } 'arm64' { 0xAA64 } }
foreach ($check in @(@('materialcraft.exe', 2), @('materialcraft-cli.exe', 3))) {
  $header = Get-PeHeader (Join-Path $Bin $check[0])
  if ($header.Machine -ne $Machine) { throw "$($check[0]) is for machine 0x$('{0:X}' -f $header.Machine), expected 0x$('{0:X}' -f $Machine) ($Arch)" }
  if ($header.Subsystem -ne $check[1]) { throw "$($check[0]) has PE subsystem $($header.Subsystem), expected $($check[1])" }
  Write-Output "ok $($check[0]): $Arch, PE subsystem $($header.Subsystem)"
}

if ((Get-Item -LiteralPath (Join-Path $Bin 'materialcraft.exe')).VersionInfo.ProductName -eq 'MaterialCraft Nightly') {
  throw 'a nightly executable cannot be packaged as stable'
}

$Stage = Join-Path $TargetDir "windows-package\$Arch"
Remove-Item -Recurse -Force $Stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $Stage | Out-Null
Copy-Item (Join-Path $Bin 'materialcraft.exe'), (Join-Path $Bin 'materialcraft-cli.exe') $Stage

& (Join-Path $PSScriptRoot 'sign.ps1') (Join-Path $Stage 'materialcraft.exe') (Join-Path $Stage 'materialcraft-cli.exe')

# Stage documentation once so the MSI and portable ZIP carry the same notices and licences
$DocumentationDirectory = Join-Path $Stage 'docs'
New-Item -ItemType Directory -Force -Path $DocumentationDirectory | Out-Null
foreach ($DocumentationFile in 'README.md', 'LICENSE-MIT', 'LICENSE-APACHE', 'NOTICE', 'ATTRIBUTION.md') {
  Copy-Item -LiteralPath (Join-Path $Root $DocumentationFile) -Destination $DocumentationDirectory
}

# Include craft-fonts notices for both the UI faces and the SBS fallback font
if ($env:CRAFT_FONTS_DIR) {
  foreach ($FontNotice in Get-ChildItem -Path (Join-Path $env:CRAFT_FONTS_DIR 'fonts\*\OFL.txt') -File -ErrorAction SilentlyContinue) {
    Copy-Item -LiteralPath $FontNotice.FullName -Destination (Join-Path $DocumentationDirectory "OFL-$($FontNotice.Directory.Name).txt")
  }
}

$Msi = Join-Path $Dist "materialcraft-$Version-windows-$Arch.msi"
Invoke-Native 'wix build' {
  wix build (Join-Path $PSScriptRoot 'materialcraft.wxs') -arch $Arch -ext WixToolset.UI.wixext `
    -d "Version=$MsiVersion" -d "BinDir=$Stage" -d "IconPath=$(Join-Path $Root 'assets\app-icon\materialcraft.ico')" `
    -d "DocsDir=$DocumentationDirectory" -o $Msi
}
Invoke-Native 'MSI shortcut icon validation (ICE50)' {
  wix msi validate $Msi -ice ICE50 -intermediateFolder (Join-Path $Stage 'msi-validation')
}

# Only sign an MSI that passes the compiled policy checks
& (Join-Path $PSScriptRoot 'check-install-policy.ps1') -MsiPath $Msi

# Keep WiX debug symbols out of release assets
Remove-Item -Force -ErrorAction SilentlyContinue ([IO.Path]::ChangeExtension($Msi, '.wixpdb'))
& (Join-Path $PSScriptRoot 'sign.ps1') $Msi

$Portable = Join-Path $TargetDir "windows-package\materialcraft-$Version-windows-$Arch-portable"
Remove-Item -Recurse -Force $Portable -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $Portable | Out-Null
Copy-Item (Join-Path $Stage '*.exe') $Portable
Copy-Item -Recurse (Join-Path $DocumentationDirectory '*') $Portable

$Zip = Join-Path $Dist "materialcraft-$Version-windows-$Arch-portable.zip"
Remove-Item -Force $Zip -ErrorAction SilentlyContinue
Compress-Archive -Path $Portable -DestinationPath $Zip

# The native ARM64 workflow runs the CLI when this host can only cross-compile it
$HostArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString().ToLowerInvariant()
if ($Arch -ne 'arm64' -or $HostArch -eq 'arm64') {
  Invoke-Native 'materialcraft-cli --version' { & (Join-Path $Stage 'materialcraft-cli.exe') --version }
} else {
  Write-Output "skipping materialcraft-cli --version: an $Arch build doesn't run on this $HostArch machine"
}

Get-Item $Msi, $Zip | Format-Table Name, Length
