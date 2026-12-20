use std::{io, os::raw::c_char, ptr::addr_of, sync::OnceLock};

use cppvtbl::VtableRef;

use crate::{
	driver_context::get_interface,
	openvr::{
		ETrackedDeviceClass, ITrackedDeviceServerDriverVtable, IVRServerDriverHostVtable,
		IVRServerDriverHost_Version,
	},
	Error, Result,
};

pub type TrackedDeviceAdded = unsafe extern "C" fn(
	&VtableRef<IVRServerDriverHostVtable>,
	*const c_char,
	ETrackedDeviceClass,
	*const VtableRef<ITrackedDeviceServerDriverVtable>,
) -> bool;

static REAL_TRACKED_DEVICE_ADDED: OnceLock<TrackedDeviceAdded> = OnceLock::new();

pub fn real_tracked_device_added() -> TrackedDeviceAdded {
	*REAL_TRACKED_DEVICE_ADDED
		.get()
		.expect("hook is called only after installation")
}

pub fn hook_tracked_device_added(hook: TrackedDeviceAdded) -> Result<()> {
	let host: &VtableRef<IVRServerDriverHostVtable> = get_interface(IVRServerDriverHost_Version)?;
	let vtable = unsafe {
		*(host as *const VtableRef<IVRServerDriverHostVtable>
			as *const *const IVRServerDriverHostVtable)
	};
	let slot = unsafe { addr_of!((*vtable).TrackedDeviceAdded) } as *mut TrackedDeviceAdded;
	let real = unsafe { slot.read() };
	if real as usize == hook as usize {
		return Ok(());
	}
	REAL_TRACKED_DEVICE_ADDED
		.set(real)
		.map_err(|_| Error::Internal("driver host is already hooked"))?;
	unsafe { write_protected(slot, hook) }
}

unsafe fn write_protected<T>(slot: *mut T, value: T) -> Result<()> {
	let _protection = unsafe {
		region::protect_with_handle(
			slot.cast::<u8>(),
			std::mem::size_of::<T>(),
			region::Protection::READ_WRITE_EXECUTE,
		)
	}
	.map_err(io::Error::from)?;
	unsafe { slot.write(value) };
	Ok(())
}
