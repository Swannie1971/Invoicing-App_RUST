@echo off
rem Starts DN Invoicing on a separate test folder, so the real data folder
rem (%APPDATA%\DN Invoicing) is left alone. Build first with Build and Run.cmd.
rem Delete the test folder to start again from the first-launch screens.
cd /d "%~dp0"
if not exist "target\release\DNInvoicing.exe" (
    echo Build the app first: run Build and Run.cmd
    pause
    exit /b 1
)
set "DN_INVOICING_DATA_DIR=%USERPROFILE%\Documents\DN Invoicing Test"
echo Test data folder: %DN_INVOICING_DATA_DIR%
start "" "%~dp0target\release\DNInvoicing.exe"
