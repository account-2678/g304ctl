@echo off
setlocal
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
cd /d "%~dp0"
cargo build --release --offline
if errorlevel 1 (
    echo Build failed.
    exit /b 1
)
copy /Y "target\release\g304ctl.exe" "g304ctl.exe" >nul
echo Build OK: %~dp0g304ctl.exe
