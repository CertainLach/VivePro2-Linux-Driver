# Windows support (experimental)

The driver can replace HTC's `viveVR` OpenVR driver on Windows while SteamVR's lighthouse driver continues to provide tracking and DirectMode presentation. VIVE Console does not need to run during normal use.

Tested with SteamVR 2.19.7, [openhouse](https://github.com/YusufOzmen01/openhouse), a wired Vive Pro 2, and an AMD Radeon RX 7800 XT. SteamVR Home and Beat Saber were exercised at 2448x1224 and 4896x2448, both at 120 Hz.

## What the Windows port provides

- Native HTC lens-distortion loading and per-eye/RGB distortion.
- Headset codec, brightness, and panel-power initialization.
- DirectMode 009 through SteamVR's lighthouse component.
- Resolution and refresh-rate selection in SteamVR settings.
- Panel ready/standby handling and clean HID worker shutdown.
- An installer that registers the replacement without replacing HTC or SteamVR binaries.

Headset volume/microphone mixer controls, runtime refresh-rate switching, eye-tracked foveation, and hidden-area mesh generation are not implemented.

## Requirements

- SteamVR and HTC VIVEDriver installed.
- Rust with the MSVC toolchain.
- Visual Studio C++ build tools.
- PowerShell.
- openhouse replacement for lighthouse.

Keep VIVEDriver installed even when its runtime service is disabled. It provides the HTC device software and a driver to restore later.

## Build and install

Close SteamVR and VIVE Console, then run these commands from the repository root:

```powershell
powershell -ExecutionPolicy Bypass -File dist/build-windows.ps1
powershell -ExecutionPolicy Bypass -File dist/install.ps1
```

The installer copies the package to `%LOCALAPPDATA%\VivePro2-Driver` and registers it with SteamVR through `vrpathreg`. The installation directory also contains `install.ps1` and `vive-runtime.ps1` for later maintenance.

## Prevent VIVE Console from capturing the headset

`VIVE Runtime Service` starts HTC's server and compositor when the link box appears. Leaving it active while using the replacement can produce black output, synchronization errors, or color corruption.

Run this command once from **Administrator PowerShell**:

```powershell
powershell -ExecutionPolicy Bypass -File dist/vive-runtime.ps1
```

This stops HTC runtime processes and disables the service, including across link-box power cycles and reboots. It does not stop or disable SteamVR.

## Recommended Windows settings

Disable **Hardware-Accelerated GPU Scheduling (HAGS)** in Windows graphics settings and reboot after changing it. On the tested AMD system, HAGS produced repeated GPU-fence failures and substantially more compositor signal-thread timeouts.

Leave VIVE Console closed and start SteamVR normally. The current HAGS and HTC runtime state can be checked in PowerShell:

```powershell
Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers' -Name HwSchMode
Get-Service 'VIVE Runtime Service'
```

`HwSchMode = 1` means HAGS is disabled in the stored configuration.

## Display modes

Change **SteamVR Settings → Vive Pro 2 → Resolution and refresh rate**, then restart SteamVR. Runtime refresh-rate changes are deliberately not advertised.

| ID  | Resolution | Refresh rate |
| --- | ---------- | ------------ |
| 0   | 2448x1224  | 90 Hz        |
| 1   | 2448x1224  | 120 Hz       |
| 2   | 3264x1632  | 90 Hz        |
| 3   | 3680x1836  | 90 Hz        |
| 4   | 4896x2448  | 90 Hz        |
| 5   | 4896x2448  | 120 Hz       |

Modes 1 and 5 received the most Windows testing. Mode 5 has four times as many pixels as mode 1. SteamVR Home showed much higher GPU load and reprojection at mode 5; lowering SteamVR Home's per-application render scale or using mode 1 gives it more frame-time headroom. Beat Saber performed substantially better than SteamVR Home in the measured mode 5 session.

Brightness and microphone noise cancellation use the `vivepro2.brightness` and `vivepro2.noiseCancel` settings documented in `README.md`.

## DirectMode architecture

The replacement supplies display geometry, lens distortion, and headset configuration. SteamVR's lighthouse driver supplies tracking, poses, swap textures, and `IVRDriverDirectModeComponent_009`.

The active replacement does not load HTC's viveVR, HVR, or ViveVRSDK libraries. No HTC DirectMode proxy or VIVE Console compositor is required.

Optional reverse-engineering tools are kept under [`native/diagnostics`](native/diagnostics/README.md). They are not installed by `dist/install.ps1`, are not part of the replacement driver, and are not needed for normal use.

## Known limitations

- Windows support remains experimental; some dropped/reprojected frames and compositor signal-thread warnings remain.
- A display-mode change requires a SteamVR restart.
- SteamVR Home can be significantly more demanding at 4896x2448 than at 2448x1224.
- HMD volume and mute buttons do not yet control the Windows mixer.
- Vive Console and HTC OpenXR utilities require the HTC runtime service to be restored.
- The SRanipal package contains Vive Pro Eye APIs, but eye tracking and foveated rendering are not integrated into this OpenVR driver.

## Restore HTC's driver and VIVE Console

Close SteamVR, then run from the repository:

```powershell
powershell -ExecutionPolicy Bypass -File dist/vive-runtime.ps1 -Enable
powershell -ExecutionPolicy Bypass -File dist/install.ps1 -Restore
```

Run the first command from **Administrator PowerShell**. It restores `VIVE Runtime Service` to Automatic startup. The second command registers HTC's `viveVR` driver again. Start VIVE Console and allow its normal startup sequence to complete before using SteamVR with HTC's driver.
