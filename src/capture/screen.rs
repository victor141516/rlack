//! The screens and the windows there are to share, and capturing one: each
//! system in its own way, behind the same few names.

#[cfg_attr(windows, path = "screen/windows.rs")]
#[cfg_attr(target_os = "macos", path = "screen/macos.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "screen/other.rs")]
mod system;

use std::time::Duration;

use anyhow::Result;

use super::{Next, Outlet, Picture};

/// A screen or a window that can be shared.
#[derive(Clone)]
pub struct Source {
    /// A window's title, or which screen it is.
    pub name: String,
    /// The app whose window it is; none for a screen.
    pub app: Option<String>,
    target: system::Target,
}

/// Whether this system's screens can be shared.
pub const POSSIBLE: bool = cfg!(any(windows, target_os = "macos"));

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// What a capture is for.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    /// Shown to others: the system may mark what is being captured.
    Share,
    /// One picture, to tell it from others.
    Glimpse,
}

/// The screens and the windows there are, the windows from the front to the
/// back.
pub fn sources() -> Result<Vec<Source>> {
    let mut sources = system::sources()?;
    if crate::snapshot::enabled() {
        let allowed = std::env::var("RLACK_SHARE").unwrap_or_default();
        sources.retain(|source| !allowed.is_empty() && source.name.contains(&allowed));
    }
    Ok(sources)
}

impl Source {
    /// How it looks now; nothing if it can't be seen, as when it is
    /// minimized.
    pub fn glimpse(&self) -> Option<Picture> {
        let outlet = Outlet::default();
        let _capture = system::Capture::start(&self.target, Use::Glimpse, outlet.clone()).ok()?;
        match outlet.next(Duration::from_secs(1)) {
            Next::Picture(picture) => Some(picture),
            Next::Same | Next::Over(_) => None,
        }
    }

    /// Where it is, as the window of `ctx` measures.
    pub fn area(&self, ctx: &egui::Context) -> Option<egui::Rect> {
        system::area(&self.target, ctx).filter(egui::Rect::is_positive)
    }

    /// Captures it into `outlet` until the capture is dropped, or it is gone.
    pub fn capture(&self, outlet: Outlet) -> Result<Capture> {
        system::Capture::start(&self.target, Use::Share, outlet).map(Capture)
    }
}

/// A screen or a window being captured, until dropped.
pub struct Capture(#[expect(dead_code, reason = "it is there to be dropped")] system::Capture);
