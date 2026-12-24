//! `ScreenCaptureKit`. macOS asks for leave to record the screen the first
//! time, and shows that it is being recorded.

use anyhow::{Context as _, Result, anyhow};
use screencapturekit::cv::CVPixelBufferLockFlags;
use screencapturekit::prelude::*;
use screencapturekit::shareable_content::SCShareableContentInfo;
use screencapturekit::stream::delegate_trait::StreamCallbacks;

use super::{Outlet, Source, Use};

#[derive(Clone)]
pub enum Target {
    Screen(SCDisplay),
    Window(SCWindow),
}

pub fn sources() -> Result<Vec<Source>> {
    let content = SCShareableContent::create()
        .with_on_screen_windows_only(true)
        .with_exclude_desktop_windows(true)
        .get()
        .map_err(|error| {
            anyhow!("allow rlack in System Settings › Privacy & Security › Screen Recording, and open it again ({error})")
        })?;
    let screens = content.displays().into_iter().enumerate().map(|(at, display)| Source {
        name: format!("Screen {}", at + 1),
        app: None,
        target: Target::Screen(display),
    });
    let windows = content.windows().into_iter().filter_map(|window| {
        let name = window.title().filter(|title| !title.is_empty())?;
        // The others are menus, the Dock and the like.
        if window.window_layer() != 0 {
            return None;
        }
        let app = window.owning_application()?.application_name();
        Some(Source { name, app: Some(app), target: Target::Window(window) })
    });
    Ok(screens.chain(windows).collect())
}

pub fn area(target: &Target, ctx: &egui::Context) -> Option<egui::Rect> {
    // A window only says where it was when it was listed.
    let frame = match target {
        Target::Screen(display) => display.frame(),
        Target::Window(window) => {
            let content = SCShareableContent::get().ok()?;
            content.windows().into_iter().find(|there| there.window_id() == window.window_id())?.frame()
        }
    };
    let corner = egui::pos2(frame.origin.x as f32, frame.origin.y as f32);
    let size = egui::vec2(frame.size.width as f32, frame.size.height as f32);
    // In points, which egui's are but for its zoom.
    Some(egui::Rect::from_min_size(corner, size) / ctx.zoom_factor())
}

pub struct Capture(SCStream);

impl Capture {
    pub fn start(target: &Target, usage: Use, outlet: Outlet) -> Result<Self> {
        let filter = match target {
            Target::Screen(display) => SCContentFilter::create().with_display(display).with_excluding_windows(&[]),
            Target::Window(window) => SCContentFilter::create().with_window(window),
        };
        let filter = filter.build()?;
        // In pixels since macOS 14; before, in points.
        let (width, height) = SCShareableContentInfo::for_filter(&filter).map_or_else(
            || match target {
                Target::Screen(display) => (display.width(), display.height()),
                Target::Window(window) => {
                    let size = window.frame().size;
                    (size.width as u32, size.height as u32)
                }
            },
            |info| info.pixel_size(),
        );
        let config = SCStreamConfiguration::new()
            .with_width(width.max(2))
            .with_height(height.max(2))
            .with_pixel_format(PixelFormat::BGRA)
            .with_shows_cursor(usage == Use::Share)
            .with_fps(crate::capture::RATE);
        let gone = outlet.clone();
        let delegate = StreamCallbacks::new().on_error(move |error| {
            log::info!("a capture ended: {error}");
            gone.finish(Ok(()));
        });
        let mut stream = SCStream::new_with_delegate(&filter, &config, delegate)?;
        let take = move |sample: CMSampleBuffer, _| {
            // Without one when nothing has changed.
            let Some(buffer) = sample.pixel_buffer() else { return };
            let Ok(pixels) = buffer.lock(CVPixelBufferLockFlags::READ_ONLY) else { return };
            // SAFETY: it is locked to be read, and nothing writes to it until
            // it is given back.
            if let Some(data) = unsafe { pixels.as_slice() } {
                outlet.put(pixels.width(), pixels.bytes_per_row(), data, false);
            }
        };
        stream.add_output_handler(take, SCStreamOutputType::Screen).context("macOS can't capture it")?;
        stream.start_capture()?;
        Ok(Self(stream))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Err(error) = self.0.stop_capture() {
            log::info!("stopping a capture: {error}");
        }
    }
}
