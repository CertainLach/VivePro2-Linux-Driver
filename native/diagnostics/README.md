# Native Windows diagnostics

This directory contains optional experiments used while investigating HTC's Windows runtime. They are **not required by the replacement driver** and are not installed by `dist/install.ps1`.

The production driver uses SteamVR lighthouse for tracking and DirectMode 009, replaces only the HMD display component, and communicates with the headset directly through `vive-hid`. It does not load these diagnostic tools or HTC's HVR/ViveVRSDK libraries.

Build outputs under each tool's `bin` and `build` directories are ignored.

## DirectMode 009 proxy

`directmode009-proxy` wraps the stock HTC `driver_viveVR.dll`. It translates SteamVR DirectMode 009 submit layers to HTC's 007 layout and logs presentation and frame-timing behavior.

Purpose:

- Test whether SteamVR ABI differences caused jitter with the stock HTC driver.
- Observe prediction timestamps, reprojection flags, throttling, and frame counters.
- Preserve HTC's hardware initialization while intercepting DirectMode calls.

Result: the proxy operated, but did not resolve the measured jitter. It is not used by the replacement driver.

The installer requires the exact supported stock DLL (SHA-256 `E9E4DFA233DAD16C066ADD2194F087BC75837DF00E9E13A7215EDA4793F8E0BB`). Close SteamVR and VIVE Console before building or installing it:

```powershell
powershell -ExecutionPolicy Bypass -File native/diagnostics/directmode009-proxy/build.ps1
powershell -ExecutionPolicy Bypass -File native/diagnostics/directmode009-proxy/install.ps1
```

To remove the proxy registration and restore HTC's driver:

```powershell
powershell -ExecutionPolicy Bypass -File native/diagnostics/directmode009-proxy/install.ps1 -Restore
```

If `VIVE Runtime Service` was disabled for the replacement, restore it separately with `dist/vive-runtime.ps1 -Enable` from Administrator PowerShell.

## HVR initialization probe

`hvr-init-probe` is a native executable used to explore `ViveVR_api.dll`, `HVR_Init`, internal interfaces, and the compositor named-pipe protocol.

Purpose:

- Determine which HTC processes and interfaces participate in panel/compositor startup.
- Compare application types 3 and `0x14`.
- Observe display-mode commands and compositor registration.

Result: HVR initialization alone did not provide a usable standalone display path. HTC's server, compositor protocol, and GPU DirectMode initialization remained involved. The successful panel-power discovery was implemented directly in `vive-hid`; the probe is not part of the driver.

Build from the repository root:

```powershell
powershell -ExecutionPolicy Bypass -File native/diagnostics/hvr-init-probe/build.ps1
```

The isolated runner must be started from **Administrator PowerShell**:

```powershell
powershell -ExecutionPolicy Bypass -File native/diagnostics/hvr-init-probe/run-isolated.ps1
```

The runner stops Vive/SteamVR processes, controls `VIVE Runtime Service`, suppresses selected HTC processes during the probe, and restores the service's previous running state afterward. It is a research tool, not a rendering test or an installation step.
