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

## Related open issue — separate from this bug

**Low resolution modes (0–3) render a black screen at startup** (no disconnect involved). An uncommitted experiment in `crates/vive-hid/src/lib.rs` — spacing the `set_mode` display requests ~10 ms apart plus a post-`chipreset` settle, mirroring Monado/HTC — was tried for that and did **not** fix it. That change is still in the working tree, uncommitted (baseline HEAD `fa9925f` does not include it).