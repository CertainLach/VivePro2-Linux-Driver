use std::{
	ffi::{c_void, CStr},
	os::raw::c_char,
	rc::Rc,
	sync::{
		atomic::{AtomicBool, Ordering},
		Arc, Mutex, OnceLock,
	},
	thread,
	time::{Duration, Instant},
};

use crate::{
	driver::{hmd_audio::HmdAudioKeys, hmd_input::HmdInput},
	driver_context::get_interface,
	driver_host::{hook_tracked_device_added, real_tracked_device_added},
	setting,
	settings::{set_properties, Property, PropertyValue, Setting, PROPERTIES},
	Error, Result,
};
#[cfg(not(windows))]
use std::{env::var_os, ffi::OsString, process::Command};

use cppvtbl::{impl_vtables, HasVtable, VtableRef, WithVtables};
use lens_distortion::{Eye, LensClient, LensLibrary, StubClient};
use openvr::{ETrackedDeviceProperty, HmdVector2_t, IVRProperties, PropertyContainerHandle_t};
use tracing::{error, info, instrument, warn};
use vive_hid::{MAX_BRIGHTNESS, Mode, SteamDevice, ViveDevice};

use crate::openvr::{
	DistortionCoordinates_t, DriverPose_t, ETrackedDeviceClass, EVREye, EVRInitError,
	ITrackedDeviceServerDriver, ITrackedDeviceServerDriverVtable, IVRDisplayComponent,
	IVRDisplayComponentVtable, IVRDisplayComponent_Version, IVRServerDriverHost,
	IVRServerDriverHostVtable, IVRServerDriverHost_Version,
};

const HMD_RESOLUTION: Setting<i32> = setting!("vivepro2", "resolution");
const NOISE_CANCEL: Setting<bool> = setting!("vivepro2", "noiseCancel");
// SteamVR's built-in HMD brightness slider writes this global setting; the
// driver mirrors it onto the panel's setbrightness command in real time.
const ANALOG_GAIN: Setting<f32> = setting!("steamvr", "analogGain");

const STATUS_TIMEOUT: Duration = Duration::from_secs(2);

fn map_eye(eye: EVREye) -> Eye {
	match eye {
		EVREye::Eye_Left => Eye::Left,
		EVREye::Eye_Right => Eye::Right,
	}
}

/// Maps a SteamVR analog-gain value (0.0..=1.0) to the Vive Pro 2 brightness
/// byte for real-time updates. The panel goes completely dark below ~8%, so
/// the slider's full travel is mapped onto 10%..100% of panel brightness
/// (13..130): a usable minimum at the bottom, full brightness at the top.
fn brightness_from_gain(gain: f32) -> u8 {
	const MIN_FRACTION: f32 = 0.10;
	let fraction = MIN_FRACTION + gain.clamp(0.0, 1.0) * (1.0 - MIN_FRACTION);
	(fraction * (MAX_BRIGHTNESS as f32)).round() as u8
}

fn set_hmd_properties(container: PropertyContainerHandle_t, mode: Mode) {
	// Vive Pro 2 4896x2448 (modes 4 @90 and 5 @120) needs DSC to fit the panel
	// link. Exact params recovered from HTC ViveVRCompositor logs at BOTH refresh
	// rates - identical: "Set DSC parameter: version = 17, sliceCount = 8,
	// outputBpp = 128" (outputBpp 128 = 8.0 bpp x16, matching the EDID VESA DSC
	// block). vrcompositor reads props 2110/2111/2112 at mode-set and enables DSC
	// only when version!=0. sliceCount=8 is specific to 4896 width, so all other
	// modes get DSC off.
	let dsc_on = mode.width == 4896 && mode.height == 2448;
	let (dsc_version, dsc_slices, dsc_bppx16) = if dsc_on {
		(17i32, 8i32, 128i32)
	} else {
		(0i32, 0i32, 0i32)
	};
	set_properties(
		container,
		vec![
			Property::new(
				ETrackedDeviceProperty::Prop_DisplayFrequency_Float,
				PropertyValue::Float(mode.frame_rate),
			),
			Property::new(
				ETrackedDeviceProperty::Prop_DisplaySupportsMultipleFramerates_Bool,
				PropertyValue::Bool(false),
			),
			Property::new(
				ETrackedDeviceProperty::Prop_SecondsFromVsyncToPhotons_Float,
				PropertyValue::Float((1.0 / mode.frame_rate) + mode.extra_photon_vsync),
			),
			// Property::new(
			// 	ETrackedDeviceProperty::Prop_MinimumIpdStepMeters_Float,
			// 	PropertyValue::Float(0.0005),
			// ),
			// Property::new(
			// 	ETrackedDeviceProperty::Prop_UserIpdMeters_Float,
			// 	// TODO
			// 	PropertyValue::Float(0.0005),
			// ),
			Property::new(
				ETrackedDeviceProperty::Prop_ContainsProximitySensor_Bool,
				PropertyValue::Bool(true),
			),
			Property::new(
				ETrackedDeviceProperty::Prop_UserHeadToEyeDepthMeters_Float,
				PropertyValue::Float(0.015),
			),
			// Only advertise the current mode's refresh rate. 90/120 is chosen by
			// the resolution mode (vivepro2.resolution), not by a runtime selector,
			// so a 90/120 dropdown would be a control that does nothing.
			Property::new(
				ETrackedDeviceProperty::Prop_DisplayAvailableFrameRates_Float_Array,
				PropertyValue::FloatArray(vec![mode.frame_rate]),
			),
			Property::new(
				ETrackedDeviceProperty::Prop_DisplaySupportsRuntimeFramerateChange_Bool,
				PropertyValue::Bool(!cfg!(windows)),
			),
			// DSC config (props 2110/2111/2112) that vrcompositor reads at mode-set.
			Property::new(
				ETrackedDeviceProperty::Prop_DSCVersion_Int32,
				PropertyValue::Int32(dsc_version),
			),
			Property::new(
				ETrackedDeviceProperty::Prop_DSCSliceCount_Int32,
				PropertyValue::Int32(dsc_slices),
			),
			Property::new(
				ETrackedDeviceProperty::Prop_DSCBPPx16_Int32,
				PropertyValue::Int32(dsc_bppx16),
			),
			// SteamVR's built-in HMD brightness slider (analog gain) - how the Index
			// and other HMDs expose brightness. The driver mirrors the slider value
			// (steamvr.analogGain) onto the panel's setbrightness command live.
			Property::new(
				ETrackedDeviceProperty::Prop_DisplaySupportsAnalogGain_Bool,
				PropertyValue::Bool(true),
			),
			Property::new(
				ETrackedDeviceProperty::Prop_DisplayMinAnalogGain_Float,
				PropertyValue::Float(0.0),
			),
			Property::new(
				ETrackedDeviceProperty::Prop_DisplayMaxAnalogGain_Float,
				PropertyValue::Float(1.0),
			),
		],
	);
}

#[impl_vtables(IVRDisplayComponent)]
struct HmdDisplay {
	lens: Rc<dyn LensClient>,
	mode: Mode,
}

#[cfg(windows)]
type ComputeDistortionCpp = unsafe extern "C" fn(
	&VtableRef<IVRDisplayComponentVtable>,
	*mut DistortionCoordinates_t,
	EVREye,
	f32,
	f32,
) -> *mut DistortionCoordinates_t;

#[cfg(windows)]
unsafe extern "C" fn compute_distortion_cpp(
	this: &VtableRef<IVRDisplayComponentVtable>,
	pResult: *mut DistortionCoordinates_t,
	eEye: EVREye,
	fU: f32,
	fV: f32,
) -> *mut DistortionCoordinates_t {
	let top = unsafe { &*(this as *const _ as *const WithVtables<HmdDisplay>) };
	let result = IVRDisplayComponent::ComputeDistortion(&**top, eEye, fU, fV);
	unsafe { pResult.write(result) };
	pResult
}

#[cfg(not(windows))]
fn create_display(lens: Rc<dyn LensClient>, mode: Mode) -> *mut c_void {
	let display = Box::leak(Box::new(WithVtables::new(HmdDisplay { lens, mode })));
	VtableRef::into_raw_mut(HasVtable::<IVRDisplayComponentVtable>::get_mut(display)) as *mut c_void
}

#[cfg(windows)]
fn create_display(lens: Rc<dyn LensClient>, mode: Mode) -> *mut c_void {
	let display = Box::leak(Box::new(WithVtables::new(HmdDisplay { lens, mode })));
	let generated = &IVRDisplayComponentVtableForHmdDisplay;
	let table = Box::leak(Box::new(IVRDisplayComponentVtable {
		GetWindowBounds: generated.GetWindowBounds,
		IsDisplayOnDesktop: generated.IsDisplayOnDesktop,
		IsDisplayRealDisplay: generated.IsDisplayRealDisplay,
		GetRecommendedRenderTargetSize: generated.GetRecommendedRenderTargetSize,
		GetEyeOutputViewport: generated.GetEyeOutputViewport,
		GetProjectionRaw: generated.GetProjectionRaw,
		ComputeDistortion: unsafe {
			std::mem::transmute::<ComputeDistortionCpp, _>(compute_distortion_cpp)
		},
		ComputeInverseDistortion: generated.ComputeInverseDistortion,
	}));
	unsafe { (*display.vtables_mut()).0 = VtableRef::new(table) };
	VtableRef::into_raw_mut(HasVtable::<IVRDisplayComponentVtable>::get_mut(display)) as *mut c_void
}

impl IVRDisplayComponent for HmdDisplay {
	#[instrument(skip(self))]
	fn GetWindowBounds(&self, pnX: *mut i32, pnY: *mut i32, pnWidth: *mut u32, pnHeight: *mut u32) {
		let Mode { width, height, .. } = self.mode;
		unsafe {
			*pnX = 0;
			*pnY = 0;
			*pnWidth = width;
			*pnHeight = height;
		}
	}

	fn IsDisplayOnDesktop(&self) -> bool {
		false
	}

	fn IsDisplayRealDisplay(&self) -> bool {
		true
	}

	fn GetRecommendedRenderTargetSize(&self, pnWidth: *mut u32, pnHeight: *mut u32) {
		let Mode { width, height, .. } = self.mode;
		unsafe {
			*pnWidth = width / 2;
			*pnHeight = height;
		}
	}

	#[instrument(skip(self))]
	fn GetEyeOutputViewport(
		&self,
		eEye: EVREye,
		pnX: *mut u32,
		pnY: *mut u32,
		pnWidth: *mut u32,
		pnHeight: *mut u32,
	) {
		// let err: Result<()> = try {
		let Mode { width, height, .. } = self.mode;
		unsafe {
			*pnX = if eEye == EVREye::Eye_Left {
				0
			} else {
				width / 2
			};
			*pnY = 0;
			*pnWidth = width / 2;
			*pnHeight = height;
		}
		// 	return;
		// };
		// error!("failed: {}", err.err().unwrap());
		// self.real
		// 	.GetEyeOutputViewport(eEye, pnX, pnY, pnWidth, pnHeight)
	}

	#[instrument(skip(self))]
	fn GetProjectionRaw(
		&self,
		eEye: EVREye,
		pfLeft: *mut f32,
		pfRight: *mut f32,
		pfTop: *mut f32,
		pfBottom: *mut f32,
	) {
		let project = |lens: &dyn LensClient| -> Result<()> {
			let result = lens.project(map_eye(eEye))?;
			unsafe {
				*pfLeft = result.left;
				*pfRight = result.right;
				if lens.matrix_needs_inversion()? {
					*pfTop = result.bottom;
					*pfBottom = result.top;
				} else {
					*pfTop = result.top;
					*pfBottom = result.bottom;
				}
			}
			Ok(())
		};
		if let Err(err) = project(&*self.lens) {
			error!("failed: {}", err);
			project(&StubClient).expect("stub projection never fails");
		}
	}

	#[instrument(skip(self))]
	fn ComputeDistortion(&self, eEye: EVREye, fU: f32, fV: f32) -> DistortionCoordinates_t {
		let distort = |lens: &dyn LensClient| -> Result<DistortionCoordinates_t> {
			let inverse = lens.matrix_needs_inversion()?;
			let result = lens.distort(map_eye(eEye), [fU, if inverse { 1.0 - fV } else { fV }])?;
			Ok(DistortionCoordinates_t {
				rfRed: result.red,
				rfGreen: result.green,
				rfBlue: result.blue,
			})
		};
		match distort(&*self.lens) {
			Ok(v) => v,
			Err(err) => {
				error!("failed: {}", err);
				distort(&StubClient).expect("stub distortion never fails")
			}
		}
	}

	fn ComputeInverseDistortion(
		&self,
		_pResult: *mut HmdVector2_t,
		_eEye: EVREye,
		_unChannel: u32,
		_fU: f32,
		_fV: f32,
	) -> i32 {
		0
	}
}

#[impl_vtables(ITrackedDeviceServerDriver)]
pub struct HmdDriver {
	real: &'static VtableRef<ITrackedDeviceServerDriverVtable>,
	display: *mut c_void,
	mode: Mode,
	status_updater_stop: Arc<AtomicBool>,
	status_updater_thread: Mutex<Option<thread::JoinHandle<()>>>,
}

fn run_status_updater(
	container: PropertyContainerHandle_t,
	mut input: HmdInput,
	mode: Mode,
	device_index: u32,
	stop: &AtomicBool,
) -> Result<()> {
	let mut vive = ViveDevice::open_first()?;
	vive.set_status_polling(true)?;
	// let (overlay, overlay_ipd) = mpsc::channel();
	// if let Err(err) = thread::Builder::new()
	// 	.name("vive-ipd-overlay".to_owned())
	// 	.spawn(move || run_ipd_overlay(overlay_ipd))
	// {
	// 	warn!("failed to spawn ipd overlay: {err}");
	// }
	let mut audio_keys = HmdAudioKeys::default();
	let mut last_ipd = 0;
	let mut last_status = Instant::now();
	// Real-time brightness: follow SteamVR's analog-gain slider (analogGain),
	// which the Video-settings brightness slider writes.
	let mut last_brightness = brightness_from_gain(ANALOG_GAIN.get());
	let mut last_nc = NOISE_CANCEL.get();
	while !stop.load(Ordering::Relaxed) {
		let brightness = brightness_from_gain(ANALOG_GAIN.get());
		if brightness != last_brightness {
			last_brightness = brightness;
			if let Err(e) = vive.set_brightness(brightness) {
				warn!("brightness update failed: {e}");
			}
		}
		// Real-time microphone noise cancellation: follow the vivepro2.noiseCancel
		// toggle in the Vive Pro 2 settings section; applies without a restart.
		let nc = NOISE_CANCEL.get();
		if nc != last_nc {
			last_nc = nc;
			if let Err(e) = vive.toggle_noise_canceling(nc) {
				warn!("noise-cancel update failed: {e}");
			}
		}
		match vive.read_status(500) {
			Ok(Some(status)) => {
				last_status = Instant::now();
				if let Err(e) = input.update(&status) {
					warn!("hmd input update failed: {e}")
				}
				audio_keys.update(status);
				if status.ipd != 0 && status.ipd != last_ipd {
					// let initial = last_ipd == 0;
					last_ipd = status.ipd;
					info!("ipd changed: {}m", status.ipd_meters());
					set_properties(
						container,
						vec![Property::new(
							ETrackedDeviceProperty::Prop_UserIpdMeters_Float,
							PropertyValue::Float(status.ipd_meters()),
						)],
					);
					// if !initial {
					// 	let _ = overlay.send(status.ipd_meters());
					// }
				}
			}
			Ok(None) if last_status.elapsed() > STATUS_TIMEOUT => {
				warn!("no hmd status reports, re-enabling polling");
				if let Err(e) = vive.set_status_polling(true) {
					warn!("status polling re-enable failed: {e}");
				}
				last_status = Instant::now();
			}
			Ok(None) => {}
			Err(err) => {
				// Cable yank / linkbox power loss. Previously this error unwound
				// the whole thread (finding 1): status polling, IPD, HMD buttons
				// and the brightness mirror died for the rest of the session, and
				// nothing reprogrammed the video bridge (finding 2: `set_mode`
				// only ever ran in `prepare_hmd` at Init), so a power-cycled
				// bridge stayed dark until SteamVR restarted. Watch for
				// re-enumeration instead and replay the bridge bring-up.
				warn!("hmd hid error ({err}); watching for reconnect");
				if !wait_for_reconnect(&mut vive, mode, stop) {
					return Ok(());
				}
				// Re-supply the DSC/display table that Activate sets at boot. The
				// compositor consumes props 2110/2111/2112 (DSC) only at mode-set,
				// and the reconnect path never re-ran this, so after a yank the
				// GPU-side DSC engine was never re-armed -> DSC-only black. Same
				// values, idempotent.
				set_hmd_properties(container, mode);
				// Bridge is back and reporting; nudge the compositor to re-modeset.
				nudge_compositor_remodeset(device_index, mode);
				last_status = Instant::now();
				last_brightness = brightness_from_gain(ANALOG_GAIN.get());
				last_nc = NOISE_CANCEL.get();
			}
		}
	}
	Ok(())
}

/// Blocks until the HMD re-enumerates on the bus (or `stop` is requested),
/// then replays the bridge bring-up that `prepare_hmd` performs at Init:
/// codec registers + panel-ready, the display mode (which ends in a
/// `chipreset` that can drop the HID interface again - hence the second
/// reopen), status polling, noise-cancel and brightness. Returns false only
/// when `stop` was requested while watching.
fn wait_for_reconnect(vive: &mut ViveDevice, mode: Mode, stop: &AtomicBool) -> bool {
	while !stop.load(Ordering::Relaxed) {
		thread::sleep(Duration::from_millis(500));
		if let Ok(fresh) = ViveDevice::open_first() {
			*vive = fresh;
			break;
		}
	}
	if stop.load(Ordering::Relaxed) {
		return false;
	}
	info!("hmd reappeared; reprogramming bridge for mode {}", mode.id);
	for attempt in 1..=2 {
		// The HID interface can appear before the bridge's MCU has finished
		// booting; writes that land mid-boot are accepted but never take
		// effect. Settle before touching the bridge.
		thread::sleep(Duration::from_millis(2000));
		if let Err(e) = vive.prepare_display() {
			warn!("reconnect: prepare_display failed: {e}");
		}
		if let Err(e) = vive.set_mode(mode.id) {
			warn!("reconnect: set_mode failed: {e}");
		}
		// The `chipreset` inside set_mode settles the bridge and may
		// re-enumerate the HID interface; give it time and pick up the fresh
		// handle if so.
		thread::sleep(Duration::from_millis(1500));
		if let Ok(fresh) = ViveDevice::open_first() {
			*vive = fresh;
		}
		if let Err(e) = vive.set_status_polling(true) {
			warn!("reconnect: status polling enable failed: {e}");
		}
		// Verify the bridge is actually alive this time: a status report
		// proves the MCU is up and the HID path is live, not just accepted.
		let mut alive = false;
		for _ in 0..8 {
			match vive.read_status(250) {
				Ok(Some(_)) => {
					alive = true;
					break;
				}
				Ok(None) => {}
				Err(_) => break,
			}
		}
		if alive {
			info!("bridge reprogrammed and reporting status (attempt {attempt})");
			if let Err(e) = vive.toggle_noise_canceling(NOISE_CANCEL.get()) {
				warn!("reconnect: noise-cancel re-apply failed: {e}");
			}
			if let Err(e) = vive.set_brightness(brightness_from_gain(ANALOG_GAIN.get())) {
				warn!("reconnect: brightness re-apply failed: {e}");
			}
			return true;
		}
		warn!("bridge not reporting after reprogram (attempt {attempt}); retrying");
	}
	warn!("resuming status loop without bridge verification");
	if let Err(e) = vive.toggle_noise_canceling(NOISE_CANCEL.get()) {
		warn!("reconnect: noise-cancel re-apply failed: {e}");
	}
	if let Err(e) = vive.set_brightness(brightness_from_gain(ANALOG_GAIN.get())) {
		warn!("reconnect: brightness re-apply failed: {e}");
	}
	true
}

/// Empirical re-modeset trigger (see `agents/reconnect-black-screen.md`).
///
/// After a yank the compositor's NvAPI direct-mode display goes stale and never
/// re-runs `Creating nvapi display`, so the HMD stays black even though the bridge
/// has been reprogrammed and the DP sink re-locked. `SetRecommendedRenderTargetSize`
/// is the only push-based driver -> compositor lever that touches the display path;
/// re-asserting the current per-eye render-target size may make the compositor
/// re-evaluate and re-create its display. Empirically a no-op (confirmed
/// 2026-12-20): the compositor ignores it and never re-runs `Creating nvapi
/// display`. Kept as a hook in case a push-based re-modeset lever is found.
fn nudge_compositor_remodeset(device_index: u32, mode: Mode) {
	let host = match get_interface::<IVRServerDriverHostVtable>(IVRServerDriverHost_Version) {
		Ok(host) => host,
		Err(err) => {
			warn!("remodeset nudge: driver host unavailable: {err}");
			return;
		}
	};
	// Per-eye render-target size, matching IVRDisplayComponent::GetRecommendedRenderTargetSize.
	let (width, height) = (mode.width / 2, mode.height);
	info!(
		"remodeset nudge: SetRecommendedRenderTargetSize(device {device_index}, {width}x{height})"
	);
	host.SetRecommendedRenderTargetSize(device_index, width, height);
}

impl ITrackedDeviceServerDriver for HmdDriver {
	fn Activate(&self, unObjectId: u32) -> EVRInitError {
		let res = self.real.Activate(unObjectId);
		if res != EVRInitError::VRInitError_None {
			return res;
		}
		info!("hmd activated as device {unObjectId}");
		let container = PROPERTIES.TrackedDeviceToPropertyContainer(unObjectId);
		set_hmd_properties(container, self.mode);
		#[cfg(windows)]
		if let Err(err) = ViveDevice::open_first().and_then(|vive| vive.set_panel_ready()) {
			warn!("failed to enable hmd panel: {err}");
		}

		self.status_updater_stop.store(false, Ordering::Relaxed);
		let stop = self.status_updater_stop.clone();
		let mode = self.mode;
		let device_index = unObjectId;
		match thread::Builder::new()
			.name("vive-status".to_owned())
			.spawn(move || {
				if let Err(err) = HmdInput::new(container)
					.and_then(|input| run_status_updater(container, input, mode, device_index, &stop))
				{
					error!("status updater failed: {err}");
				}
			}) {
			Ok(handle) => {
				*self
					.status_updater_thread
					.lock()
					.expect("status updater lock") = Some(handle);
			}
			Err(err) => error!("failed to spawn status updater: {err}"),
		}

		EVRInitError::VRInitError_None
	}

	fn Deactivate(&self) {
		self.status_updater_stop.store(true, Ordering::Relaxed);
		if let Some(handle) = self
			.status_updater_thread
			.lock()
			.expect("status updater lock")
			.take()
		{
			if handle.join().is_err() {
				warn!("status updater thread panicked");
			}
		}
		#[cfg(windows)]
		if let Err(err) = ViveDevice::open_first().and_then(|vive| vive.set_panel_standby()) {
			warn!("failed to put hmd panel in standby: {err}");
		}
		self.real.Deactivate()
	}

	fn EnterStandby(&self) {
		self.real.EnterStandby()
	}

	fn GetComponent(&self, pchComponentNameAndVersion: *const c_char) -> *mut c_void {
		let name = unsafe { CStr::from_ptr(pchComponentNameAndVersion) };
		info!("getting {name:?} hmd component");
		let real = self.real.GetComponent(pchComponentNameAndVersion);
		if name == unsafe { CStr::from_ptr(IVRDisplayComponent_Version) } {
			info!("replacing hmd display");
			self.display
		} else {
			real
		}
	}

	fn DebugRequest(
		&self,
		pchRequest: *const c_char,
		pchResponseBuffer: *mut c_char,
		unResponseBufferSize: u32,
	) {
		self.real
			.DebugRequest(pchRequest, pchResponseBuffer, unResponseBufferSize)
	}

	fn GetPose(&self) -> DriverPose_t {
		self.real.GetPose()
	}
}

struct PreparedHmd {
	display: *mut c_void,
	mode: Mode,
}
unsafe impl Send for PreparedHmd {}
unsafe impl Sync for PreparedHmd {}

static PREPARED_HMD: OnceLock<PreparedHmd> = OnceLock::new();

fn wrap_hmd(
	serial: *const c_char,
	real: *const VtableRef<ITrackedDeviceServerDriverVtable>,
) -> Result<*const VtableRef<ITrackedDeviceServerDriverVtable>> {
	let prepared = PREPARED_HMD
		.get()
		.ok_or(Error::Internal("hmd is not prepared"))?;
	let serial = unsafe { CStr::from_ptr(serial) }.to_string_lossy();
	SteamDevice::open(&serial)?;
	info!("wrapping hmd {serial}");
	let hmd = Box::leak(Box::new(WithVtables::new(HmdDriver {
		real: unsafe { VtableRef::from_raw(real) },
		display: prepared.display,
		mode: prepared.mode,
		status_updater_stop: Default::default(),
		status_updater_thread: Default::default(),
	})));
	Ok(HasVtable::<ITrackedDeviceServerDriverVtable>::get(hmd))
}

unsafe extern "C" fn tracked_device_added(
	host: &VtableRef<IVRServerDriverHostVtable>,
	pchDeviceSerialNumber: *const c_char,
	eDeviceClass: ETrackedDeviceClass,
	pDriver: *const VtableRef<ITrackedDeviceServerDriverVtable>,
) -> bool {
	let driver = if eDeviceClass == ETrackedDeviceClass::TrackedDeviceClass_HMD {
		wrap_hmd(pchDeviceSerialNumber, pDriver).unwrap_or_else(|err| {
			warn!("not wrapping hmd: {err}");
			pDriver
		})
	} else {
		pDriver
	};
	real_tracked_device_added()(host, pchDeviceSerialNumber, eDeviceClass, driver)
}

pub fn prepare_hmd() -> Result<()> {
	let vive = ViveDevice::open_first()?;
	#[cfg(windows)]
	vive.prepare_display()?;

	let mode = {
		let res = HMD_RESOLUTION.get();
		let modes = vive.query_modes();
		let mode = *modes.iter().find(|m| m.id == res as u8).unwrap_or(
			modes
				.first()
				.expect("device has at least one mode if opened"),
		);
		HMD_RESOLUTION.set(mode.id as i32);

		info!(
			"setting display mode {}: {}x{} at {} Hz",
			mode.id, mode.width, mode.height, mode.frame_rate
		);
		vive.set_mode(mode.id)?;
		mode
	};
	{
		let nc = NOISE_CANCEL.get();
		NOISE_CANCEL.set(nc);

		vive.toggle_noise_canceling(nc)?;
	}
	{
		// Brightness is driven at runtime by SteamVR's analog-gain slider
		// (steamvr.analogGain); apply the current value here and let the
		// status-thread watcher keep it in sync.
		let gain = ANALOG_GAIN.get().clamp(0.0, 1.0);
		let brightness = brightness_from_gain(gain);
		info!("display brightness: gain {gain:.3} -> {brightness}");
		vive.set_brightness(brightness)?;
	}

	let vive_config = vive.read_config()?;

	let lens = LensLibrary::new()
		.and_then(|e| {
			e.set_config(vive_config.inhouse_lens_correction.clone())?;
			Ok(e)
		})
		.map(|v| Rc::new(v) as Rc<dyn LensClient>)
		.unwrap_or_else(|e| {
			fatal(format!("Lens distortion library is failed to load, HMD image most probaly will be distorted and unusable.\nError: {e}"));
			Rc::new(StubClient)
		});

	let display = create_display(lens, mode);
	PREPARED_HMD
		.set(PreparedHmd { display, mode })
		.map_err(|_| Error::Internal("hmd is already prepared"))?;

	hook_tracked_device_added(tracked_device_added)
}

#[cfg(not(windows))]
fn fatal(s: String) {
	let zenity = var_os("STEAM_ZENITY").unwrap_or_else(|| OsString::from("zenity"));
	let mut cmd = Command::new(zenity);
	cmd.arg("--no-wrap").arg("--error").arg("--text").arg(&s);
	match cmd.spawn().and_then(|p| p.wait_with_output()) {
		Ok(v) => {
			info!(
				"zenity finished: {}\n{:?}\n{:?}",
				v.status, v.stdout, v.stderr
			)
		}
		Err(e) => {
			warn!("fatal error {s} remains unnoticed: {e}")
		}
	}
}

#[cfg(windows)]
fn fatal(s: String) {
	#[link(name = "user32")]
	unsafe extern "system" {
		fn MessageBoxW(
			window: *mut c_void,
			text: *const u16,
			caption: *const u16,
			kind: u32,
		) -> i32;
	}
	const MB_ICONERROR: u32 = 0x10;

	let text = s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
	let caption = "Vive Pro 2 driver\0".encode_utf16().collect::<Vec<_>>();
	unsafe {
		MessageBoxW(
			std::ptr::null_mut(),
			text.as_ptr(),
			caption.as_ptr(),
			MB_ICONERROR,
		)
	};
}
