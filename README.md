# Vive Pro 2 linux driver
/driver_viveVR.so
## Why

Because HTC doesn't care about non-windows users, even if OG Vive worked just fine for them

## How

SteamVR common headset driver `driver_lighthouse`, which is used for OG Vive, tracks Vive Pro 2, but expects `viveVR` driver to provide its display. This driver is a replacement for `viveVR`, it provides display (resolution, lens distortion) for the SteamVR compositor, and configures the headset itself

## Progress

### Working

- HMD image - standard interface (DP) used, however there are some things missing in kernel, see patches below
- Audio output - standard interface used
- Front facing camera - works, with minor noise/distortion, standard interface (UVC) used
- Lighthouse power management
- Headset, controllers, Vive tracker (tracking) - part of original driver
- Headset/controllers firmware updates - part of original driver

### TODO

- Configuration utilities - most of reconfiguration (resolution, noise cancelation, brightness, lighthouse power management) abilities are already reverse-engineered, they just aren't easly configurable, some GUI utility should be written
- Driver-drawn IPD overlay helper - not implemented (the `run_ipd_overlay` stub in `hmd.rs` is commented out). The headset's IPD *is* read live and mirrored into SteamVR, though (see Configuration), so SteamVR's built-in IPD UI serves as the visual helper.
- Audio output is not targeted to correct device yet (You need to manually switch it every time), it should be possible to implement this feature in this driver however
- Front facing camera noise - can be solved with some kernel tinkering (UVC driver)
- Front facing camera distortion - distortion matrix should be submitted to SteamVR
- Standalone driver/integration with OpenHMD/Monado - most complex parts (tracking) is already implemented in open source, only thing needed - is to port vive pro 2 specific features/tools
- Vive Wireless Adapter - support may be implemented, i have some ideas about how it should work, however i dont have one for testing, see donate section below, first received donations will be spent on one

### Will not work

- Vive Console software (GUI utilities etc) - this driver own utilities should be used instead


## Installation

This driver can be built using [nix package manager](https://nixos.org/download.html) (it works on any distribution), build is fully reproducible, all needed dependencies will be downloaded automatically:

```sh
# Note: the #driver-vivevr-release part of this command is not a comment, it's just github syntax highlighter is wrong
nix build --extra-experimental-features nix-command --extra-experimental-features flakes .#driver-vivevr-release
```

...or using manual building instructions from here (i dont provide any guarantees about contents of this repo) https://github.com/santeri3700/vive-pro-2-on-linux#install-vive-pro-2-linux-driver-by-certainlach

...or be downloaded from patreon page, see donate section below

And then installed via

```sh
./install.sh
```

Driver is registered using SteamVR `vrpathreg`, VIVE Console is not required to be installed (installer unregisters its `viveVR` driver, if it is installed)

The only modified SteamVR file is room setup `sharedassets0.assets` (backed up as `sharedassets0.assets.bak`): two of its textures declare more mip levels than their size allows, which crashes room setup with Mesa built with assertions enabled

If older version of this driver (which replaced `driver_lighthouse.so`) was installed, restore SteamVR installation first: Manage => Installed Files => Verify integrity in tool files

### Windows (experimental)

The replacement can be built and used on Windows with SteamVR's lighthouse tracking and DirectMode 009 support. VIVE Console is not required during normal use.

See [WINDOWS.md](WINDOWS.md) for the prebuilt installer, build-from-source instructions, the driver switcher, HTC runtime isolation, recommended settings, display modes, limitations, and restoration.

## Configuration

Resolution and refresh rate can be changed in SteamVR Settings => Vive Pro 2. Restart SteamVR after changing the display mode.

In `steamvr.vrsettings`:

`vivepro2.resolution`: `0-5`, 0 by default, to make it most compatible with every hardware

Reconfigures helmet to specified resolution/framerate before startup

- 0 - 2448x1224 90fps
- 1 - 2448x1224 120fps
- 2 - 3264x1632 90fps
- 3 - 3680x1836 90fps
- 4 - 4896x2448 90fps
- 5 - 4896x2448 120fps

Similar to original vive console utility

Display brightness is adjusted live with the SteamVR brightness slider, which writes the `steamvr.analogGain` setting; the driver mirrors it onto the panel. There is no `vivepro2.brightness` key.

`vivepro2.noiseCancel`: `true/false`, disabled by default

Toggle built-in microphone noise canceling

Similar option exists in vive console

IPD is handled live: the driver polls the headset's IPD sensor and writes `Prop_UserIpdMeters_Float` to the HMD property container whenever the value changes (logged as `ipd changed: ...` in `vrserver.txt`), so SteamVR's IPD setting and rendering follow the headset without a restart. The driver does not draw its own IPD overlay.

## Required kernel patches

- Mark HMD as non-display (Otherwise SteamVR will not be able to occupy display) https://lore.kernel.org/linux-kernel/20220118170037.14584-1-iam@lach.pw/ - should be fixed in kernel 5.18 with another patch

- Support type VII timings in DisplayID (VIVE reports mode in them) https://lore.kernel.org/linux-kernel/20220118215956.17229-1-iam@lach.pw/ - merged to kernel in 5.18

- Support fixed DSC BPP rate https://lore.kernel.org/linux-kernel/20220220151940.58327-1-iam@lach.pw/, https://lore.kernel.org/linux-kernel/20220220151940.58327-2-iam@lach.pw/ - not yet merged, currently planning to propose it to 5.19, without this patch highest resolution modes will not work

All of those patches are kept up-to-date in this repo, in `kernel-patches` subdirectory

I recommend you to use kernel 5.17+, as there is other issues in older kernels

If you use NixOS, then you can use kernelPatches from this flake:
```nix
boot.kernelPatches = vivepro2-linux-driver.kernelPatches;
```

If you use arch btw, then you can use this kernel package with all required patches applied (i have not tested it, and can't provide any guarantees about contents of this repo): https://github.com/santeri3700/vive-pro-2-on-linux

I don't recommend using other distributions, because it will be harder, because of usage of bleeding-edge kernel, but it should work, and I will fix any issues with them (I.e I have fixed usage of this driver on ubuntu)

## Donate

I dont have enough motivation making this thing work for everyone/adding features everyone wants/needs

You can, however, help me to develop this motivation, here: https://patreon.com/0lach

# Thanks

https://github.com/ChristophHaag for initial OpenVR guidance, which helped me to fix some issues

https://github.com/santeri3700 for writing driver/kernel build instructions here: https://github.com/santeri3700/vive-pro-2-on-linux (i don't provide any guarantees about contents of this repo)

Testers, backers, everyone else
