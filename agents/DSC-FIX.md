# Vive Pro 2 on NVIDIA — DSC display modes (4 & 5): RESOLVED

Condensed record of the DSC investigation + fix (merges the old `HANDOFF.md`
and `MODE4-INVESTIGATION.md`). The full session-by-session trace is preserved in
git history (commit `3385e9a`) and a temp backup; do **not** re-derive anything
marked verified here, and do not repeat the dead ends below.

## Result (verified on this machine)

- **Mode 4** (`4896x2448@90`) and **Mode 5** (`4896x2448@120`) — the two DSC
  modes — now render correctly in-headset through the replacement driver on
  Windows 11 / RTX 5090 / NVIDIA 616.92.
- In-process only (no HTC-style second compositor process), OpenHouse tracking
  intact.
- Compositor-side proof (`Steam\logs\vrcompositor.txt`):
  `Selected: width=4896 height=2448 refresh=90000/1000` (and `120000/1000` at
  mode 5), `[NvAPI] Current headset frequency: 90.02/120.02Hz`, **no** NVAPI
  `-225/-226/-227`, **no** "Failed to set display mode". `vrserver.txt` shows
  the replacement active and no prop-write failures.

## Environment

- Windows 11, NVIDIA GeForce RTX 5090, driver 616.92.
- HMD: Vive Pro 2, serial `LHR-xxxxxx` (redacted), HID `USB\VID_0BB4&PID_0342`.
- Steam at `C:\Program Files (x86)\Steam`; SteamVR 2.19.7.
- Real panel: 2448x2448 per eye, combined 4896x2448. Lower modes are upscaled by
  the headset. Mode is selected in `steamvr.vrsettings`:
  `"vivepro2" : { "resolution" : N }` (then restart SteamVR).
- The replacement `viveVR` driver is registered from `%LOCALAPPDATA%\VivePro2-Driver`.
  VIVE Runtime Service disabled during tests.
- The user wears the headset for every display test and reports what they see.
  SteamVR must be stopped before reinstalling the driver DLL (it is loaded).

## Mode table (replacement ids, `VIVE_PRO_2_MODES` in `crates/vive-hid/src/lib.rs`)

| id | size | Hz | DSC? |
|----|------|----|------|
| 0 | 2448x1224 | 90 | no |
| 1 | 2448x1224 | 120 | no |
| 2 | 3264x1632 | 90 | no |
| 3 | 3680x1836 | 90 | no |
| 4 | 4896x2448 | 90 | **yes** |
| 5 | 4896x2448 | 120 | **yes** |

Modes 0–3 fit uncompressed over HBR3. Modes 4–5 need DSC (4896x2448 at the
exposed 1543.47 MHz pixel clock is ~37 Gbps uncompressed > HBR3x4 ~25.9 Gbps).

> Numbering warning: HTC's internal `ResolutionMode` differs. HTC
> `ResolutionMode:3` = replacement mode 4 (@90); HTC `ResolutionMode:4` =
> replacement mode 5 (@120). Trust the resolution/refresh in logs, not the mode
> number.

## Root cause and fix

**Root cause.** SteamVR's compositor NvAPI DirectMode backend (the replacement's
presentation path) reads OpenVR properties **2110/2111/2112**
(`Prop_DSCVersion_Int32` / `Prop_DSCSliceCount_Int32` / `Prop_DSCBPPx16_Int32`)
at mode-set and enables DSC **only when version != 0**. The replacement never
wrote them, so they stayed 0 → the compositor brought the display up with the
GPU DSC encoder off/default-bpp, while the panel's decoder is fixed at 8.0 bpp →
slice-decode desync → blocky **pink noise** at modes 4–5. (Same failure class as
the Linux/AMD case where the EDID DSC bpp had to be forced.)

**The fix (Path B — mode-aware, in-process, no NVAPI).** The replacement driver
writes the three DSC props on the HMD property container at `Activate`, using the
exact values HTC uses:

- `4896x2448` (any refresh, i.e. modes 4 **and** 5) → `2110=17, 2111=8, 2112=128`
- every other mode → `2110=0, 2111=0, 2112=0` (DSC off; `sliceCount=8` is
  specific to 4896 width, so a stale value must not leak into lower-res modes)

Why Path B over the config.json alternative (Path A): the replacement *is* the
HMD driver (robust, mode-aware), whereas the lighthouse `dsc_*` JSON keys are
global-per-HMD (not mode-aware) and depend on the stock lighthouse prop-set
running. The props path is the same Valve-shipped NvAPI DirectMode mechanism that
drives the DSC-capable Index, so it is callable without the vendor-gated API.

### DSC ground truth (do not re-derive)

`version = 17, sliceCount = 8, outputBpp = 128` — recovered from HTC's own
`ViveVRCompositor` logs at
`C:\ProgramData\HTC\ViveSoftware\ViveVRRuntime\logs\vrcompositor_*.txt`
(`Set DSC parameter: version = 17, sliceCount = 8, outputBpp = 128`), **identical
at 90 Hz and 120 Hz** (same resolution → 8 slices; panel-fixed 8.0 bpp; same DSC
version). `outputBpp 128 = 8.0 bpp x16`, independently matching the EDID VESA
block below. HTC and Valve write these same integers into the same NVIDIA
DirectMode mode-struct fields, and NVIDIA validates them against the sink
identically — so 17/8/128 is directly reusable.

### EDID evidence (HTC `ViveDisplayChecker.exe -enum_disp d222`)

Modes 4 and 5 EDIDs are identical in every DSC-relevant field:

- DisplayID 2.0, header `70 20 79 07 00`; one Type VII timing (tag `0x22`,
  rev 1, **DSC pass-through bit set**), pixel clock 1,543,470 kHz, 4896x2448
  (mode 4 V total 3432 ~90 Hz; mode 5 V total 2574 ~120 Hz).
- VESA vendor block `7e 00 07 3a 02 92 81 00 08 00`: OUI `3a 02 92`,
  `dsc_bpp_int=8`, `dsc_bpp_fract=0` → target DSC bpp **8.0 (=128 x16)**.
- The EDID carries **only** the bpp target — no DSC version or slice count
  (those live in the HMD decoder firmware / HTC's DB, which is why the log
  capture above was needed).

## Why AMD worked without this (and NVIDIA didn't)

The panel is the constant, the driver is the variable. The VP2 panel's DSC
decoder is hard-fixed at 8.0 bpp, advertised in the EDID two ways: a DisplayID
Type VII timing with the DSC pass-through bit set (timing valid only at that
fixed bpp), and a VESA vendor-block target (`dsc_bpp_int=8`, `dsc_bpp_fract=0`
→ `8×16+0 = 128 x16 = 8.0 bpp`). The GPU DSC encoder must emit a stream at
exactly 8.0 bpp or the slices desync into pink noise.

- **AMD (Windows):** AMD's driver configures the encoder from the panel's own
  advertised DSC capability (EDID fixed-bpp target / DPCD) at modeset, so it
  lands on 8.0 bpp by itself — SteamVR never had to hand it DSC parameters.
  Hence modes 4/5 worked out of the box on the RX 7800 XT. The repo's Linux
  work shows this is the load-bearing mechanism: `kernel-patches/0002` parses
  the target (`dp_dsc_bpp = int*16 + fract`), `0003` ("drm/amd: use fixed dsc
  bits-per-pixel from edid") feeds it into the AMD stream timing, and the
  README notes "without this patch highest resolution modes will not work."
  (On Linux, amdgpu's patch had to *add* that respect; AMD's Windows driver
  evidently already does the equivalent.)
- **NVIDIA (Windows):** SteamVR presents through the compositor's NvAPI
  DirectMode backend, which does **not** auto-read the EDID DSC target. It
  enumerates 4896×2448 as DSC-off (`version=0`) and only enables the encoder
  when the driver supplies version/slice/bpp via props 2110/2111/2112 — which
  is exactly what this fix does.

Cross-check: the EDID VESA block, the Linux patch target, and HTC's log
(`outputBpp=128`) independently agree on 8.0 bpp. HTC works on both vendors
because it forces the encoder itself; the replacement now does the same on
NVIDIA via Valve's public props route.

Caveat: the NVIDIA side is verified on this machine; the AMD-Windows behavior
is the repo author's reported result (consistent with the EDID/patch mechanism)
and was not RE'd here (no AMD card on this box).

## Code changes (the fix)

- `bin/driver-vivevr/src/settings.rs` — added `PropertyValue::Int32(i32)`
  (tag `k_unInt32PropertyTag`, size 4) so `set_properties`/`WritePropertyBatch`
  can write Int32 props (it previously only supported Float/FloatArray/Bool).
- `bin/driver-vivevr/src/driver/hmd.rs` — `set_hmd_properties` computes
  `let dsc_on = mode.width == 4896 && mode.height == 2448;` and writes
  `Prop_DSCVersion_Int32 / Prop_DSCSliceCount_Int32 / Prop_DSCBPPx16_Int32` =
  `(17, 8, 128)` when on, else `(0, 0, 0)`.
- `crates/openvr/src/lib.rs` already defined the three prop enums + tag; no change.

Build: `cargo build --release -p driver-vivevr` (or
`dist/build-windows.ps1`). Install: `dist/install.ps1` with SteamVR stopped.
Restore HTC: `dist/install.ps1 -Restore`. Service toggle (admin):
`dist/vive-runtime.ps1` (`-Enable` restores HTC).

## Dead ends (do not repeat)

- **HID sequence exonerated.** The replacement's `dtd,N` → 10 ms → `chipreset`
  (exact HTC wired-NVIDIA sequence) changes nothing for the pink noise; the chip
  config is fine. A "sticky DSC flag" `mode,0,0,0` + second `chipreset` did not
  help either (dropped).
- **Lighthouse driver exonerated.** Valve stock and OpenHouse both produce pink
  noise pre-fix; HTC's control works even with OpenHouse. OpenHouse/lighthouse
  is tracking-only for the display question (HTC's control displays via its own
  `ViveLH` redirect, never through lighthouse).
- **`0x27xx` writes in HTC init are OpenVR property-container writes**
  (`IVRProperties::WritePropertyBatch`), **not** HID DSC commands. There is no
  hidden DSC-enable HID command.
- **VIVE Runtime Service / HTC processes do not interfere** (pink noise persisted
  with them stopped/disabled).
- **Public NVAPI has no DSC/DirectMode functions.** The official headers/CHM omit
  them; they are internal-only, resolved by hardcoded ID via `nvapi_QueryInterface`.
  DSC params appear publicly only as error codes: `-225` INVALID_DSC_VERSION,
  `-226` INVALID_DSC_SLICECOUNT, `-227` INVALID_DSC_OUTPUT_BPP.
- **NVIDIA gates the VR DSC PPS config** behind the vendor-only VRWorks DirectMode
  API (approved-HMD-vendor only; the public VRWorks SDK has no DSC-PPS config).
  HTC is an approved vendor with a proprietary pipeline. The replacement is not —
  but Valve's `vrcompositor` NvAPI DirectMode + props path **is** callable by
  non-vendor code (Valve ships it), which is what makes Path B work.
- **Linux kernel patches 0002/0003 are AMD DRM-kernel patches** — only the
  EDID bpp parse (`bpp_x16 = int*16 + fract` → VP2 = 128) and the "force fixed
  bpp" concept are reusable, not the code.
- **`NvAPI: Format=28`** in the debug dump is the compositor's render-target
  format (DXGI `R8G8B8A8_UNORM`), **not** one of the enumerated display formats
  (21/22/31/32/113) — different fields.
- **`NVAPI_DEBUG_DISPLAY_MODES` per-mode dump showing `dsc version=0`** is
  NVIDIA's *enumeration* report, **not** the props-applied DSC at mode-set. The
  props path is what matters (and it works). Do not "fix" the dump.
- **Proximity/panel**: proximity works (230–446 worn, flaps below 150); the
  replacement's panel-ready buffer is byte-identical to HTC's `ExecuteChangeState`.

## HTC driver reference (condensed)

HID feature reports (report id `0x04`) — the complete send set:

| function | sends |
|----------|-------|
| `ExecuteSetDisplayMode` | `mode,0,0,0` (MST/DSC/AMDGPU off) |
| `ExecuteSetDisplayFPS` | `dtd,<1..5>` |
| `ExecuteChangeState` | feature `0x2978`: 0x7a wake, 0x7c standby, 0x7b sleep |
| `ExecuteSettingWirelessDisplay` | `wireless,<0/1>` |
| `ExecuteSetHMDBrightness` | `setbrightness,<b>,1000,1000` |
| — | `chipreset` (no args) |

Init order (wired): property init → `dtd,N` → sleep 10 ms → `chipreset`. On
NVIDIA, `CheckDPConnection` returns **-10** ("display not in NV whitelist") →
takes the normal path (no DP-status poll / recovery reset). HTC's DSC forcing is
in `ViveVRCompositor.exe` (queries its own SDK, applies via dynamic internal
NVAPI) — that exact path is vendor-gated and was **not** replicated; the props
path above achieves the same GPU-side DSC config through Valve's public
DirectMode route.

## Practical notes

- PowerShell: `${env:ProgramFiles(x86)}` needs **braces**; no heredocs (write
  scripts with the write tool).
- SteamVR logs: `C:\Program Files (x86)\Steam\logs\vrserver.txt`,
  `vrcompositor.txt` (rotates to `.previous.txt` on restart).
- HTC logs (DSC ground truth): `C:\ProgramData\HTC\ViveSoftware\ViveVRRuntime\logs\`.
- HTC EDID/mode tool:
  `...\VIVEDriver\App\ViveVRRuntime\ViveVR\Utility\ViveDisplayChecker.exe -enum_disp d222`.
- Diagnostic env var (removed after the fix): `NVAPI_DEBUG_DISPLAY_MODES=1`
  (user scope) makes the compositor dump its NvAPI mode list to `vrcompositor.txt`.

## Key files

- `bin/driver-vivevr/src/driver/hmd.rs` — `set_hmd_properties` (the DSC gate).
- `bin/driver-vivevr/src/settings.rs` — `PropertyValue::Int32` + `set_properties`.
- `crates/openvr/src/lib.rs` — prop enums 2110/2111/2112, `k_unInt32PropertyTag`.
- `crates/vive-hid/src/lib.rs` — `VIVE_PRO_2_MODES` mode table, `set_mode`.
- `dist/install.ps1`, `dist/build-windows.ps1`, `dist/vive-runtime.ps1`.
- `WINDOWS.md` (repo root) — user-facing doc.