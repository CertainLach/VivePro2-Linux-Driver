VIVE PRO 2 DRIVER (Windows) - INSTALLATION
===========================================

Community Vive Pro 2 SteamVR driver (display + lens distortion) with
lighthouse tracking. No compiler or developer tools are required.

REQUIREMENTS
  - Windows 10/11 (64-bit)
  - Steam + SteamVR installed
  - An NVIDIA GPU (DirectMode)

OPTION A - Setup.exe (recommended)
  1. Run VivePro2-Driver-Setup-<version>.exe and accept the UAC prompt.
     It installs to %LOCALAPPDATA%\VivePro2-Driver, registers the driver,
     and disables HTC's "VIVE Runtime Service" so it does not interfere.
  2. Start SteamVR.

OPTION B - ZIP
  1. Extract the zip anywhere.
  2. Double-click Install.bat  (or run:  powershell -ExecutionPolicy Bypass -File install.ps1).
  3. Start SteamVR.

SWITCHING BETWEEN THIS DRIVER AND HTC
  - Start Menu -> "Vive Pro 2 Driver Switcher"
    (or %LOCALAPPDATA%\VivePro2-Driver\Switch.bat).
  - Choose "Switch to Vive Pro 2" or "Switch to HTC". The tool stops
    SteamVR, re-registers the driver, and toggles the HTC runtime service.

UNINSTALL
  - Windows Settings -> Apps -> "Vive Pro 2 Driver" -> Uninstall.
    This restores HTC's viveVR registration.

NOTES
  - Unsigned files may trigger a SmartScreen "unknown publisher" prompt:
    click "More info" -> "Run anyway".
  - Display mode (resolution / refresh rate) is set in
    SteamVR Settings -> Vive Pro 2; restart SteamVR after changing it.
  - The VIVE Console / HTC OpenXR utilities need HTC's runtime service,
    which the switcher re-enables when you switch to HTC.
