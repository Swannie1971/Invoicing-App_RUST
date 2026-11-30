@echo off
rem Builds DN Invoicing (only recompiles what changed) and starts it.
rem The first build takes a few minutes; later ones take seconds.
cd /d "%~dp0"
rem Windows locks a running .exe, so the build can't replace it while the app is open.
tasklist /FI "IMAGENAME eq DNInvoicing.exe" | find /I "DNInvoicing.exe" >nul
if not errorlevel 1 (
    echo.
    echo DN Invoicing is still open. Close it first, then run this again.
    echo.
    pause
    exit /b 1
)
echo Building DN Invoicing...
"%USERPROFILE%\.cargo\bin\cargo.exe" build --release -p dn-invoicing
if errorlevel 1 (
    echo.
    echo BUILD FAILED - copy the red text above and send it to Claude.
    pause
    exit /b 1
)
start "" "%~dp0target\release\DNInvoicing.exe"
