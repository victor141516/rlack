//! The process shell: the signed-in workspaces, which one is on screen,
//! signing in and out, and the window's title.

use std::sync::mpsc;

use anyhow::Result;

use crate::auth::{self, Credentials};
use crate::images::RemoteImages;
use crate::theme;
use crate::ui::view::SidebarMode;
use crate::workspace::{Pane, Workspace};

pub enum AppAction {
    Switch(usize),
    AddWorkspace,
    SignOut(usize),
    SignOutTeam(String),
    Restart(usize),
    Sidebar(SidebarMode),
    /// An action on the active workspace, from the rail.
    Workspace(crate::ui::Action),
    /// The desktop's window frame (`true`) or rlack's top bar as the title
    /// bar, saved for the next launches.
    SystemTitleBar(bool),
    /// AI agents' access (the MCP server), on or off.
    Agents(bool),
    /// About the huddle of a workspace, by its place in the rail; the
    /// conversation, when it is one we aren't in.
    Huddle(usize, String, crate::ui::huddle::HuddleAction),
    /// The microphone and speaker for huddles, saved.
    HuddleDevices(crate::call::sound::Devices),
    /// A new token for agents; the old one stops working.
    NewAgentToken,
}

/// The sign-in screen's state.
#[derive(Default)]
pub struct Login {
    /// The workspace address the person typed.
    pub workspace: String,
    /// The workspace host opened in the browser, while waiting for it to
    /// hand the session back.
    pub waiting: Option<String>,
    /// A `slack://` link pasted by hand (when the browser can't open us).
    pub link: String,
    pub advanced: bool,
    pub url: String,
    pub token: String,
    pub cookie: String,
    pub error: Option<String>,
    pub exchanging: Option<mpsc::Receiver<Result<Credentials>>>,
    /// Being the `slack://` handler; dropping it puts the previous one back.
    handler: Option<crate::protocol::Handler>,
}

impl Login {
    pub fn busy(&self) -> bool {
        self.exchanging.is_some()
    }

    /// Whether this platform could claim `slack://` for the sign-in.
    pub fn handled(&self) -> bool {
        self.handler.is_some()
    }
}

pub struct App {
    pub workspaces: Vec<Workspace>,
    pub active: usize,
    pub images: RemoteImages,
    pub login: Option<Login>,
    runtime: tokio::runtime::Runtime,
    title: String,
    snapshot: Option<crate::snapshot::Snapshot>,
    /// Sign-in links from later launches started by the browser.
    links: Option<mpsc::Receiver<String>>,
    pub updates: crate::update::Updates,
    /// Desktop notifications; snapshots show none unless `RLACK_NOTIFY`.
    notifier: Option<crate::notifications::Notifier>,
    pub agents: crate::agent::Agents,
    pub huddle_window: crate::ui::huddle_window::Link,
    pub overlay: crate::ui::overlay::Link,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, link: Option<String>) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("rlack-io")
            .enable_all()
            .build()
            .expect("tokio runtime");
        let images = RemoteImages::new(runtime.handle().clone());
        theme::install(&cc.egui_ctx, &images);
        cc.egui_ctx.add_plugin(crate::ui::textmenu::TextMenus::default());
        let agents = crate::agent::Agents::new(runtime.handle().clone(), cc.egui_ctx.clone());
        let mut app = Self {
            workspaces: Vec::new(),
            active: 0,
            images,
            login: None,
            runtime,
            title: String::new(),
            snapshot: crate::snapshot::Snapshot::from_env(),
            // A screenshot run must not take sign-in links from the real app.
            links: (!crate::snapshot::enabled()).then(|| crate::protocol::listen(cc.egui_ctx.clone())).flatten(),
            updates: crate::update::Updates::new(),
            notifier: (!crate::snapshot::enabled() || std::env::var_os("RLACK_NOTIFY").is_some())
                .then(|| crate::notifications::Notifier::start(cc.egui_ctx.clone())),
            agents,
            huddle_window: Default::default(),
            overlay: Default::default(),
        };
        for creds in auth::load() {
            app.add(creds, &cc.egui_ctx);
        }
        if app.workspaces.is_empty() {
            app.login = Some(Login::default());
        }
        if let Some(link) = link {
            app.submit_link(link, &cc.egui_ctx);
        }
        app
    }

    fn add(&mut self, creds: Credentials, ctx: &egui::Context) -> usize {
        self.images
            .set_cookie(&creds.team_id, crate::slack::api::cookie_header(&creds));
        let workspace = Workspace::new(creds.clone(), ctx);
        match self
            .workspaces
            .iter()
            .position(|ws| !creds.team_id.is_empty() && ws.creds.team_id == creds.team_id)
        {
            Some(index) => {
                self.workspaces[index] = workspace;
                index
            }
            None => {
                self.workspaces.push(workspace);
                self.workspaces.len() - 1
            }
        }
    }

    /// Opens the workspace's sign-in page in the browser, with rlack
    /// standing by as the `slack://` handler for the handoff.
    pub fn start_browser_signin(&mut self) {
        let Some(login) = self.login.as_mut() else { return };
        let Some(host) = auth::workspace_host(&login.workspace) else {
            login.error = Some("Type your workspace's address, like acme.slack.com".into());
            return;
        };
        login.error = None;
        if login.handler.is_none() {
            login.handler = crate::protocol::Handler::register();
        }
        if let Err(error) = open::that_detached(auth::browser_signin_url(&host)) {
            login.error = Some(format!("Couldn't open the browser: {error}"));
            return;
        }
        login.waiting = Some(host);
    }

    pub fn cancel_browser_signin(&mut self) {
        if let Some(login) = self.login.as_mut() {
            login.waiting = None;
            login.handler = None;
            login.link.clear();
        }
    }

    /// Exchanges a `slack://…/magic-login/…` link for a session.
    pub fn submit_link(&mut self, link: String, ctx: &egui::Context) {
        let login = self.login.get_or_insert_with(Login::default);
        if login.busy() {
            return;
        }
        login.error = None;
        let (tx, rx) = mpsc::channel();
        login.exchanging = Some(rx);
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let result = auth::exchange_magic_link(&link).await;
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub fn sign_in_manually(&mut self, ctx: &egui::Context) {
        let Some(login) = self.login.as_mut() else { return };
        match auth::manual(&login.url, &login.token, &login.cookie) {
            Ok(creds) => {
                let index = self.add(creds, ctx);
                self.active = index;
                self.login = None;
            }
            Err(error) => login.error = Some(error.to_string()),
        }
    }

    fn poll_login(&mut self, ctx: &egui::Context) {
        let incoming: Vec<String> = self.links.as_ref().map(|links| links.try_iter().collect()).unwrap_or_default();
        for link in incoming {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.submit_link(link, ctx);
        }
        let Some(login) = self.login.as_mut() else { return };
        let Some(receiver) = &login.exchanging else { return };
        let Ok(result) = receiver.try_recv() else { return };
        login.exchanging = None;
        match result {
            Ok(creds) => {
                if let Err(error) = auth::upsert(std::slice::from_ref(&creds)) {
                    log::warn!("saving workspace: {error:#}");
                }
                let index = self.add(creds, ctx);
                self.active = index;
                // Dropping the sign-in state gives `slack://` back.
                self.login = None;
            }
            Err(error) => login.error = Some(format!("{error:#}")),
        }
    }

    pub fn apply(&mut self, actions: Vec<AppAction>, ctx: &egui::Context) {
        for action in actions {
            match action {
                AppAction::Switch(index) => {
                    if index < self.workspaces.len() {
                        self.active = index;
                    }
                }
                AppAction::AddWorkspace => self.login = Some(Login::default()),
                AppAction::SignOut(index) => self.sign_out(index),
                AppAction::SignOutTeam(team) => {
                    if let Some(index) = self.workspaces.iter().position(|ws| ws.creds.team_id == team) {
                        self.sign_out(index);
                    }
                }
                AppAction::Restart(index) => {
                    if let Some(ws) = self.workspaces.get(index) {
                        let creds = ws.creds.clone();
                        self.workspaces[index] = Workspace::new(creds, ctx);
                    }
                }
                AppAction::Workspace(action) => {
                    if let Some(ws) = self.workspaces.get_mut(self.active) {
                        crate::ui::apply(ws, action, ctx);
                    }
                }
                AppAction::SystemTitleBar(on) => {
                    fastframe_titlebar::set_enabled(!on);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(on));
                    let mut settings = crate::settings::load();
                    settings.system_title_bar = on;
                    if let Err(error) = crate::settings::save(&settings) {
                        log::error!("saving settings: {error:#}");
                    }
                }
                AppAction::Huddle(index, channel, action) => self.huddle(index, channel, action, ctx),
                AppAction::HuddleDevices(devices) => {
                    for ws in &self.workspaces {
                        ws.use_devices(&devices);
                    }
                    let mut settings = crate::settings::load();
                    settings.huddles = devices;
                    if let Err(error) = crate::settings::save(&settings) {
                        log::error!("saving settings: {error:#}");
                    }
                }
                AppAction::Agents(on) => self.agents.set_enabled(on),
                AppAction::NewAgentToken => self.agents.new_token(),
                AppAction::Sidebar(mode) => {
                    if let Some(ws) = self.workspaces.get_mut(self.active) {
                        ws.view.sidebar = mode;
                        if mode == SidebarMode::Activity {
                            ws.load_activity(ws.activity.tab, ws.activity.unread_only);
                        }
                        if mode == SidebarMode::Files {
                            ws.open_files();
                        } else if ws.pane == Pane::Files {
                            ws.pane = Pane::Conversation;
                        }
                    }
                }
            }
        }
    }

    fn huddle(&mut self, index: usize, channel: String, action: crate::ui::huddle::HuddleAction, ctx: &egui::Context) {
        use crate::ui::huddle::HuddleAction;
        let Some(ws) = self.workspaces.get_mut(index) else { return };
        match action {
            HuddleAction::Show => {
                if let Some(channel) = ws.in_huddle().map(str::to_owned) {
                    self.active = index;
                    crate::ui::apply(ws, crate::ui::Action::Open(channel), ctx);
                }
            }
            HuddleAction::Join => ws.join_huddle(&channel),
            HuddleAction::Mute(on) => ws.mute_huddle(on),
            HuddleAction::Camera(on) => ws.film_huddle(on),
            HuddleAction::Share(source) => ws.share_in_huddle(source),
            // Open, but behind others or minimized.
            HuddleAction::Window(true) if ws.huddle_window() => {
                let window = crate::call::window();
                ctx.send_viewport_cmd_to(window, egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd_to(window, egui::ViewportCommand::Focus);
            }
            HuddleAction::Window(open) => ws.show_huddle_window(open),
            HuddleAction::Leave => ws.leave_huddle(),
            HuddleAction::Dismiss => ws.dismiss_invite(),
        }
    }

    /// One huddle at a time: going into one takes you out of another
    /// workspace's.
    fn one_huddle(&mut self) {
        let Some(joining) = self.workspaces.iter().position(Workspace::joining_huddle) else { return };
        for (index, ws) in self.workspaces.iter_mut().enumerate() {
            if index != joining && ws.in_huddle().is_some() {
                ws.leave_huddle();
            }
        }
    }

    fn sign_out(&mut self, index: usize) {
        if index >= self.workspaces.len() {
            return;
        }
        let ws = self.workspaces.remove(index);
        if let Err(error) = auth::remove(&ws.creds.team_id) {
            log::warn!("removing workspace: {error:#}");
        }
        self.active = self.active.min(self.workspaces.len().saturating_sub(1));
        if self.workspaces.is_empty() {
            self.login = Some(Login::default());
        }
    }

    /// Shows the notifications the workspaces asked for, drawing the eye
    /// to the window too when it is in the background, and opens the
    /// conversation of one clicked.
    fn notify(&mut self, ctx: &egui::Context) {
        let Some(notifier) = &self.notifier else {
            for ws in &mut self.workspaces {
                ws.notices.clear();
            }
            return;
        };
        let mut shown = false;
        for ws in &mut self.workspaces {
            for notice in ws.notices.drain(..) {
                notifier.show(notice);
                shown = true;
            }
        }
        if shown && !ctx.input(|input| input.focused) {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }
        while let Some(target) = notifier.clicked() {
            let Some(index) = self.workspaces.iter().position(|ws| ws.team.id == target.team) else { continue };
            self.active = index;
            let ws = &mut self.workspaces[index];
            crate::ui::apply(ws, crate::ui::Action::Open(target.channel.clone()), ctx);
            if let Some(ts) = target.thread_ts {
                crate::ui::apply(ws, crate::ui::Action::OpenThread { channel: target.channel, ts }, ctx);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let title = match self.workspaces.get(self.active) {
            Some(ws) => {
                let mentions: u32 = ws.conversations.iter().map(|c| c.mentions).sum();
                let place = ws
                    .current
                    .as_deref()
                    .and_then(|id| ws.conversation(id))
                    .map(|c| if c.is_channel() { format!("#{}", c.name) } else { ws.title(c) })
                    .unwrap_or_default();
                let team = if ws.team.name.is_empty() { &ws.creds.team_name } else { &ws.team.name };
                let prefix = if mentions > 0 { format!("({mentions}) ") } else { String::new() };
                if place.is_empty() {
                    format!("{prefix}{team} - rlack")
                } else {
                    format!("{prefix}{place} - {team} - rlack")
                }
            }
            None => "rlack".to_owned(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(snapshot) = &mut self.snapshot {
            snapshot.input(raw);
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        for (index, ws) in self.workspaces.iter_mut().enumerate() {
            ws.foreground = index == self.active;
            ws.poll(ctx);
        }
        self.one_huddle();
        crate::agent::work(self, ctx);
        self.notify(ctx);
        self.poll_login(ctx);
        self.updates.poll(self.runtime.handle(), ctx);
    }

    /// Nothing, for the overlay on a shared screen to show what is under it;
    /// the others paint all of their window.
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        for ws in &mut self.workspaces {
            ws.end_huddle();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let theme = self.workspaces.get(self.active).map_or("", |ws| ws.theme.as_str());
        if theme::use_theme(theme) {
            ui.ctx().request_repaint();
        }
        crate::ui::show(self, ui);
        crate::ui::update::show(ui.ctx(), &mut self.updates);
        fastframe_titlebar::window_menu(frame, ui.ctx());
        fastframe_titlebar::align_traffic_lights(frame, ui.ctx(), crate::ui::TOP_BAR);
        crate::ui::thread_windows(self, &ui.ctx().clone());
        crate::ui::huddle_window::show(self, &ui.ctx().clone());
        crate::ui::overlay::show(self, &ui.ctx().clone());
        let focused = ui.input(|input| input.focused);
        let ctx = ui.ctx().clone();
        let save_drafts = self.snapshot.as_ref().is_none_or(|snapshot| snapshot.save_drafts);
        for (index, ws) in self.workspaces.iter_mut().enumerate() {
            ws.tick(focused && index == self.active);
            if save_drafts && let Some(wait) = ws.sync_drafts() {
                ctx.request_repaint_after(wait);
            }
        }
        self.update_title(&ctx);
        if let Some(mut snapshot) = self.snapshot.take() {
            snapshot.tick(self, &ctx);
            self.snapshot = Some(snapshot);
        }
    }
}
