//! A development aid for checking the interface without touching it:
//! `RLACK_SNAPSHOT=out.png` saves a picture of the window once the open
//! conversation and its pictures have loaded, then quits.
//!
//! - `RLACK_CHANNEL=name` opens a channel (or DM) by its sidebar name.
//! - `RLACK_THREAD=ts` opens that message's thread.
//! - `RLACK_SIZE=1400x900` sets the window size.
//! - `RLACK_ATTACH=a.png;b.txt` stages files (a path list) in the open
//!   composer: the thread's when one is open, else the channel's.
//! - `RLACK_VIEW=name.png` opens the newest file of that name in the
//!   picture viewer.
//! - `RLACK_DRAFT=text` types `text` (`\n` breaks lines) in that composer.
//! - `RLACK_FORMAT_BAR=1` shows the composers' formatting bar.
//! - `RLACK_SCROLL=top` shows the top of the conversation instead of
//!   its end.
//! - `RLACK_SHOW=view` opens a view over the conversation: `browse`,
//!   `people` or `groups` (the Directories page on its Channels, People
//!   or User Groups tab), `create`, `new-message[:query or user id]`,
//!   `profile[:user id]`
//!   (the profile panel, yourself by default), `preferences[:appearance]`
//!   or `preferences:agents` (Preferences, on Notifications, Appearance or
//!   AI agents), `status[:text]` (your
//!   profile with the Set a status dialog, `text` typed in it),
//!   `search:query`, `details` or `members` (the
//!   open conversation's), `files[:query]` (the rail's Files view, searching
//!   for `query`), `notifications`
//!   (the open conversation's bell popup), `activity[:dms|mentions|threads]`
//!   (the rail's Activity page, on that tab), `threads` (the sidebar's
//!   Threads view), `drafts[:scheduled|sent]` (Drafts & sent, on that tab),
//!   `picker[:query]` (the emoji picker over the composer), `me-menu` and
//!   `team-menu` (the menus of your picture and of the workspace's name),
//!   `jump-picker` (the day pill's "Jump to a specific date"),
//!   `jump:YYYY-MM-DD` (the open conversation jumps to that day),
//!   `thread-options` (the open thread's ⋮ menu, with `RLACK_THREAD`),
//!   `saved[:ts]` (the Saved view, with that saved message open beside
//!   it), `huddle` (goes into the open conversation's huddle, its window
//!   drawn inside the main one),
//!   `saved-clean-up` (the Saved view's Clean up menu), `saved-more:ts` (that
//!   item's toolbar and ⋮ menu), `saved-clear-all` (the "Remove all saved
//!   items?" confirmation),
//!   `more:ts` (the More actions menu of the open conversation's message
//!   at `ts`), `forward:ts[:query]` (the Forward dialog for that message,
//!   `query` typed in its search).
//! - `RLACK_HOVER=ts` draws the open conversation's message at `ts` as
//!   if the pointer were on it, with its toolbar.
//! - `RLACK_THREAD_WINDOW=ts` opens that message's thread in a window of
//!   its own, drawn inside the main window so the picture shows it.
//! - `RLACK_KEYS=alt+down,alt+up` presses those keys in turn once the
//!   conversation has loaded, each after the last one's has.
//! - `RLACK_CLICK=x,y` clicks there (in points) after `RLACK_SHOW` and
//!   the keys; `right:x,y` with the right button, `ctrl:x,y` with Ctrl
//!   held, `move:x,y` only moves
//!   the pointer there, `drag:x,y:x,y` drags
//!   from the one point to the other, `type:text` types, `key:ctrl+Enter`
//!   presses, `copy` and `paste` copy and paste (without the system's
//!   clipboard), `scroll:-300` turns the wheel, `wait:3` waits that many
//!   seconds, `huddle` gives the next ones to the huddle's own window and
//!   `main` to the main one again, and `;` runs several in turn.
//! - `RLACK_SAVE_DRAFTS=1` lets the composers' text go to Slack as drafts
//!   (snapshots keep it to themselves otherwise).
//! - `RLACK_NOTIFY=1` shows desktop notifications (snapshots show none
//!   otherwise).
//! - `RLACK_HOLD=60` keeps the window open that many seconds once ready,
//!   then takes the picture: time for messages to come in and notify.
//! - `RLACK_MCP=47526:token` runs the agents' MCP server on that port with
//!   that token (snapshots leave the settings' one alone).
//! - `RLACK_HUDDLE_SOUND=file` keeps what a huddle would play, as 32-bit
//!   floats at 48 kHz. Snapshots talk in huddles with a beep, and leave the
//!   microphone and the speakers alone.
//! - `RLACK_CAMERA=name` is the only camera a snapshot may turn on.
//! - `RLACK_SHARE=name` lets a snapshot see only the screens and windows with
//!   that in their name, to share them.
//! - `RLACK_VERSION=0.1.0` checks for updates as if that version were
//!   running (snapshots don't check otherwise).
//!
//! The window opens without taking the keyboard focus.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::app::App;
use crate::model::ActivityTab;
use crate::ui::view::{DirectoryTab, DraftsTab, Modal, NewChannel, Preferences, PrefsSection, SidebarMode};
use crate::ui::{self, Action};
use crate::workspace::{Status, Workspace};

pub struct Snapshot {
    path: PathBuf,
    channel: Option<String>,
    thread: Option<String>,
    attach: Option<Vec<PathBuf>>,
    draft: Option<String>,
    format_bar: bool,
    scroll_top: bool,
    /// Waiting for the staged files to arrive.
    attaching: bool,
    view: Option<String>,
    show: Option<String>,
    hover: Option<String>,
    /// `RLACK_THREAD_WINDOW`: the thread to open in a window of its own.
    thread_window: Option<String>,
    /// `RLACK_SHOW=saved:ts`: the saved message to open beside the list
    /// once it is here.
    saved_item: Option<String>,
    /// `RLACK_SHOW=saved-clean-up` or `saved-more:ts`: the Saved view's
    /// menu to hold open, `None` for Clean up, once the list is drawn.
    saved_menu: Option<Option<String>>,
    /// `RLACK_KEYS` and `RLACK_CLICK`, each a frame's input, the next
    /// last.
    inputs: Vec<Input>,
    /// The input for the next frame.
    press: Input,
    /// When the last input went in.
    pressed_at: f64,
    /// `RLACK_SAVE_DRAFTS`: the composers' text goes to Slack.
    pub save_drafts: bool,
    /// How long the window stays ready before the picture, in seconds.
    hold: f64,
    settled_since: Option<f64>,
    requested: bool,
    done: Arc<AtomicBool>,
}

/// What a window gets in a frame.
#[derive(Default)]
struct Input {
    window: egui::ViewportId,
    events: Vec<egui::Event>,
}

pub fn size() -> Option<[f32; 2]> {
    let value = std::env::var("RLACK_SIZE").ok()?;
    let (w, h) = value.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

pub fn enabled() -> bool {
    std::env::var_os("RLACK_SNAPSHOT").is_some()
}

/// Runs `step` every hundredth of a second until it says it is done.
fn beat(mut step: impl FnMut() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let mut next = std::time::Instant::now();
        while !step() {
            next += std::time::Duration::from_millis(10);
            std::thread::sleep(next.saturating_duration_since(std::time::Instant::now()));
        }
    });
}

/// A voice for huddles: a 620 Hz beep, on and off four times a second, at
/// 48 kHz.
pub fn hum(voice: std::sync::mpsc::Sender<Vec<f32>>) {
    let mut at = 0u32;
    beat(move || {
        let sample = |at: u32| {
            let on = (at / 6000).is_multiple_of(2);
            if on { (at as f32 * 620.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.3 } else { 0.0 }
        };
        let chunk = (at..at + 480).map(sample).collect();
        at = (at + 480) % 48_000;
        voice.send(chunk).is_err()
    });
}

/// Takes the sound of a huddle in place of the speakers, for
/// `RLACK_HUDDLE_SOUND`.
pub fn record(mut next: impl FnMut() -> f32 + Send + 'static) {
    use std::io::Write as _;
    let mut file = std::env::var_os("RLACK_HUDDLE_SOUND").and_then(|path| std::fs::File::create(path).ok());
    beat(move || {
        let bytes: Vec<u8> = (0..480).flat_map(|_| next().to_le_bytes()).collect();
        file.as_mut().is_some_and(|file| file.write_all(&bytes).is_err())
    });
}

impl Snapshot {
    pub fn from_env() -> Option<Self> {
        let path = std::env::var_os("RLACK_SNAPSHOT")?;
        Some(Self {
            path: PathBuf::from(path),
            channel: std::env::var("RLACK_CHANNEL").ok(),
            thread: std::env::var("RLACK_THREAD").ok(),
            attach: std::env::var_os("RLACK_ATTACH").map(|paths| std::env::split_paths(&paths).collect()),
            draft: std::env::var("RLACK_DRAFT").ok().map(|text| text.replace("\\n", "\n")),
            format_bar: std::env::var_os("RLACK_FORMAT_BAR").is_some(),
            scroll_top: std::env::var("RLACK_SCROLL").is_ok_and(|value| value == "top"),
            attaching: false,
            view: std::env::var("RLACK_VIEW").ok(),
            show: std::env::var("RLACK_SHOW").ok(),
            hover: std::env::var("RLACK_HOVER").ok(),
            thread_window: std::env::var("RLACK_THREAD_WINDOW").ok(),
            saved_item: None,
            saved_menu: None,
            inputs: inputs(),
            press: Input::default(),
            pressed_at: 0.0,
            save_drafts: std::env::var_os("RLACK_SAVE_DRAFTS").is_some(),
            hold: std::env::var("RLACK_HOLD").ok().and_then(|secs| secs.parse().ok()).unwrap_or(1.5),
            settled_since: None,
            requested: false,
            done: Arc::default(),
        })
    }

    /// Once per frame, after the interface is drawn.
    pub fn tick(&mut self, app: &mut App, ctx: &egui::Context) {
        if self.done.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        let now = ctx.input(|input| input.time);
        if app.login.as_ref().is_some_and(crate::app::Login::busy) {
            self.settled_since = None;
            return;
        }
        if app.updates.checking() {
            self.settled_since = None;
            return;
        }
        let pending_images = app.images.pending();
        let Some(ws) = app.workspaces.get_mut(app.active) else {
            // The sign-in screen: picture it as it is.
            self.settle(now, true, ctx);
            return;
        };
        if ws.status != Status::Ready {
            self.settled_since = None;
            return;
        }
        if let Some(name) = self.channel.clone() {
            let found = ws
                .conversations
                .iter()
                .find(|c| c.name == name || ws.title(c) == name)
                .map(|c| c.id.clone());
            // Opened once: keys may move on from it.
            if let Some(id) = found {
                if ws.current.as_deref() != Some(id.as_str()) {
                    ws.open(&id);
                }
                self.channel = None;
            }
        }
        let loaded = ws
            .current
            .as_ref()
            .and_then(|c| ws.histories.get(c))
            .is_some_and(|h| h.loaded && !h.loading);
        if loaded
            && let Some(ts) = self.thread.take()
            && let Some(channel) = ws.current.clone()
        {
            ws.open_thread(&channel, &ts);
        }
        if loaded
            && let Some(ts) = self.thread_window.take()
            && let Some(channel) = ws.current.clone()
        {
            ws.open_thread_window(&channel, &ts);
            // eframe can't picture a second native window, so the window is
            // drawn inside the main one, as egui embeds viewports.
            ctx.set_embed_viewports(true);
        }
        let thread_ready = ws
            .thread
            .iter()
            .chain(&ws.thread_windows)
            .filter_map(|key| ws.threads.get(key))
            .all(|thread| !thread.loading);
        if loaded
            && thread_ready
            && let Some(paths) = self.attach.take()
            && let Some(channel) = ws.current.clone()
        {
            let key = match &ws.thread {
                Some((thread_channel, ts)) => format!("{thread_channel}/{ts}"),
                None => channel,
            };
            ws.backend.send(crate::backend::Command::StagePaths { key, paths });
            self.attaching = true;
        }
        if self.format_bar {
            ws.view.format_bar = true;
        }
        if loaded
            && self.scroll_top
            && let Some(channel) = ws.current.clone()
        {
            ws.view.forced_offset.insert(channel, 0.0);
        }
        if loaded
            && thread_ready
            && let Some(text) = self.draft.take()
            && let Some(channel) = ws.current.clone()
        {
            let key = match &ws.thread {
                Some((thread_channel, ts)) => format!("{thread_channel}/{ts}"),
                None => channel,
            };
            ws.view.draft(&key).text = text;
            // Focused, as after typing it: suggestions show for `@`, `#`, `:`.
            ws.view.focus = Some(key);
        }
        if loaded
            && let Some(name) = self.view.take()
        {
            ws.view.viewer = ws
                .current
                .as_ref()
                .and_then(|c| ws.histories.get(c))
                .and_then(|h| h.messages.iter().rev().flat_map(|m| &m.files).find(|f| f.name == name))
                .map(|file| ui::view::Viewer { file: file.clone(), from: None });
        }
        if loaded && let Some(ts) = self.hover.take() {
            ws.view.hover = Some(ts);
        }
        if loaded
            && thread_ready
            && let Some(view) = self.show.take()
        {
            self.saved_item = view.strip_prefix("saved:").map(str::to_owned);
            self.saved_menu = match view.split_once(':').unwrap_or((&view, "")) {
                ("saved-clean-up", _) => Some(None),
                ("saved-more", ts) => Some(Some(ts.to_owned())),
                _ => None,
            };
            show(ws, &view, ctx);
        }
        // A popup not drawn in a frame closes: opened again until the list
        // shows it.
        if let Some(menu) = &self.saved_menu {
            let item = ws
                .saved_items()
                .into_iter()
                .find(|item| ws.saved_message(&item.channel, &item.ts).is_some() && menu.as_ref().is_none_or(|ts| *ts == item.ts))
                .map(|item| (item.channel.clone(), item.ts.clone()));
            match (menu, item) {
                (None, Some(_)) => egui::Popup::open_id(ctx, ui::saved::clean_up_menu_id()),
                (Some(_), Some((channel, ts))) => egui::Popup::open_id(ctx, ui::saved::more_menu_id(&channel, &ts)),
                (_, None) => self.settled_since = None,
            }
        }
        if let Some(ts) = self.saved_item.clone() {
            let channel = ws
                .saved_items()
                .into_iter()
                .find(|item| item.ts == ts && ws.saved_message(&item.channel, &ts).is_some())
                .map(|item| item.channel.clone());
            match channel {
                Some(channel) => {
                    ws.open_saved(&channel, &ts);
                    self.saved_item = None;
                }
                None => {
                    self.settled_since = None;
                    return;
                }
            }
        }
        let split_loading = ws
            .split
            .as_ref()
            .and_then(|channel| ws.histories.get(channel))
            .is_some_and(|history| !history.loaded || history.loading);
        if ws.directory.loading
            || ws.everyone.loading
            || ws.groups.loading
            || ws.results.loading
            || ws.files.loading
            || ws.activity.loading
            || ws.followed.loading
            || ws.outbox.loading
            || ws.outbox.sent_loading
            || ws.saved_loading
            || split_loading
        {
            self.settled_since = None;
            return;
        }
        // Half a second apart, for a dialog just opened to be drawn.
        if loaded && thread_ready && !self.inputs.is_empty() {
            if now - self.pressed_at >= 0.5
                && let Some(input) = self.inputs.pop()
            {
                self.press = input;
                for event in &mut self.press.events {
                    if let egui::Event::Paste(text) = event {
                        *text = ui::textmenu::copied_text(ctx).unwrap_or_default();
                    }
                }
                self.pressed_at = now;
                ctx.request_repaint_of(self.press.window);
            }
            self.settled_since = None;
            ctx.request_repaint();
            return;
        }
        let attached = !self.attaching || !ws.staged.is_empty();
        self.settle(now, loaded && thread_ready && attached && !pending_images, ctx);
    }

    /// Before a frame: the key press or click `RLACK_KEYS` or
    /// `RLACK_CLICK` has next.
    pub fn input(&mut self, raw: &mut egui::RawInput) {
        // The huddle's window may be drawn inside the main one.
        if self.press.window != raw.viewport_id && raw.viewports.contains_key(&self.press.window) {
            return;
        }
        if !self.press.events.is_empty() {
            // The window is never brought to the front, and some keys only
            // count with it there.
            raw.focused = true;
        }
        raw.events.append(&mut self.press.events);
    }

    fn settle(&mut self, now: f64, ready: bool, ctx: &egui::Context) {
        if !ready {
            self.settled_since = None;
            return;
        }
        let since = *self.settled_since.get_or_insert(now);
        if self.requested {
            return;
        }
        if now - since < self.hold {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(self.hold - (now - since)));
            return;
        }
        self.requested = true;
        let path = self.path.clone();
        let done = self.done.clone();
        let repaint = ctx.clone();
        ctx.request_screenshot(move |image: Arc<egui::ColorImage>| {
            let [width, height] = image.resolution();
            let pixels: Vec<u8> = image
                .pixels()
                .iter()
                .flat_map(|pixel| pixel.to_srgba_unmultiplied())
                .collect();
            match image::RgbaImage::from_raw(width as u32, height as u32, pixels) {
                Some(picture) => {
                    if let Err(error) = picture.save(&path) {
                        log::error!("snapshot: {error}");
                    }
                }
                None => log::error!("snapshot: bad image size"),
            }
            done.store(true, Ordering::Release);
            repaint.request_repaint();
        });
    }
}

/// The frames of input `RLACK_KEYS` and `RLACK_CLICK` ask for, the first
/// last.
fn inputs() -> Vec<Input> {
    let mut inputs: Vec<Vec<egui::Event>> = std::env::var("RLACK_KEYS")
        .map(|keys| {
            keys.split(',')
                .filter_map(parse_key)
                .map(key_press)
                .collect()
        })
        .unwrap_or_default();
    // From which input on each window gets them.
    let mut windows = vec![(0, egui::ViewportId::ROOT)];
    let point = |at: &str| {
        let (x, y) = at.split_once(',')?;
        Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
    };
    let button = |pos, button, pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for step in std::env::var("RLACK_CLICK").unwrap_or_default().split(';').filter(|step| !step.trim().is_empty()) {
        let (kind, at) = match step.trim() {
            step @ ("copy" | "paste" | "huddle" | "main") => (step, ""),
            step => step.split_once(':').unwrap_or(("left", step)),
        };
        match kind {
            "huddle" | "main" => {
                let window = if kind == "huddle" { crate::call::window() } else { egui::ViewportId::ROOT };
                windows.push((inputs.len(), window));
            }
            "copy" => inputs.push(vec![egui::Event::Copy]),
            "paste" => inputs.push(vec![egui::Event::Paste(String::new())]),
            "drag" => {
                let Some((from, to)) = at.split_once(':').and_then(|(from, to)| Some((point(from)?, point(to)?))) else {
                    log::warn!("RLACK_CLICK: bad drag {step}");
                    continue;
                };
                let primary = egui::PointerButton::Primary;
                inputs.push(vec![egui::Event::PointerMoved(from)]);
                inputs.push(vec![button(from, primary, true)]);
                inputs.push(vec![egui::Event::PointerMoved(from.lerp(to, 0.5))]);
                inputs.push(vec![egui::Event::PointerMoved(to)]);
                inputs.push(vec![button(to, primary, false)]);
            }
            "ctrl" => {
                let Some(pos) = point(at) else {
                    log::warn!("RLACK_CLICK: bad point {step}");
                    continue;
                };
                let modifiers = egui::Modifiers::COMMAND;
                let press = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                };
                inputs.push(vec![egui::Event::PointerMoved(pos), egui::Event::ModifiersChanged(modifiers)]);
                inputs.push(vec![press(true)]);
                inputs.push(vec![press(false)]);
                inputs.push(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
            }
            "left" | "right" => {
                let Some(pos) = point(at) else {
                    log::warn!("RLACK_CLICK: bad point {step}");
                    continue;
                };
                let which = if kind == "right" { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
                // Moving there first, a frame ahead, for the target to be hovered.
                inputs.push(vec![egui::Event::PointerMoved(pos)]);
                // Pressed and let go in frames of their own, as a hand does:
                // egui closes a popup opened by both in one.
                inputs.push(vec![button(pos, which, true)]);
                inputs.push(vec![button(pos, which, false)]);
            }
            "move" => inputs.extend(point(at).map(|pos| vec![egui::Event::PointerMoved(pos)])),
            "type" => inputs.push(vec![egui::Event::Text(at.to_owned())]),
            "key" => inputs.extend(parse_key(at).map(key_press)),
            "scroll" => inputs.push(vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, at.parse().unwrap_or_default()),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            }]),
            // Steps are half a second apart.
            "wait" => inputs.extend((0..2 * at.parse().unwrap_or(1)).map(|_| Vec::new())),
            _ => log::warn!("RLACK_CLICK: unknown step {step}"),
        }
    }
    let window = |at| windows.iter().rfind(|(from, _)| *from <= at).map(|(_, window)| *window).unwrap_or_default();
    inputs.into_iter().enumerate().map(|(at, events)| Input { window: window(at), events }).rev().collect()
}

fn key_press((modifiers, key): (egui::Modifiers, egui::Key)) -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }]
}

/// `alt+down` as egui's modifiers and key.
fn parse_key(text: &str) -> Option<(egui::Modifiers, egui::Key)> {
    let mut modifiers = egui::Modifiers::NONE;
    let mut key = None;
    for part in text.trim().split('+') {
        match part.to_lowercase().as_str() {
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            "ctrl" => modifiers |= egui::Modifiers::COMMAND,
            "up" => key = Some(egui::Key::ArrowUp),
            "down" => key = Some(egui::Key::ArrowDown),
            "left" => key = Some(egui::Key::ArrowLeft),
            "right" => key = Some(egui::Key::ArrowRight),
            _ => key = egui::Key::from_name(part),
        }
    }
    let parsed = key.map(|key| (modifiers, key));
    if parsed.is_none() {
        log::warn!("RLACK_KEYS: unknown key {text}");
    }
    parsed
}

/// Opens the view `RLACK_SHOW` names, as the interface would.
fn show(ws: &mut Workspace, view: &str, ctx: &egui::Context) {
    let (name, argument) = view.split_once(':').unwrap_or((view, ""));
    let channel = ws.current.clone().unwrap_or_default();
    match name {
        "browse" => ui::apply(ws, Action::Directory(DirectoryTab::Channels), ctx),
        "people" => ui::apply(ws, Action::Directory(DirectoryTab::People), ctx),
        "groups" => ui::apply(ws, Action::Directory(DirectoryTab::Groups), ctx),
        "create" => ws.view.modal = Some(Modal::CreateChannel(NewChannel::default())),
        "preferences" => {
            let section = match argument {
                "appearance" => PrefsSection::Appearance,
                "agents" => PrefsSection::Agents,
                _ => PrefsSection::Notifications,
            };
            ws.view.modal = Some(Modal::Preferences(Preferences { section, keywords: None }));
        }
        "new-message" => {
            ui::apply(ws, Action::NewMessage, ctx);
            if ws.users.contains_key(argument) {
                ws.view.new_message.recipients.push(argument.to_owned());
            } else {
                ws.view.new_message.query = argument.to_owned();
                ui::apply(ws, Action::SearchPeople(argument.to_owned()), ctx);
            }
        }
        "profile" => {
            let user = if argument.is_empty() { ws.self_id.clone() } else { argument.to_owned() };
            ui::apply(ws, Action::ShowProfile(user), ctx);
        }
        "status" => {
            let me = ws.self_id.clone();
            ui::apply(ws, Action::ShowProfile(me.clone()), ctx);
            let mut form = ui::profile::status_form(ws.user(&me));
            if !argument.is_empty() {
                argument.clone_into(&mut form.text);
            }
            ws.view.status = Some(form);
        }
        "search" => ui::apply(ws, Action::Search(argument.to_owned()), ctx),
        "threads" => ui::apply(ws, Action::ShowThreads, ctx),
        "drafts" => {
            ws.view.drafts_tab = match argument {
                "scheduled" => DraftsTab::Scheduled,
                "sent" => DraftsTab::Sent,
                _ => DraftsTab::Drafts,
            };
            ui::apply(ws, Action::ShowDrafts, ctx);
        }
        "details" | "members" => ui::apply(
            ws,
            Action::ChannelDetails {
                channel,
                members: name == "members",
            },
            ctx,
        ),
        "files" => {
            ws.view.sidebar = SidebarMode::Files;
            ws.view.file_search = argument.to_owned();
            ws.files.query.text = argument.to_owned();
            ws.open_files();
        }
        "notifications" => egui::Popup::open_id(ctx, ui::channel::notify_popup_id(&channel)),
        "jump-picker" => ws.view.jump_picker = Some((channel, jiff::civil::date(2026, 12, 1))),
        "jump" => match chrono::NaiveDate::parse_from_str(argument, "%Y-%m-%d") {
            Ok(day) => {
                ui::channel::jump_to(&mut ws.view, &channel, day);
            }
            Err(error) => log::warn!("RLACK_SHOW=jump:{argument}: {error}"),
        },
        "huddle" => {
            ws.join_huddle(&channel);
            ws.show_huddle_window(true);
            ctx.set_embed_viewports(true);
        }
        "me-menu" => egui::Popup::open_id(ctx, ui::rail::me_menu_id()),
        "saved" | "saved-clean-up" | "saved-more" => ui::apply(ws, Action::ShowSaved, ctx),
        "saved-clear-all" => {
            ui::apply(ws, Action::ShowSaved, ctx);
            ws.view.confirm_clear_saved = true;
        }
        "thread-options" => {
            if let Some((channel, ts)) = &ws.thread {
                egui::Popup::open_id(ctx, ui::thread::options_menu_id(channel, ts));
            }
        }
        "team-menu" => egui::Popup::open_id(ctx, ui::sidebar::team_menu_id()),
        "more" => {
            ws.view.hover = Some(argument.to_owned());
            egui::Popup::open_id(ctx, ui::message::more_menu_id("main", argument));
        }
        "forward" => {
            let (ts, query) = argument.split_once(':').unwrap_or((argument, ""));
            let what = ui::view::Forwarding::Message { channel, ts: ts.to_owned() };
            let mut form = ui::view::ForwardForm::new(what);
            query.clone_into(&mut form.query);
            ws.view.forward = Some(form);
        }
        "picker" => {
            ws.view.picker = Some((
                ui::view::PickerTarget::Composer { key: channel },
                egui::pos2(460.0, 360.0),
            ));
            ws.view.picker_query = argument.to_owned();
        }
        "activity" => {
            let tab = match argument {
                "dms" => ActivityTab::Dms,
                "mentions" => ActivityTab::Mentions,
                "threads" => ActivityTab::Threads,
                _ => ActivityTab::All,
            };
            ws.view.sidebar = SidebarMode::Activity;
            ws.load_activity(tab, false);
        }
        _ => log::warn!("RLACK_SHOW: unknown view {view}"),
    }
}
