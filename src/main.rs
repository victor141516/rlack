#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! rlack: a fast, native Slack client in Rust and egui.

mod app;
mod auth;
mod backend;
mod images;
mod model;
mod protocol;
mod richtext;
mod slack;
mod snapshot;
mod theme;
mod ui;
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
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("rlack")
        .with_app_id("rlack")
        .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../assets/app/rlack.png")).expect("the bundled icon is a valid PNG"))
        .with_inner_size(snapshot::size().unwrap_or([1360.0, 880.0]))
        .with_min_inner_size([860.0, 560.0]);
    if snapshot::enabled() {
        viewport = viewport.with_active(false);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "rlack",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, link)))),
    )
}
