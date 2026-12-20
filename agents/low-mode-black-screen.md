# Low-mode black screen after a DSC session (video-bridge latch)

## Problem

Modes 0–3 (2448×1224@90, 2448×1224@120, 3264×1632@90, 3680×1836@90) render a
**black screen** when the video bridge was previously driven in a DSC mode
(4 = 4896×2448@90, 5 = 4896×2448@120).

Repro: power-cycle linkbox → start a mode-5 session (works, DSC latches) →
quit → start mode 0 → black. The stuck state **survives SteamVR restarts**;
only a **linkbox power-cycle** clears it (all modes then work once after the
cold reset). HMD serial redacted: `LHR-xxxxxx`, HID `USB\VID_0BB4&PID_0342`.

## GPU side is proven healthy — do not re-investigate

`vrcompositor.txt` in low modes shows: correct non-DSC timings enumerated
(`dsc: mode=0 version=0` on every mode), `Selected: 2448x1224 refresh=90000/1000`,
real vsync ~90.03 Hz, `Initializing timing resources`, `Headset is using direct
mode`. The GPU sends a clean uncompressed signal; the failure is **bridge →
panel** inside the HMD. EDID cannot be hardcoded from an OpenVR driver (no
such API; EDID lives sink↔GPU).

## Probe history — all five candidates FAILED

Probe infrastructure: `vivepro2.probeSeq` (immediate pass, after `read_config`,
low modes only) + `vivepro2.probeLateSeq`/`probeLateDelay` (background thread
pass after the compositor modesets). Tokens: `wait:<ms>`,
`panel:off|standby|ready`, `creg:<codecreg=...>`, else raw 0x2970 command.
Logged under `PROBE:` / `PROBE-LATE:` in `vrserver.txt`.

| # | Sequence (timing) | Result |
|---|------------------|--------|
| 1 | `mode,0,0,0` (immediate) | Black. **But the bridge reacted**: the compositor then enumerated a 120 Hz variant of 2448×1224 and selected it for a 90 Hz mode → the bridge is NOT deaf to HID while stuck; it re-latched its advertised timing. Dropped as harmful. |
| 2 | `panel:standby;wait:1500;panel:ready` (immediate) | Black. (See LED finding — this never touched panel power.) |
| 3 | `panel:off` (0x7b) `;wait:1500;panel:ready` (immediate) | Black. (Same caveat.) |
| 4 | `chipreset` **late** (~3.7 s after `Creating nvapi display`, i.e. after modeset — the HTC-mimicking double reset) | Black. |
| 5 | `set_mode` timing experiment (10 ms spacing + 1 s post-chipreset settle) | Black (pre-dates the probe infra; still in working tree). |

Black occurred at both 90 Hz and 120 Hz selection → refresh-rate mismatch is
not the cause (`steamvr.preferredRefreshRate = 120` is a red herring).

## Reverse-engineering findings (2026-12-20)

Sources: HTC runtime logs (`C:\ProgramData\HTC\ViveSoftware\ViveVRRuntime\logs\`,
user ran it 3× that day: mode 3 @14:05/15:23, mode 4 @120 at 17:21) and the
Linux driver's own `vivectl` tool (git history, commits `5de8b6b` et al).

1. **HTC init = double `chipreset`.** From the HTC `Driver_*.txt` log:
   `wireless,0` → `dtd,N` → `chipreset` → [compositor modeset ~5 s] →
   **`chipreset` again** (`excute reset DP chip`, ~5.2 s after the first).
   We fully replicated the second reset (candidate #4) — **did not clear the
   latch**. So HTC's *HID* sequence contains nothing we haven't done.
2. **The 0x2978 "panel state" byte is actually LED state.** `vivectl` labels
   `data[41]` = 0x7a/0x7b/0x7c as `LedState::On` ("bright green") /
   `LedState::Sleep` ("green"), same report structure as our
   `set_panel_state` (`data[6]=2`, `data[41]=state`). Its comment: "vive
   console also sends c here, but i see no difference between b and c".
   ⇒ Our `panel:standby`/`panel:off` probes (#2, #3) only toggled the HMD
   LED. **A real HID panel-power cycle has never been tested.**
3. **The `mode` command's real semantics**: `vivectl` sends
   `mode,{mst},{dsc},{amdgpu}` — Multi-Stream-Transport / Display-Stream-
   Compression / unknown third flag. `mode,0,0,0` = DSC off (candidate #1).
   The bridge reacted to it (#1) but stayed black.
4. **`vivectl Magic`** = full Windows-captured init: two status-polling
   0x2978 reports, one unknown binary blob (ASCII fragment `r_vive_b` +
   timing-like LE values), LED on, `setbrightness,130`, noise-cancel off,
   `wireless,0` → `dtd,0` → `chipreset`. Nothing video-related beyond what we
   already do. `vivectl Mode` = `mode,flags` → `wireless,0` → `dtd,N` →
   `chipreset` ("set_mode does strage things without DP reset").
5. Old-master prior art: `chipreset` **drops and re-enumerates the HMD's HID
   interface** (`wait_for_reconnect` consumed the stale handle) — so chipreset
   does reboot at least the MCU/USB side. The latch survives that.

## Open hypotheses

- **H1**: the latch lives in the bridge's video engine and is immune to HID;
  only a power-on reset (linkbox) reloads it. Supported by: every HID command
  fails; only the power-cycle works; chipreset reboots USB/MCU yet the latch
  survives.
- **H2**: the latch involves the **DP link state**, and a full link retrain
  clears it. HTC's *own compositor* (ViveVRCompositor, NvAPI-level) may do
  something our SteamVR compositor's modeset doesn't. (Untested.)

## DECISIVE RESULT (2026-12-20 ~20:18-20:20): HTC also cannot do low modes on a latched bridge

User ran the **HTC runtime** with the bridge stuck (no linkbox power-cycle),
switching modes at runtime via the Vive Console. Vive Console resolution map
(note the UI label typos): Performance=2448×1224@120 (our mode 1),
Balanced=3264×1632@90 (mode 2), **High=3672×1836@90 (mode 3)**,
Ultra=4896×2448@90 (mode 4), Extreme=4896×2448@120 (mode 5). HTC's internal
`ResolutionMode` is 0-based over a 5-entry list; its `dtd,N` = our mode id.

Runtime-switch sequences captured from HTC `Driver_*.txt` logs:

| Session | dtd | Sequence | Result |
|---------|-----|----------|--------|
| 20:18:09 | `dtd,4` (Ultra@90, DSC) | `wireless,0`→`dtd,4`→`chipreset`→[5.3 s]→`chipreset` | **image** |
| 20:19:03 | `dtd,3` (High@90, low) | `wireless,0`→`dtd,3`→`chipreset`→`chipreset`×4 (retries at :04,:21,:26,:36) | **BLACK** — gave up |
| 20:19:46 | `dtd,5` (Extreme@120, DSC) | `wireless,0`→`dtd,5`→`chipreset`→[5.3 s]→`chipreset` | **image** |

### Conclusions (H1 confirmed)

1. **HTC's runtime mode-switch is the identical HID sequence** it uses at boot:
   `wireless,0` → `dtd,N` → `chipreset` → (~5.3 s) → `chipreset`. It sends
   **no `mode,...` command** — HTC never uses the DSC-flag command at all.
2. **DSC modes (dtd,4 / dtd,5) work on the latched bridge; low mode (dtd,3)
   does not** — and HTC retries `chipreset` four times, all fail. So the
   failure is the **DSC→low (DSC-off) transition**, not our driver.
3. The bridge is **locked in DSC operation**: it accepts DSC input and can be
   switched *into* DSC at runtime, but **cannot be switched out to an
   uncompressed mode by any HID sequence** (ours, or HTC's full stack with
   retries). `mode,0,0,0` (candidate #1) is the only DSC-off command known and
   it failed too.
4. ⇒ **Nothing software-side clears the latch.** Only a linkbox power-cycle
   (bridge firmware reload) restores low modes. The user has NOT made it
   "more stuck" — it is the same latch, now proven software-immune.
5. A SteamVR/computer **restart will not clear it** (latch survives restarts).

### Remaining software angle (last resort, low odds)

The HTC failure was a *live* switch (compositor actively displaying). A
**Deactivate-time reprogram** differs: on SteamVR exit from a DSC mode, send
`wireless,0`→`dtd,0`→`chipreset` while tearing down (signal may already be
stopped), hoping the bridge accepts the DSC-off config when not mid-display.
**Test round 1 (latched bridge, 2026-12-20 ~20:25): FAILED to clear it.**
With `vivepro2.reprogramOnDeactivate=true`, `resolution=5`: started mode 5
(image; bridge latched), quit → `vrserver.txt` confirmed
`DEACTIVATE-REPROGRAM: bridge reprogrammed to mode 0 (was DSC mode 5)` fired
cleanly (no HID errors), then flipped `resolution=0` and restarted → the mode‑0
init was clean on the GPU side (`setting display mode 0`, correct uncompressed
timings `dsc: mode=0`, real vsync 90.03 Hz, LED woke bright green via
`set_panel_ready`) — **still black**. ⇒ A teardown‑time reprogram does NOT
clear an *already‑latched* bridge.

**Test round 2 (fresh latch) — NOT COMPLETED.** The canonical repro was:
power‑cycle linkbox (fresh bridge) → start mode 5 (the DSC session that
creates the latch) → quit (reprogram fires at teardown, while the bridge is
idle) → restart mode 0. It never ran: after the power‑cycle the HMD began
dropping off the USB bus at boot (next section), so the session could not
complete. Whether a teardown‑time reprogram PREVENTS a fresh latch stays
open; the conservative documented limitation for now is: **low modes need a
linkbox power‑cycle after any DSC session.**

## Second failure mode: HMD drops off the USB bus after power‑cycle (2026‑12‑20 late)

After several linkbox power‑cycles, recent boots fail *differently* from the
latch: ~6–8 s after the driver sets the mode, `vrserver.txt` logs
`lighthouse: <HMD>: disconnected -> uninitialized` — the HMD vanishes from
the USB bus — while the compositor modeset still succeeds (GPU side
healthy). Distinct from the latch (no image at all; the disconnect is
USB‑side, not bridge→panel). Survived a full wall‑power‑cycle of the
linkbox plus HMD button‑drain. On the same hardware the HTC runtime showed
an image in mode 4 (DSC) after a few Vive Console restarts ⇒ the
bridge/HMD hardware is fundamentally fine; most likely a marginal
USB/power state introduced by repeated hot power‑cycles (unconfirmed).
Unrelated same-evening hypothesis: a local LLM loaded in GPU VRAM
(possible out‑of‑VRAM) — no evidence linking the two.

## Final conclusion

- Low modes (0–3) are unusable after any DSC session (4/5): the video
  bridge latches in DSC and is **software‑immune** — proven against HTC's
  full runtime stack with 4 `chipreset` retries, and against our
  teardown‑time reprogram (round 1, failed).
- Only a linkbox power‑cycle (bridge firmware reload) clears it.
- Practical guidance: run modes 4/5 (DSC) as the default; treat low modes
  as "only after a fresh power‑cycle, and expect one shot".

## Recovery

A linkbox power-cycle always clears the latch; all modes then work once after
the cold reset. (A first start after power-cycling once crashed `vrserver.exe`
with `0xc0000409`/`ucrtbase.dll` — transient, not our DLL.)

## Working tree state

- Diagnostic code **reverted from `master`** (back to clean baseline
  `b0cc7ce`). Preserved on branch **`exp/low-mode-probes`** (commit
  `ab233b2`) for future reference: probe infra (`vivepro2.probeSeq` /
  `probeLateSeq` / `probeLateDelay`, `run_probe_sequence`, late-pass
  thread joined in `Deactivate`), `set_panel_sleep` (0x7b), the 10 ms /
  1 s HID timing experiment, `DEACTIVATE_REPROGRAM`
  (`vivepro2.reprogramOnDeactivate`), and HMD-disconnect logging.
- Installed DLL (`%LOCALAPPDATA%\VivePro2-Driver\bin\win64\driver_viveVR.dll`)
  is still the diagnostic build from `exp/low-mode-probes`; reinstalling
  the baseline DLL from `master` is pending (stop SteamVR first).
- Live `vivepro2.*` keys in `steamvr.vrsettings` that only the diagnostic
  build reads (`probeSeq`, `probeLateSeq`, `probeLateDelay`,
  `reprogramOnDeactivate`) are now inert — harmless, can be left or removed.
