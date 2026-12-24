//! The cameras: DirectShow on Windows, which OBS's virtual one needs,
//! AVFoundation on macOS and V4L2 on Linux, all through ccap.

use std::ffi::CString;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use ccap::sys;

use super::Outlet;

/// What is asked of a camera; it gives the closest it has.
const SIZE: (f64, f64) = (1280.0, 720.0);
/// A camera that gives nothing for this long isn't working.
const SILENCE: Duration = Duration::from_secs(8);

/// The cameras there are, by name. None is turned on.
pub fn cameras() -> Vec<String> {
    // On a thread of its own: Windows' way to them differs from the one the
    // interface's is set up with.
    std::thread::spawn(|| Device::new().map(|device| device.names()).unwrap_or_default()).join().unwrap_or_default()
}

/// A camera turned on, until dropped.
pub struct Camera(Arc<AtomicBool>);

impl Camera {
    /// Turns on the camera called `name`, or the first one. Its pictures go
    /// to `outlet`, and why it stops if it does.
    pub fn start(name: Option<String>, outlet: Outlet) -> Result<Self> {
        let over = Arc::<AtomicBool>::default();
        let flag = over.clone();
        // Cameras take their time to open.
        std::thread::Builder::new().name("camera".to_owned()).spawn(move || {
            let how = run(name.as_deref(), &outlet, &flag).map_err(|error| format!("{error:#}"));
            outlet.finish(how);
        })?;
        Ok(Self(over))
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn run(name: Option<&str>, outlet: &Outlet, over: &AtomicBool) -> Result<()> {
    let mut device = Device::new()?;
    let mut known = device.names();
    if crate::snapshot::enabled() {
        known.retain(|name| std::env::var("RLACK_CAMERA").is_ok_and(|allowed| allowed == *name));
    }
    // The one chosen may be unplugged.
    let name = name.filter(|name| known.iter().any(|known| known == name)).or(known.first().map(String::as_str));
    let name = name.context("there is no camera")?;
    device.open(name)?;
    let mut seen = Instant::now();
    while !over.load(Ordering::Relaxed) {
        if device.grab(outlet)? {
            seen = Instant::now();
        }
        ensure!(seen.elapsed() < SILENCE, "{name} gives no picture");
    }
    Ok(())
}

/// A camera of ccap's. Its own Rust interface forgets the size and the
/// format asked for when it opens one, and opens them all to list them.
struct Device(*mut sys::CcapProvider);

impl Device {
    fn new() -> Result<Self> {
        // SAFETY: it takes nothing, and gives a provider that is ours.
        let provider = unsafe { sys::ccap_provider_create() };
        ensure!(!provider.is_null(), "the cameras can't be reached");
        Ok(Self(provider))
    }

    fn names(&self) -> Vec<String> {
        let mut list = Box::<sys::CcapDeviceNamesList>::default();
        // SAFETY: the provider lives as long as `self`, and the list is plain
        // memory for the call to fill.
        if !unsafe { sys::ccap_provider_find_device_names_list(self.0, &raw mut *list) } {
            return Vec::new();
        }
        let text = |name: &[std::ffi::c_char]| {
            let bytes: Vec<u8> = name.iter().take_while(|byte| **byte != 0).map(|byte| *byte as u8).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        };
        list.deviceNames.iter().take(list.deviceCount).map(|name| text(name)).collect()
    }

    fn open(&mut self, name: &str) -> Result<()> {
        let device = CString::new(name)?;
        let asked = [
            (sys::CcapPropertyName_CCAP_PROPERTY_WIDTH, SIZE.0),
            (sys::CcapPropertyName_CCAP_PROPERTY_HEIGHT, SIZE.1),
            (
                sys::CcapPropertyName_CCAP_PROPERTY_PIXEL_FORMAT_OUTPUT,
                f64::from(sys::CcapPixelFormat_CCAP_PIXEL_FORMAT_BGRA32),
            ),
        ];
        for (property, value) in asked {
            // SAFETY: the provider lives as long as `self`.
            let _ = unsafe { sys::ccap_provider_set_property(self.0, property, value) };
        }
        // SAFETY: as above, and the name outlives the call.
        let opened = unsafe { sys::ccap_provider_open(self.0, device.as_ptr(), true) };
        ensure!(opened, "{name} can't be opened: another app may be using it");
        Ok(())
    }

    /// Leaves the next picture in `outlet`. Whether it came soon.
    fn grab(&mut self, outlet: &Outlet) -> Result<bool> {
        // SAFETY: the provider lives as long as `self`.
        let frame = unsafe { sys::ccap_provider_grab(self.0, 200) };
        if frame.is_null() {
            return Ok(false);
        }
        let mut info = sys::CcapVideoFrameInfo::default();
        // SAFETY: the frame is ours until it is released, below.
        let known = unsafe { sys::ccap_video_frame_get_info(frame, &raw mut info) }
            && info.pixelFormat == sys::CcapPixelFormat_CCAP_PIXEL_FORMAT_BGRA32
            && !info.data[0].is_null();
        if known {
            let stride = info.stride[0] as usize;
            // SAFETY: this format has a single plane, of as many rows as the
            // picture; nothing changes it while the frame is ours.
            let data = unsafe { std::slice::from_raw_parts(info.data[0], stride * info.height as usize) };
            let upside_down = info.orientation == sys::CcapFrameOrientation_CCAP_FRAME_ORIENTATION_BOTTOM_TO_TOP;
            outlet.put(info.width as usize, stride, data, upside_down);
        }
        // SAFETY: it is ours, and nothing points to it any more.
        unsafe { sys::ccap_video_frame_release(frame) };
        ensure!(known, "it gives a kind of picture rlack doesn't know");
        Ok(true)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: it is ours, and this is its last use.
        unsafe { sys::ccap_provider_destroy(self.0) };
    }
}
