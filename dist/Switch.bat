@echo off
rem Vive Pro 2 Driver Switcher - launch the GUI (self-elevates via UAC).
setlocal
powershell -NoProfile -ExecutionPolicy Bypass -STA -File "%~dp0switch-gui.ps1"
endlocal
