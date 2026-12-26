@echo off
cd /d "%~dp0"
if exist "desktop\target\release\BariBiz.exe" (
    start "" "desktop\target\release\BariBiz.exe"
) else (
    echo Release build topilmadi, avval cargo build --release ishga tushirilmoqda...
    cargo build --release --manifest-path desktop\Cargo.toml
    if %ERRORLEVEL% EQU 0 start "" "desktop\target\release\BariBiz.exe"
)
