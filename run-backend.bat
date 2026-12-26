@echo off
cd /d "%~dp0backend"
rem No password is stored in this file. Set DATABASE_URL and SYNC_TOKEN in the environment beforehand,
rem or type them below (they live only for this window).
if "%DATABASE_URL%"=="" (
  echo DATABASE_URL kiritilmagan. Misol: postgres://baribiz:PAROL@localhost:5432/baribiz?sslmode=disable
  set /p DATABASE_URL=DATABASE_URL:
)
if "%SYNC_TOKEN%"=="" (
  set /p SYNC_TOKEN=SYNC_TOKEN:
)
if "%DATABASE_URL%"=="" (
  echo DATABASE_URL kerak. To'xtatildi.
  pause
  exit /b 1
)
if "%SYNC_TOKEN%"=="" (
  echo SYNC_TOKEN kerak. To'xtatildi.
  pause
  exit /b 1
)
echo BARIBR Cloud Sync Server ishga tushmoqda (:8080)...
go run ./cmd/server
pause
