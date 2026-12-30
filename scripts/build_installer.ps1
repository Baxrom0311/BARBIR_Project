# Builds the Windows installer (installer/BariBiz.iss) around an already built BariBiz.exe. Used by CI
# (.github/workflows/exe.yml and ci.yml windows-exe); also works on a Windows dev machine with Inno Setup 6.
#
#   pwsh scripts/build_installer.ps1 -Exe desktop/target/release/BariBiz.exe -OutDir desktop/target/installer
#
# Writes to OutDir:
#   BariBiz-Setup-<version>.exe          the installer (not code-signed: Windows SmartScreen warns)
#   BariBiz-Setup-<version>.exe.sha256   "<hex>  BariBiz-Setup-<version>.exe"
#   BariBiz-Setup.json                   {"version","file","sha256","size"}: read by the website page /yuklab-olish
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$OutDir
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$cargo = Get-Content (Join-Path $root 'desktop/Cargo.toml')
$version = ($cargo | Select-String -Pattern '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $version) { throw 'version not found in desktop/Cargo.toml' }

$exePath = (Resolve-Path $Exe).Path
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$out = (Resolve-Path $OutDir).Path

# Inno Setup 6 is preinstalled on the GitHub windows images; install it with Chocolatey when it is not.
$iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
if (-not (Test-Path $iscc)) {
    $cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if ($cmd) { $iscc = $cmd.Source }
}
if (-not (Test-Path $iscc)) {
    Write-Host 'Inno Setup not found, installing with choco'
    choco install innosetup -y --no-progress
    if ($LASTEXITCODE -ne 0) { throw "choco install innosetup failed ($LASTEXITCODE)" }
}
if (-not (Test-Path $iscc)) { throw "ISCC.exe not found at $iscc" }

& $iscc "/DSourceExe=$exePath" "/DMyAppVersion=$version" "/O$out" (Join-Path $root 'installer/BariBiz.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }

$name = "BariBiz-Setup-$version.exe"
$setup = Join-Path $out $name
if (-not (Test-Path $setup)) { throw "$name was not produced" }
$sha = (Get-FileHash -Algorithm SHA256 $setup).Hash.ToLowerInvariant()
$size = (Get-Item $setup).Length
# LF line ending and no BOM, like sha256sum output (so `sha256sum -c` works on Linux).
[System.IO.File]::WriteAllText("$setup.sha256", "$sha  $name`n")
$manifest = [ordered]@{ version = $version; file = 'BariBiz-Setup.exe'; sha256 = $sha; size = $size } | ConvertTo-Json -Compress
[System.IO.File]::WriteAllText((Join-Path $out 'BariBiz-Setup.json'), "$manifest`n")
Write-Host "$name  sha256=$sha  size=$size"
