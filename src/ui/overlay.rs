//! What the others draw over the screen you share, over the screen itself: a
//! window that can't be seen but for that, nor clicked, nor captured.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Pos2, Rect, ViewportCommand};

use super::huddle::Going;
use super::huddle_window::lines;
use crate::app::App;

/// How often it looks where what is shared is.
const FOLLOW: Duration = Duration::from_millis(200);

/// What the overlay follows.
#[derive(Clone, Default)]
pub struct Link(Arc<Mutex<Shared>>);

#[derive(Default)]
struct Shared {
    /// The huddle in which you are sharing.
    going: Option<Going>,
    /// The overlay is already hidden from captures.
    hidden: bool,
    /// Where what is shared was, and when. Asking takes a while on macOS.
    area: Option<(Instant, Rect)>,
}

/// The overlay, while you share something in the huddle of some workspace.
pub fn show(app: &App, ctx: &egui::Context) {
    // Snapshots draw every window inside the main one: this would cover it.
    if ctx.embed_viewports() {
        return;
    }
    let going = app.workspaces.iter().enumerate().find_map(|(at, ws)| Going::of(at, ws).filter(|it| it.sharing.is_some()));
    let link = app.overlay.clone();
    {
        let mut shared = link.0.lock().expect("overlay");
        shared.going = going;
        if shared.going.is_none() {
            *shared = Shared::default();
            return;
        }
    }
    let builder = egui::ViewportBuilder::default()
        .with_title("rlack: drawings on your screen")
        .with_active(false)
        .with_taskbar(false)
        .with_decorations(false)
        .with_has_shadow(false)
        .with_resizable(false)
        .with_transparent(true)
        .with_mouse_passthrough(true)
        .with_always_on_top();
    ctx.show_viewport_deferred(crate::call::overlay(), builder, move |ui, _| {
        let Shared { going, hidden, area } = &mut *link.0.lock().expect("overlay");
        let Some((going, sharing)) = going.as_ref().and_then(|going| Some((going, going.sharing.as_ref()?))) else {
            return;
        };
        // Newer macOS captures it all the same: the others then see their
        // lines twice, one over the other.
        if !std::mem::replace(hidden, true) {
            ui.send_viewport_cmd(ViewportCommand::ContentProtected(true));
        }
        // A window may be moved while it is drawn on.
        if area.is_none_or(|(at, _)| at.elapsed() >= FOLLOW) {
            *area = sharing.source.area(ui).map(|area| (Instant::now(), area));
        }
        let Some((_, area)) = *area else { return };
        follow(ui, area);
        let here = Rect::from_min_size(Pos2::ZERO, area.size());
        if lines(ui, going, &sharing.ink, here, true) {
            ui.ctx().request_repaint_after(FOLLOW);
        }
    });
}

/// Puts the overlay over `area`.
fn follow(ctx: &egui::Context, area: Rect) {
    let Some(now) = ctx.input(|input| input.viewport().inner_rect) else { return };
    if now.min.distance(area.min) > 1.0 {
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(area.min));
    }
    if (now.size() - area.size()).length() > 1.0 {
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(area.size()));
    }
}
