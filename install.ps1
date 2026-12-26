$ErrorActionPreference = "Stop"

$srcDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$srcExe = Join-Path $srcDir "BariBiz.exe"
if (-not (Test-Path $srcExe)) {
    $srcExe = Join-Path $srcDir "desktop\target\release\BariBiz.exe"
}
$srcServer = Join-Path $srcDir "baribiz-server.exe"
if (-not (Test-Path $srcServer)) {
    $srcServer = Join-Path $srcDir "dist\BariBiz_Server\baribiz-server.exe"
}
$srcIco = Join-Path $srcDir "baribiz.ico"
if (-not (Test-Path $srcIco)) {
    $srcIco = Join-Path $srcDir "desktop\assets\baribiz.ico"
}

if (-not (Test-Path $srcExe)) {
    Write-Host "[XATO] BariBiz.exe topilmadi!" -ForegroundColor Red
    Read-Host "Chiqish uchun Enter bosing"
    exit 1
}

$dataDir      = Join-Path $env:LOCALAPPDATA "BariBiz"
$installDir   = Join-Path $dataDir "app"
$targetExe    = Join-Path $installDir "BariBiz.exe"
$targetServer = Join-Path $installDir "baribiz-server.exe"
$targetIco    = Join-Path $installDir "baribiz.ico"

Write-Host "=====================================================" -ForegroundColor Green
Write-Host "  BARI BIZ! POS - O'rnatish (Windows 8 / 10 / 11)" -ForegroundColor Green
Write-Host "=====================================================" -ForegroundColor Green
Write-Host ""

Write-Host "[1/4] Eski ilova va lokal server yopilmoqda..."
Get-Process -Name "BariBiz" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Get-Process -Name "baribiz-server" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400

Write-Host "[2/4] Ilova fayllari nusxalanmoqda: $installDir"
New-Item -ItemType Directory -Force -Path $installDir | Out-Null
Copy-Item -Force -Path $srcExe -Destination $targetExe
if (Test-Path $srcServer) {
    Copy-Item -Force -Path $srcServer -Destination $targetServer
}
if (Test-Path $srcIco) {
    Copy-Item -Force -Path $srcIco -Destination $targetIco
}

Write-Host "[3/4] Desktop va Start Menu yorliqlari yaratilmoqda..."
$ws = New-Object -ComObject WScript.Shell
$iconPath = if (Test-Path $targetIco) { "$targetIco,0" } else { "$targetExe,0" }
foreach ($folder in @([Environment]::GetFolderPath('Desktop'), [Environment]::GetFolderPath('Programs'))) {
    $lnkPath = Join-Path $folder "Bari Biz!.lnk"
    $sc = $ws.CreateShortcut($lnkPath)
    $sc.TargetPath = $targetExe
    $sc.WorkingDirectory = $dataDir
    $sc.IconLocation = $iconPath
    $sc.Description = "Bari Biz! - Tezkor Kassa va Ombor Tizimi"
    $sc.Save()
}

Write-Host "[4/4] Bari Biz! ishga tushirilmoqda..." -ForegroundColor Green
Write-Host ""
Write-Host "Muvaffaqiyatli o'rnatildi!" -ForegroundColor Green
Write-Host "Lokal SQLite baza: $(Join-Path $dataDir 'baribiz.db')"
Start-Process -FilePath $targetExe -WorkingDirectory $dataDir
Start-Sleep -Seconds 2
