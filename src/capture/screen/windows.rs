//! Windows Graphics Capture, which sees a window even behind others. Windows
//! draws a yellow line around what is shared.

use std::time::Duration;

use anyhow::{Result, anyhow};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, GraphicsCaptureItemType,
    MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

use super::{Outlet, Source, Use};

#[derive(Clone, Copy)]
pub enum Target {
    Screen(Monitor),
    Window(Window),
}

pub fn sources() -> Result<Vec<Source>> {
    let screens = Monitor::enumerate()?.into_iter().enumerate().map(|(at, monitor)| {
        let name = match monitor.name() {
            Ok(name) if !name.is_empty() => format!("Screen {} ({name})", at + 1),
            _ => format!("Screen {}", at + 1),
        };
        Source { name, app: None, target: Target::Screen(monitor) }
    });
    let windows = Window::enumerate()?.into_iter().filter_map(|window| {
        let name = window.title().ok().filter(|title| !title.is_empty())?;
        let app = window.process_name().unwrap_or_default();
        let app = app.strip_suffix(".exe").unwrap_or(&app).to_owned();
        Some(Source { name, app: Some(app), target: Target::Window(window) })
    });
    Ok(screens.chain(windows).collect())
}

pub fn area(target: &Target, ctx: &egui::Context) -> Option<egui::Rect> {
    let rect = match target {
        Target::Screen(monitor) => {
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            // SAFETY: the call only writes to `info`, which says its size,
            // and fails for a screen that is gone.
            let found = unsafe { GetMonitorInfoW(HMONITOR(monitor.as_raw_hmonitor()), &raw mut info) };
            found.as_bool().then_some(info.rcMonitor)?
        }
        Target::Window(window) => window.rect().ok()?,
    };
    let corner = |x: i32, y: i32| egui::pos2(x as f32, y as f32);
    let pixels = egui::Rect::from_min_max(corner(rect.left, rect.top), corner(rect.right, rect.bottom));
    Some(pixels / ctx.pixels_per_point())
}

pub struct Capture(Option<CaptureControl<Handler, anyhow::Error>>);

impl Capture {
    pub fn start(target: &Target, usage: Use, outlet: Outlet) -> Result<Self> {
        let control = match *target {
            Target::Screen(monitor) => start(monitor, usage, outlet),
            Target::Window(window) => start(window, usage, outlet),
        };
        Ok(Self(Some(control?)))
    }
}

fn start<T>(item: T, usage: Use, outlet: Outlet) -> Result<CaptureControl<Handler, anyhow::Error>>
where
    T: TryInto<GraphicsCaptureItemType> + Send + 'static,
{
    // Before Windows 11 neither can be asked for.
    let border = if usage == Use::Glimpse && GraphicsCaptureApi::is_border_settings_supported()? {
        DrawBorderSettings::WithoutBorder
    } else {
        DrawBorderSettings::Default
    };
    let pace = if GraphicsCaptureApi::is_minimum_update_interval_supported()? {
        MinimumUpdateIntervalSettings::Custom(Duration::from_millis(60))
    } else {
        MinimumUpdateIntervalSettings::Default
    };
    let settings = Settings::new(
        item,
        CursorCaptureSettings::Default,
        border,
        SecondaryWindowSettings::Default,
        pace,
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        outlet,
    );
    Handler::start_free_threaded(settings).map_err(|error| anyhow!("Windows can't capture it: {error}"))
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(Err(error)) = self.0.take().map(CaptureControl::stop) {
            log::warn!("stopping a capture: {error}");
        }
    }
}

struct Handler(Outlet);

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Outlet;
    type Error = anyhow::Error;

    fn new(context: Context<Outlet>) -> Result<Self> {
        Ok(Self(context.flags))
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _: InternalCaptureControl) -> Result<()> {
        let mut buffer = frame.buffer()?;
        let (width, stride) = (buffer.width() as usize, buffer.row_pitch() as usize);
        self.0.put(width, stride, buffer.as_raw_buffer(), false);
        Ok(())
    }

    fn on_closed(&mut self) -> Result<()> {
        self.0.finish(Ok(()));
        Ok(())
    }
}
