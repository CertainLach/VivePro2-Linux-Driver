@echo off
rem First-time install of the Vive Pro 2 SteamVR driver.
rem Copies the driver to %LOCALAPPDATA%\VivePro2-Driver and registers it with SteamVR.
rem (Stops SteamVR first so the driver DLL is not locked.)
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1"
echo.
pause
endlocal
