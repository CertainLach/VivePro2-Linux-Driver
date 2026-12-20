# Plan: CI-built installer + driver switch tool

Branch: `installer-swap-tool` (off `master` @ `202bc66`).
Goal: (1) users install the Vive Pro 2 driver **without a compiler**, via GitHub Actions
artifacts; (2) a **small tool** to swap the active SteamVR HMD driver between *this* driver
and HTC's `viveVR`, replacing the current two-script + elevation dance.

---

## Status (implemented on this branch)

- `dist/switch-gui.ps1` + `dist/Switch.bat` — WinForms **switch GUI** (live status, switch to
  Vive Pro 2 / HTC, log). Reuses the `install.ps1` / `vive-runtime.ps1` logic and paths;
  self-elevates via UAC. Logic verified against this machine (detects the active driver,
  service state, and both install paths).
- `dist/Install.bat` + `dist/README-INSTALL.txt` — zip install path + user docs.
- `dist/install.ps1` — now also ships the switch GUI to the install dir, and **stops SteamVR**
  before copying so the driver DLL is never locked.
- `installer/setup.iss` — **Inno Setup installer**: stages the payload into `{tmp}` (auto-cleaned),
  runs `install.ps1` (copy + register), disables the HTC service; uninstall stops SteamVR, restores
  HTC registration, re-enables the service, and deletes the dir.
- `.github/workflows/ci.yml` — build driver + PowerShell syntax check on push/PR.
  `.github/workflows/release.yml` — on a `v*` tag: build driver, zip payload, compile the Inno
  `Setup.exe`, and publish a GitHub Release with both.

Decisions (per "use whatever is reusable ... proceed"):
- Switch GUI = **PowerShell WinForms** (reuses the existing ps1 logic; no new toolchain; CI bundles it).
- Installer = **Inno Setup**, compiled **in CI** (the CI-built artifact).
- `default.vrsettings` resolution **left unchanged** (still ships `5`); the re-install-resets-mode
  caveat is flagged under Risks for a follow-up decision, not changed here.

---

## 1. What already exists (verified on this machine)

| Piece | What it does | Elevation |
|---|---|---|
| `dist/install.ps1` | Copies manifest + `bin\win64` + `resources` + itself + `vive-runtime.ps1` into `%LOCALAPPDATA%\VivePro2-Driver`, **removes every registered `viveVR` driver**, then `vrpathreg adddriver`s ours. `-Restore` removes ours and re-adds HTC. | none (works non-elevated) |
| `dist/vive-runtime.ps1` | Disables (default) / enables (`-Enable`) the **VIVE Runtime Service** + kills HTC processes. | **admin** (`#Requires -RunAsAdministrator`) |
| `dist/build-windows.ps1` | `cargo build --release -p driver-vivevr`; copies `target\release\driver_vivevr.dll` → `driver_viveVR.dll`; copies lens-distort DLLs from `dist\bin\linux64\lens-distort`. | none |
| Tracked in git | `dist/bin/linux64/lens-distort/{LibLensDistortion,opencv_world346,msvcp140,ucrtbase,vcruntime140}.dll` (PE files) + `driver_viveVR.so`. **CI needs to build no C++.** | — |
| Workspace | `members = ["crates/*", "bin/*"]`; `bin/` holds `driver-vivevr`. | — |

Current registrations (`vrpathreg show`): `viveVR → C:\Users\marian\AppData\Local\VivePro2-Driver`
(ours) and `vive_eyes → …\VIVEDriver\App\openvr_driver\vive_eyes` (HTC). This shell is
**non-elevated** and `vrpathreg show` works — registration does not require elevation here.
HTC default path: `${env:ProgramFiles(x86)}\Steam\steamapps\common\VIVEDriver\App\ViveVRRuntime\ViveVR_openvr_driver\ViveVR`.

**Gaps the new work must fill:** no CI (no `.github/workflows`), no double-clickable installer,
and swapping = run `install.ps1 -Restore` **plus** a separate admin `vive-runtime.ps1 -Enable`,
with no state reporting and no SteamVR stop/restart.

---

## 2. Design

### A. Switch tool — `switch.ps1` (Phase 1), optional compiled `switch.exe` (Phase 3)

A single entry point that unifies the existing scripts and adds what's missing:

- `switch.ps1 status` — parse `vrpathreg show`; report which `viveVR` is active (ours/HTC/none),
  whether `%LOCALAPPDATA%\VivePro2-Driver` is installed, HTC path presence, and VIVE Runtime Service state.
- `switch.ps1 to vivepro2` — stop SteamVR (`vrserver`/`vrcompositor`) → `vrpathreg removedriver` HTC →
  `adddriver` ours → disable VIVE Runtime Service → optionally restart SteamVR.
- `switch.ps1 to htc` — stop SteamVR → remove ours → `adddriver` HTC (auto-detect path, `--htc-path` override)
  → enable VIVE Runtime Service → optionally restart SteamVR.
- Bare `switch.ps1` → interactive menu (1/2/3 + confirm).

Behavior rules:
- **Idempotent**: already-on-target ⇒ report and exit 0.
- **Atomic registration**: always remove-all-then-add (install.ps1 already does this); never leave two `viveVR` entries.
- **Elevation**: registration works non-elevated; the *service* toggle needs admin ⇒ the tool self-elevates
  (single UAC prompt) when it must touch the service, or `--no-service` skips it with a warning.
- **Do not touch `vive_eyes`** — proven harmless alongside our driver.
- Reuses `install.ps1` / `vive-runtime.ps1` logic rather than reimplementing; it is the orchestrator.

> Phase 1 ships this as PowerShell (reuses proven code, zero new language surface). Phase 3 optionally
> recompiles the same logic as a Rust `bin/switch` exe for a standalone double-clickable tool — CI makes
> that near-free, but it's only worth it if the `.ps1` execution-policy friction bites.

### B. CI pipeline — `.github/workflows/`

- **`ci.yml`** (push / PR): `windows-latest`, Rust toolchain (`dtolnay/rust-toolchain@stable`),
  `cargo build --release -p driver-vivevr` (+ `cargo test` if green), upload the DLL as a build artifact.
  Fast feedback that the driver still compiles.
- **`release.yml`** (tag `v*`): build, then stage the payload and zip it:

  ```
  VivePro2-Driver/
    Install.bat                     # double-click → powershell -EP Bypass -File install.ps1
    install.ps1                     # first-time copy + register
    switch.ps1                      # ongoing swap (also copied into install dir)
    vive-runtime.ps1
    driver.vrdrivermanifest
    bin/win64/driver_viveVR.dll     # renamed from driver_vivevr.dll
    bin/win64/lens-distort/*.dll    # copied from tracked dist/bin/linux64/lens-distort
    resources/settings/*.vrsettings
    README-INSTALL.txt
  ```

  Create a GitHub Release with `VivePro2-Driver-<tag>-win64.zip`. **No compiler required for users.**

### C. Installer — Inno Setup (Phase 2)

- `installer/setup.iss`: per-user install to `{localappdata}\VivePro2-Driver`, bundles the same payload,
  `[Run]` post-install = stop SteamVR + register (call the switch logic or `vrpathreg` directly),
  `PrivilegesRequired=admin`. Uninstall = switch back to HTC + remove files.
- Build in CI: `choco install innosetup` → `iscc installer\setup.iss` → attach `Setup.exe` to the release.
- This is what *fully replaces the ps scripts* for end users: download → double-click `Setup.exe`.

---

## 3. Work items

**Phase 1 — CI + zip + switch.ps1**
1. `dist/switch.ps1` (status / to vivepro2 / to htc / SteamVR stop-restart).
2. `dist/Install.bat` + `dist/README-INSTALL.txt`.
3. `.github/workflows/ci.yml`.
4. `.github/workflows/release.yml` (zip artifact).
5. Push branch, watch Actions, download artifact, sanity-check layout.
6. *(user)* install from the zip on this machine; verify image + tracking.

**Phase 2 — Inno Setup**
7. `installer/setup.iss`.
8. Add Inno job to `release.yml`.
9. *(user)* install → image+tracking; uninstall → HTC restored; reinstall → ours.

**Phase 3 (optional)**
10. Rust `bin/switch` exe replacing `switch.ps1` invocations.

---

## 4. Testing

- CI builds clean; zip layout matches `dist/`.
- On this machine: install (start at **mode 0**, non-DSC, to isolate installer issues from the DSC path),
  verify image + lighthouse tracking; `switch to htc` → HTC image; `switch to vivepro2` → back.
- Phase 2: uninstall restores HTC, reinstall restores ours.
- Confirm the reconnect supervisor is untouched (this branch changes **no driver runtime code**).

---

## 5. Risks / open items

- **SmartScreen** on unsigned exe/dll ⇒ "More info → Run anyway". Code signing deferred (costs money).
- **vrpathreg elevation**: registration empirically fine non-elevated; only the service toggle needs admin.
- **HTC path auto-detect** depends on the VIVEDriver layout; provide `--htc-path` override.
- **`vive_eyes`** left registered — proven harmless; do not manage it.
- **`default.vrsettings` mismatch**: `dist/` ships `resolution: 5`, the installed copy is `4`. `install.ps1`
  force-copies `resources`, so a re-install **resets the mode to 5** (4896×2448@120, DSC). Decide the shipped
  default before tagging a release (see decision points).
- Where `vrpathreg` persists registrations was **not** located (not in HKCU/HKLM Valve, not `Steam\config`,
  not in scanned files). Irrelevant to this plan — `vrpathreg` is the interface and works — but noted.

---

## 6. Decision points (need user input)

1. **Phase 1 entry point**: `switch.ps1` (recommended — reuses tested scripts) vs. compiled `switch.exe` now?
2. **Shipped default resolution**: keep `5`, change `dist/` default to `4` (matches this machine), or leave
   `5` and document "set your mode in SteamVR settings after install"?
3. **Phase 2**: build the Inno `Setup.exe`, or is the zip + `Install.bat` enough for now?
