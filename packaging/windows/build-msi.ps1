# Builds build/orchestre-<version>-windows-x86_64.msi.
# Pass -NoBuild to package an existing executable, target/release/orchestre.exe
# unless -Exe names another.
#
# Needs WiX 5 and its dialogs:
#   dotnet tool install --global wix --version 5.0.2
#   wix extension add --global WixToolset.UI.wixext/5.0.2
param(
    [switch]$NoBuild,
    [string]$Exe = "target/release/orchestre.exe"
)
$ErrorActionPreference = "Stop"

Set-Location (Join-Path $PSScriptRoot "../..")
$version = (Select-String -Path Cargo.toml -Pattern '^version *= *"(.*)"' |
        Select-Object -First 1).Matches.Groups[1].Value
# An MSI version is numbers only.
$msiVersion = $version -replace "[-+].*$", ""

if (-not $NoBuild) {
    # Without this, the app asks for a Visual C++ runtime that a PC may not have.
    $env:RUSTFLAGS = "-C target-feature=+crt-static"
    cargo build --release --locked
    if ($LASTEXITCODE) { throw "cargo build failed" }
}
if (-not (Test-Path $Exe)) { throw "$Exe not found" }

# The installer shows the license as RTF.
New-Item -ItemType Directory -Force build | Out-Null
$rtf = (Get-Content LICENSE) -replace '([\\{}])', '\$1' -join "\par`r`n"
Set-Content build/license.rtf "{\rtf1\ansi\deff0{\fonttbl{\f0 Tahoma;}}\f0\fs16`r`n$rtf}" -Encoding ascii

$output = "build/orchestre-$version-windows-x86_64.msi"
wix build packaging/windows/orchestre.wxs packaging/windows/ui.wxs `
    -arch x64 `
    -ext WixToolset.UI.wixext `
    -bindpath packaging/windows `
    -d "Version=$msiVersion" `
    -d "License=build/license.rtf" `
    -d "Exe=$((Resolve-Path $Exe).Path)" `
    -pdbtype none `
    -out $output
if ($LASTEXITCODE) { throw "wix build failed" }

# ICE61: a beta replaces another one, which has the same MSI version.
# ICE91: it is for one user, on purpose.
wix msi validate -sice ICE61 -sice ICE91 $output
if ($LASTEXITCODE) { throw "the MSI is not valid" }

Write-Host "Built $output"
