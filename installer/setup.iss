;----------------------------------------
; Vive Pro 2 Driver - Inno Setup installer
;
; CI compiles this into Setup.exe. The payload is staged into Inno's
; temporary directory ({tmp}, removed automatically when Setup ends);
; install.ps1 then copies it to %LOCALAPPDATA%\VivePro2-Driver and
; registers it with SteamVR.
;
; Build (CI passes absolute paths):
;   ISCC.exe /DMyAppVersion=1.2.3 ^
;     /DPayloadDir=<repo>\build\VivePro2-Driver ^
;     /DOutDir=<repo>\build\out ^
;     installer\setup.iss
;----------------------------------------

#define MyAppName "Vive Pro 2 Driver"
#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#ifndef PayloadDir
  #define PayloadDir "..\build\VivePro2-Driver"
#endif
#ifndef OutDir
  #define OutDir "..\build\out"
#endif

[Setup]
AppId=VivePro2Driver
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher=Vive Pro 2 Driver (community replacement for HTC viveVR)
DefaultDirName={localappdata}\VivePro2-Driver
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=admin
OutputDir={#OutDir}
OutputBaseFilename=VivePro2-Driver-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
UninstallDisplayName={#MyAppName}

[Files]
; Stage the whole payload into Inno's temp dir (auto-deleted when Setup ends).
Source: "{#PayloadDir}\*"; DestDir: "{tmp}\payload"; Flags: recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Vive Pro 2 Driver Switcher"; Filename: "{app}\Switch.bat"; Comment: "Switch between the Vive Pro 2 and HTC SteamVR drivers"

[Run]
; 1) Copy the payload into %LOCALAPPDATA%\VivePro2-Driver and register it
;    (install.ps1 stops SteamVR first so the driver DLL is not locked).
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command & '{tmp}\payload\install.ps1'"; StatusMsg: "Installing and registering the Vive Pro 2 driver..."
; 2) Disable HTC's VIVE Runtime Service so it does not fight the replacement.
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command & '{tmp}\payload\vive-runtime.ps1'"; StatusMsg: "Disabling HTC VIVE Runtime Service..."

[UninstallRun]
; 0) Stop SteamVR so its loaded driver DLL is not locked when files are removed.
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command Stop-Process -Name vrserver,vrcompositor,vrstartup -Force -ErrorAction SilentlyContinue"; StatusMsg: "Stopping SteamVR..."; Flags: runhidden; RunOnceId: "StopSteamVr"
; 1) Restore HTC's viveVR registration (runs before any files are deleted).
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command & '{app}\install.ps1' -Restore"; StatusMsg: "Restoring the HTC driver..."; Flags: runhidden; RunOnceId: "RestoreHtc"
; 2) Re-enable HTC's VIVE Runtime Service (best effort).
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command & '{app}\vive-runtime.ps1' -Enable"; StatusMsg: "Re-enabling HTC VIVE Runtime Service..."; Flags: runhidden; RunOnceId: "EnableHtc"

[UninstallDelete]
; install.ps1 copied the driver into {app}; Inno did not extract it there,
; so remove the directory explicitly.
Type: filesandordirs; Name: "{app}"
