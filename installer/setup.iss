;----------------------------------------
; Vive Pro 2 Driver - Inno Setup installer
;
; CI compiles this into Setup.exe. The payload is staged into Inno's
; temporary directory ({tmp}, removed automatically when Setup ends);
; install.ps1 then copies it into Program Files\VivePro2-Driver and
; registers it with SteamVR. The Start Menu shortcut launches the
; bundled raw-Win32 switcher (switch-gui.exe).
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
DefaultDirName={autopf}\VivePro2-Driver
DisableDirPage=no
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
OutputDir={#OutDir}
OutputBaseFilename=VivePro2-Driver-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
UninstallDisplayName={#MyAppName}
; License acceptance page (GPL-2.0, repo root) + "what this installer
; does" page (before install) + a post-install summary page pointing at
; the Start Menu switcher. InfoAfterFile is shown right after the files
; are installed; the standard "Setup Completed" page with the Finish
; button still follows it (DisableFinishedPage is ignored whenever
; InfoAfterFile is set).
LicenseFile=..\LICENSE
InfoBeforeFile=SetupInfo.txt
InfoAfterFile=SetupDone.txt

[Files]
; Stage the whole payload into Inno's temp dir (auto-deleted when Setup ends).
Source: "{#PayloadDir}\*"; DestDir: "{tmp}\payload"; Flags: recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Vive Pro 2 Driver Switcher"; Filename: "{app}\switch-gui.exe"; Comment: "Switch between the Vive Pro 2 and HTC SteamVR drivers"

[Run]
; 1) Copy the payload into Program Files\VivePro2-Driver and register it
;    (install.ps1 stops SteamVR first so the driver DLL is not locked).
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command & '{tmp}\payload\install.ps1' -Target '{app}'"; StatusMsg: "Installing and registering the Vive Pro 2 driver..."
; 2) Disable HTC's VIVE Runtime Service so it does not fight the replacement.
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command & '{tmp}\payload\vive-runtime.ps1'"; StatusMsg: "Disabling HTC VIVE Runtime Service..."
; The end-of-install flow is deliberately simple: the InfoAfterFile page
; (SetupDone.txt) tells the user about the Start Menu switcher, then the
; standard "Setup Completed" page closes the installer on Finish. No
; postinstall launch - the user opens the switcher from the Start Menu.

[UninstallRun]
; 0) Stop SteamVR so its loaded driver DLL is not locked when files are removed.
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command Stop-Process -Name vrserver,vrcompositor,vrstartup -Force -ErrorAction SilentlyContinue"; StatusMsg: "Stopping SteamVR..."; Flags: runhidden; RunOnceId: "StopSteamVr"
; 1) Restore HTC's viveVR registration (runs before any files are deleted).
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command & '{app}\install.ps1' -Restore -Target '{app}'"; StatusMsg: "Restoring the HTC driver..."; Flags: runhidden; RunOnceId: "RestoreHtc"
; 2) Re-enable HTC's VIVE Runtime Service (best effort).
Filename: powershell.exe; Parameters: "-NoProfile -ExecutionPolicy Bypass -Command & '{app}\vive-runtime.ps1' -Enable"; StatusMsg: "Re-enabling HTC VIVE Runtime Service..."; Flags: runhidden; RunOnceId: "EnableHtc"

[UninstallDelete]
; install.ps1 copied the driver into {app}; Inno did not extract it there,
; so remove the directory explicitly.
Type: filesandordirs; Name: "{app}"