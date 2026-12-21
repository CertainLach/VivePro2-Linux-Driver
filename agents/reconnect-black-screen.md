# Handoff — HMD display never recovers after disconnect (linkbox power-cycle / cable yank)

*Written 2026-12-20 for the next agent. Self-contained; no prior context assumed.*

**Repo baseline:** branch `exp/dsc-only`, HEAD `fa9925f`.
**Component:** `driver-vivevr` + `crates/vive-hid`.

## Context

`driver-vivevr` is an experimental **in-process Windows replacement** for the HTC Vive Pro 2 SteamVR driver. It replaces `viveVR`, provides the HMD display (resolution modes, lens distortion, brightness), and talks to the headset over HID (`crates/vive-hid`). Headset **tracking** is handled separately (OpenHouse/lighthouse) and is not involved in this bug.

## Symptom

On a display mode that normally works (verified on **mode 4 = 4896×2448@90**), power-cycling the linkbox or unplugging/replugging the HMD cable leaves the headset **permanently black**. Restoring power / reconnecting does **not** bring the image back — only a full SteamVR restart does.

## Repro

1. Start SteamVR on a working mode (4 or 5); confirm the HMD shows an image.
2. Power-cycle the linkbox, or unplug then replug the HMD cable.
3. Restore power / reconnect.
4. **Observed:** HMD stays black; no recovery.

## Root-cause analysis

Two defects surfaced from reading the driver lifecycle. **Finding 2** is the likelier direct cause of "no video"; **Finding 1** is a definite robustness bug that also kills status/IPD/brightness. Neither is *confirmed* as the sole cause — see Open questions.

### Finding 1 — the status-updater thread dies on disconnect and is never restarted

`run_status_updater` (bin/driver-vivevr/src/driver/hmd.rs) polls the headset in a loop:

```rust
match vive.read_status(500)? { /* ... */ }
```

The trailing `?` propagates any error out of the function. On unplug, `ViveDevice::read_status` (crates/vive-hid/src/lib.rs) returns a HID error, the `?` unwinds the thread, which logs `status updater failed: {err}` and **exits**. There is no retry, no device re-open, and nothing respawns it.

Captured in `vrserver.txt` during a mode-4 run:

```
viveVR: ERROR driver_vivevr::driver::hmd: status updater failed: hid error: hid error:
hidapi error: hid_read_timeout/GetOverlappedResult: (0x0000048F) The device is not connected.
```

Consequence: after a disconnect the driver stops polling the headset entirely — IPD, HMD buttons, and the live brightness/`analogGain` mirror all stop.

### Finding 2 — `Activate` re-arms the panel but never reprograms the video bridge

`HmdDriver::Activate` (hmd.rs) only does:

```rust
set_hmd_properties(container, self.mode);
ViveDevice::open_first().and_then(|vive| vive.set_panel_ready());
// ... spawn status-updater thread ...
```

It re-issues `set_panel_ready` but **never re-sends the display-mode configuration** — the `wireless,0` → `dtd,<n>` → `chipreset` sequence in `ViveDevice::set_mode` (crates/vive-hid/src/lib.rs). `set_mode` is invoked only from `prepare_hmd`, which runs exactly once in `ServerTrackedProvider::Init` (bin/driver-vivevr/src/driver/server_tracked_provider.rs). So if the video bridge dropped its configuration during the power loss, nothing re-programs it on reconnect.

## Key code locations

| What | Where |
| --- | --- |
| Fatal `?` in the status loop | `run_status_updater` — bin/driver-vivevr/src/driver/hmd.rs |
| Status-thread spawn / panel re-arm | `HmdDriver::Activate` — hmd.rs |
| Panel standby on deactivate | `HmdDriver::Deactivate` — hmd.rs |
| `read_status` (returns `Err` on disconnect) | `ViveDevice::read_status` — crates/vive-hid/src/lib.rs |
| Mode config that `Activate` omits | `ViveDevice::set_mode` — crates/vive-hid/src/lib.rs |
| `set_mode` invoked once, at Init | `prepare_hmd` / `ServerTrackedProvider::Init` — server_tracked_provider.rs |

## Suggested fix direction (nothing implemented yet)

1. **Make the status loop survive disconnects.** Don't let `read_status`'s error unwind the thread; catch it, log, and retry — re-`open_first()` once the device reappears — so polling (and the brightness mirror) survive a cable cycle.
2. **Reprogram the display on (re)activation.** Have `Activate` (or a reconnect hook) re-send the mode config (`set_mode`, or at minimum `chipreset`) instead of only `set_panel_ready`, so the video bridge re-initializes against the current `dtd`'s EDID.
3. Confirm whether SteamVR re-calls `Activate` after a hot-plug; if it does not, the driver needs its own reconnect detection.

## Open questions

- Does SteamVR re-invoke `Activate` after a hot-plug, or is the device silently dropped? (Decides whether fix #2 alone suffices.)
- Does the video bridge retain its `dtd`/EDID across a linkbox power loss, or does it genuinely need a fresh `chipreset`?
- Which finding dominates the black screen? (Finding 1 stops status/IPD/brightness; Finding 2 is the likelier direct cause of no-video.)

## Building & reproducing

- Build (repo root): `cargo build --release -p driver-vivevr`
- Install: stop SteamVR, copy `target\release\driver_vivevr.dll` → `%LOCALAPPDATA%\VivePro2-Driver\bin\win64\driver_viveVR.dll`
- Watch `C:\Program Files (x86)\Steam\logs\vrserver.txt` for `viveVR:` driver lines while reproducing.

## Results (2026-12-20 evening session, mode 4 = 4896x2448@90)

Repro confirmed with a linkbox shutdown mid-session. Fix implemented in the
working tree (uncommitted at time of writing); see "Working tree" below.

### Verified fixed

- **Finding 1**: the status thread no longer dies on disconnect. It logs
  `hmd hid error (...); watching for reconnect`, polls for re-enumeration
  every 500 ms (stop-flag aware so `Deactivate`/DLL-unload cannot hang), and
  resumes polling on the fresh handle.
- **Finding 2 / open question 3**: SteamVR never re-calls `Activate` after a
  HID-level reconnect (the tracked device persists through the disconnect; the
  `TrackedDeviceAdded` hook does not re-fire), so the reconnect supervisor in
  the status thread *is* the reconnect hook. On re-enumeration it replays the
  Init bring-up: 2 s bridge-MCU settle -> `prepare_display` -> `set_mode` ->
  1.5 s chipreset settle -> reopen (chipreset may re-enumerate HID) -> status
  polling -> noise-cancel -> brightness, then **verifies the bridge is alive**
  via a live status report, retrying once. Capture:
  `bridge reprogrammed and reporting status (attempt 1)`.
- Open question 2: the bridge does **not** retain its config across a linkbox
  power loss; it must be reprogrammed (the supervisor now does).

### Not fixed - new Finding 3 (compositor NvAPI session)

After the verified reprogram, tracking is live ("Headset active - your headset
is currently tracking") and VR View renders, but the headset stays **black**:
the compositor keeps logging `[NvAPI] Invalid refresh: 0` /
`NvAPI::WaitForPresent failed!` - 65 s+ after the reprogram and counting. The
Valve compositor's NvAPI DirectMode session does not survive an HMD
disconnect, and nothing in the SteamVR/lighthouse path triggers a re-modeset.
HTC escapes this with its own compositor process (ViveVRCompositor
re-initializing NvAPI) - the two-process architecture this project rejects.
No in-driver lever exists (public NVAPI has no DirectMode re-init; there is no
IPC to the compositor).

Compositor-bounce test (2026-12-20, black session): killing `vrcompositor.exe`
reinitializes nothing - `vrserver` logs `Process <pid>: vrcompositor
disconnected ... has exited` and **does not respawn it**; the session's display
path dies with the process (vrserver/vrmonitor survive as zombies). A bounce
is therefore not a recovery lever either. Remaining theoretical levers -
forcing a tracked-device remove+add via the `IVRServerDriverHost` vtable, or
code running inside vrcompositor via `IVRCompositorPluginProvider_001` -
cannot command Valve's compositor to reinit its own session; not pursued.

**Workaround: restart SteamVR after a mid-session yank.** Init reprograms the
bridge and the compositor modesets fresh, so the image returns.

### DECISIVE DIAGNOSTIC (2026-12-20 21:35-21:38, `NVAPI_DEBUG_DISPLAY_MODES=1`) — sink-vs-stale verdict: **STALE**

An instrumented yank->restore cycle (compositor NvAPI mode dumps enabled) settles
Finding 3 definitively. Timeline (`vrcompositor.txt` + `vrserver.txt`):

| Time | Event | Source |
| --- | --- | --- |
| 21:35:55.811 | `Creating nvapi display ... 4896 2448 ... preferred refresh: 120` -> `Selected: 4896x2448 refresh=90000/1000` -> locks `90.02Hz` (the **only** modeset in the whole log) | compositor |
| 21:36:29.823 | `[NvAPI] HOTPLUG: 0` (yank - sink drops) | compositor |
| 21:36:29.956 | first `Invalid frameIndex / Invalid refresh: 0 / WaitForPresent failed` (present path dies) | compositor |
| 21:36:59.995 | `[NvAPI] HOTPLUG: 1` (restore - sink returns, HPD asserts) | compositor |
| 21:37:00.911 | `hmd reappeared; reprogramming bridge for mode 4` | supervisor |
| 21:37:03.446 | `HOTPLUG: 0` (chipreset bounce) | compositor |
| 21:37:04.662 | `bridge reprogrammed and reporting status (attempt 1)` - bridge healthy | supervisor |
| 21:37:05.407 | `HOTPLUG: 1` (sink re-locks after chipreset) | compositor |
| 21:37:26-21:38:13 | HMD tracked, calibrated, room settled - tracking alive | lighthouse |
| 21:38:55 | still spamming: 41,833 present failures @ ~305/s, **110 s after sink re-locked** | compositor |

**Verdict - the compositor's NvAPI display is stale; the sink is NOT lost.**

- The physical sink returns (`HOTPLUG: 1` fires twice; HPD asserts) - the NvAPI layer
  *does* see the hotplug.
- The bridge is reprogrammed and verified reporting status; tracking is live.
- Yet `Creating nvapi display` runs exactly **once** (at boot) and **never re-runs**:
  no re-modeset, no fresh mode dump, no frequency re-lock, for 110+ s after the sink
  re-locks. `Invalid refresh: 0` = the compositor is querying the refresh of a display
  object NvAPI invalidated on hotplug and never re-creates it.

So restoring the DP sink is necessary but **not sufficient** - the compositor must be
made to **re-run `Creating nvapi display`** (re-modeset) for the image to return.

> **CORRECTION (session 2, mode-0 test — supersedes the above):** Overturned. In mode 0,
> `Creating nvapi display` also ran **exactly once at boot and never re-ran on reconnect**
> (`vrcompositor.previous.txt`: 1 occurrence @ 22:03:16.979, `2448 1224`) — yet the image
> recovered **in place**. The display object **resumes without re-creation**; a re-modeset
> was never the requirement, so the nudge/remodeset lever was aimed at the wrong target.
> The real gap is **DSC link re-training**: non-DSC re-trains plain and the stale object
> resumes; on DSC the GPU-side DSC engine is not re-armed after the link drops, so the
> 4896-wide link cannot re-establish DSC and the stale object stays dead. See Session 2 below.

**Panel-state confirmation (user: "black image in the HMD, not even backlight").** On
the Pro 2's OLED this means the panel emits *nothing* - it is receiving zero video, not
showing black content. The supervisor's reconnect is verified complete on the bridge
side in code + logs: `wait_for_reconnect` (hmd.rs) replays `prepare_display` (which calls
`set_panel_ready`, 0x7a) -> `set_mode` (wireless,0 / dtd,4 / chipreset) -> 1.5 s settle +
reopen -> `set_status_polling` -> live-status verification -> brightness/noise-cancel
re-apply; the log shows `bridge reprogrammed and reporting status (attempt 1)`. A healthy
boot runs the *same* bridge bring-up and the panel lights because the compositor then
modesets and streams video. After the yank the bridge is reprogrammed identically, but the
compositor never re-modesets, so the GPU sends no video and the OLED stays dark. => the
bridge/panel-enable side is **sufficient**; the *only* missing piece is the compositor
re-modeset. (If, after a forced re-modeset, the panel still stays dark, re-check panel
enable - but the evidence says video is the sole gap.)

**Docs sweep (openvr headers + `Driver_API_Documentation.md`) - no driver-callable re-init:**

- `IVRServerDriverHost_006`: no display re-init / reconnect / reset method. Only
  `RequestRestart` (full runtime restart - rejected: crashes game sessions), geometry
  setters (`SetDisplayEyeToHead`, `SetDisplayProjectionRaw`,
  `SetRecommendedRenderTargetSize`), and `VendorSpecificEvent` (broadcast to apps only,
  never reaches the compositor's display code).
- `IVRDriverManager_001`: `GetDriverCount/Name/Handle/IsEnabled` only - no reset lever.
- `IVRCompositorDriverHost_001`: `PollNextEvent` only - receive-only.
- `VREvent_Compositor_DisplayDisconnected/Reconnected/RequestDisconnectReconnect`
  (1412/1413/1420) exist but are runtime->app **broadcast** events; a driver cannot fire
  them (outside the vendor-specific range).
- Driver API docs confirm the architecture: with `IVRDisplayComponent`, "the runtime will
  then submit composited frames to the display by directly interacting with it" - the
  NvAPI session belongs to **vrcompositor**, not our driver (we supply geometry only).

**The one documented in-place re-create trigger** (public `vrcompositor` logs): a
**display-mode / preferred-refresh change** makes the compositor fully re-run
`Creating nvapi display` (observed 60Hz->120Hz re-create within a single session). That
is the lever to pursue: force a mode/refresh re-apply so the compositor re-modesets.

### Working tree at time of writing

- `bin/driver-vivevr/src/driver/hmd.rs`: the reconnect supervisor (uncommitted).
- Installed DLL = the fixed build (SHA256 `72C95DD7975F...`), i.e. *ahead* of
  `master` (`cd9f656`). Reinstalling baseline from `master` rolls back.

## Related open issue — separate from this bug

**Low resolution modes (0–3) render a black screen at startup** (no disconnect involved). An uncommitted experiment in `crates/vive-hid/src/lib.rs` — spacing the `set_mode` display requests ~10 ms apart plus a post-`chipreset` settle, mirroring Monado/HTC — was tried for that and did **not** fix it. That change is still in the working tree, uncommitted (baseline HEAD `fa9925f` does not include it).

---

## Session 2 (2026-12-20 ~22:00–22:17): DSC-specificity confirmed; props re-supply ruled out

**Nudge / remodeset lever — DEAD (confirmed twice).** `nudge_compositor_remodeset` (re-assert `SetRecommendedRenderTargetSize` with the same value) is a no-op — no second `Creating nvapi display`, no re-modeset. The compositor also ignores the `HOTPLUG: 1` it receives.

**Mode-0 (non-DSC) yank test — decisive.** Under an identical linkbox power-cycle stress, mode 0 (2448×1224@90, no DSC): driver reprogrammed the bridge, nudge fired (no-op), `WaitForPresent` spam **stopped**, and the user saw the image **in place** with `Creating nvapi display` still = **1** (never re-ran). The compositor's NvAPI display object **resumed without re-creation** once the link/mode returned. Mode 4 (4896×2448@90, DSC) under the same stress stayed **black**.

**Verdict — the failure is DSC-specific.** Non-DSC modes re-train the link plain and the stale display object resumes. DSC modes cannot re-train the 4896-wide link — the GPU-side DSC engine is never re-armed — so the stale object cannot resume.

**Props re-supply test (22:16) — hypothesis RULED OUT.** To test "the hardlisted DSC table isn't used on reinit", `set_hmd_properties(container, mode)` was added to the reconnect path (hmd.rs, after `wait_for_reconnect`, before the nudge) to re-supply props 2110/2111/2112 (DSC v17 / slice 8 / bpp 128). Built + installed (SHA256 `37C4BF15…`), `vivepro2.resolution=4`, linkbox power-cycle:

| Time | Event | Source |
| --- | --- | --- |
| 22:16:00.607 | `hmd hid error … watching for reconnect` | supervisor |
| 22:16:25.158 | `hmd reappeared; reprogramming bridge for mode 4` | supervisor |
| 22:16:28.907 | `bridge reprogrammed and reporting status (attempt 1)` → `set_hmd_properties` runs here | supervisor |
| 22:16:39+ (~10 s later) | compositor **still spamming** `Invalid refresh: 0` / `WaitForPresent failed` at full rate | compositor |
| — | no second `Creating nvapi display`; user confirmed **black** | compositor / user |

**Verdict — re-writing the identical DSC props does NOT make vrcompositor re-read them or re-arm DSC.** The props are consumed only at mode-set (boot); writing props does not trigger a mode-set. "Table not re-supplied" is **not** the cause.

**Conclusion — the only remaining in-process lever: driver-side NvAPI re-assert.** DSC is configured once at boot (vrcompositor reads the props at mode-set and programs the GPU DSC engine). The mode-0 result shows the stale display object **resumes** if the underlying link/mode returns — so a fix must re-establish the GPU-side DSC link/mode from the driver (NvAPI is system-wide; the HMD display is identifiable via `direct_mode_edid_vid/pid`). Caveats: the NvAPI DSC-config path is not publicly documented (vrcompositor uses it internally), and a driver-side mode-set could fight vrcompositor's display object. **Not started.**

**Working tree (uncommitted, on Hold):** reconnect supervisor (verified) + nudge (no-op) + DSC props re-supply (no-op for recovery) + these notes. Installed DLL = `37C4BF15…` (mode-4 re-supply build). `NVAPI_DEBUG_DISPLAY_MODES=1` still set at user scope.