@echo off
setlocal
set "ROOT=%~dp0"
set "EXE=%ROOT%desktop\target\release\BariBiz.exe"
set "ICO=%ROOT%desktop\assets\baribiz.ico"
powershell -NoProfile -Command "$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut([Environment]::GetFolderPath('Desktop') + '\Bari Biz!.lnk'); $s.TargetPath = '%EXE%'; $s.WorkingDirectory = '%ROOT%'; $s.IconLocation = '%ICO%,0'; $s.Description = 'Bari Biz! - Tezkor Kassa va Ombor Tizimi'; $s.Save(); Write-Host 'Desktop yorligi yaratildi: Bari Biz!.lnk'"
pause
