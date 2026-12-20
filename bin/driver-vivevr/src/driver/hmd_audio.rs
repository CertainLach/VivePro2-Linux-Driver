#[cfg(not(windows))]
#[path = "hmd_audio/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "hmd_audio/windows.rs"]
mod platform;

pub use platform::HmdAudioKeys;
