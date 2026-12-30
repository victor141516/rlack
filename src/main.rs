#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! rlack: a fast, native Slack client in Rust and egui.

mod agent;
mod app;
mod auth;
mod backend;
mod blockkit;
mod call;
mod capture;
mod fold;
mod images;
mod media;
mod model;
mod notifications;
mod posting;
mod protocol;
mod richtext;
mod settings;
mod slack;
mod snapshot;
mod theme;
mod ui;
mod update;
mod workspace;

fn main() -> eframe::Result {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("rlack=info,warn")).init();
    // Started by the browser with a sign-in link: hand it to the running
    // window, or sign in with it here when there is none.
    let link = protocol::link_from_args();
    if let Some(link) = &link
        && protocol::forward(link)
    {
        return Ok(());
    }
    // The top bar is the title bar: on macOS under the hidden native one,
    // beside the traffic lights; elsewhere without a frame, unless chosen.
    fastframe_titlebar::init();
    fastframe_titlebar::set_enabled(!settings::load().system_title_bar);
    let macos = cfg!(target_os = "macos");
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("rlack")
        .with_app_id("rlack")
        .with_icon(theme::app_icon())
        .with_inner_size(snapshot::size().unwrap_or([1360.0, 880.0]))
        .with_min_inner_size([860.0, 560.0])
        .with_fullsize_content_view(macos)
        .with_titlebar_shown(!macos)
        .with_title_shown(!macos)
        .with_decorations(!fastframe_titlebar::enabled());
    if snapshot::enabled() {
        viewport = viewport.with_active(false);
    }
    let options = eframe::NativeOptions {
        viewport,
        clipboard_shortcuts: !ui::textmenu::reaches_clipboard(),
        ..Default::default()
    };
    eframe::run_native(
        "rlack",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, link)))),
    )
}
