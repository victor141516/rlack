//! The window: Slack's top bar, workspace rail, sidebar, channel and
//! thread panes. Views draw and push [`Action`]s; they are applied to the
//! workspace after the frame.

pub mod activity;
pub mod attachments;
pub mod browse;
pub mod channel;
pub mod clip;
pub mod composer;
pub mod controls;
pub mod details;
pub mod drafts;
pub mod filemenu;
pub mod files;
pub mod format;
pub mod forms;
pub mod forward;
pub mod huddle;
pub mod huddle_window;
pub mod login;
pub mod members;
pub mod message;
pub mod new_message;
pub mod overlay;
pub mod picker;
pub mod player;
pub mod posting;
pub mod preferences;
pub mod profile;
pub mod rail;
pub mod saved;
pub mod schedule;
pub mod search;
pub mod sections;
pub mod share;
pub mod shelf;
pub mod sidebar;
pub mod text;
pub mod textbox;
pub mod textmenu;
pub mod thread;
pub mod threads_view;
pub mod topbar;
pub mod update;
pub mod view;
pub mod widgets;

use egui::{Align, Align2, CornerRadius, Frame, Layout, Rect, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};

use crate::app::{App, AppAction};
use crate::blockkit::{self, Interaction};
use crate::theme;
use crate::workspace::{Pane, Status, Workspace};
use view::{Modal, NewChannel, PickerTarget, SidebarMode, ViewState};

pub const TOP_BAR: f32 = 40.0;
pub const RAIL: f32 = 70.0;

pub enum Action {
    Open(String),
    OpenDm(String),
    OpenThread { channel: String, ts: String },
    CloseThread,
    /// Opens a thread in a window of its own, or brings that window forward.
    OpenThreadWindow { channel: String, ts: String },
    LoadOlder(String),
    /// Fetches a conversation ahead: the pointer rests on it.
    Prefetch(String),
    Send {
        channel: String,
        thread_ts: Option<String>,
        text: String,
        broadcast: bool,
        mentions: Vec<(String, String)>,
    },
    Resend { channel: String, ts: String },
    React { channel: String, ts: String, name: String },
    Edit { channel: String, ts: String, text: String, mentions: Vec<(String, String)> },
    Delete { channel: String, ts: String },
    OpenUrl(String),
    /// Starts one of a channel's own workflows, by its link.
    StartWorkflow { channel: String, url: String },
    /// Goes into a conversation's huddle, starting one if there is none.
    JoinHuddle(String),
    LeaveHuddle,
    Typing { channel: String, thread_ts: Option<String> },
    Picker(PickerTarget, egui::Pos2),
    /// Opens the conversation with these people.
    MessagePeople(Vec<String>),
    NewMessage,
    /// Opens a person's profile in the right-hand panel.
    ShowProfile(String),
    /// The history arrows, and going to a recent place.
    HistoryBack,
    HistoryForward,
    GoTo(crate::workspace::Place),
    /// Opens the Set a status dialog.
    EditStatus,
    SetAway(bool),
    /// Pauses notifications for some minutes, or resumes them.
    Snooze(Option<u32>),
    /// Sets your status: text, `:emoji:`, and when Slack clears it (Unix
    /// seconds, 0 for never); all empty clears it.
    SetStatus { text: String, emoji: String, expiration: i64 },
    /// Shows the Directories page on a tab.
    Directory(view::DirectoryTab),
    /// Lists the Directories page's channels for a search, filter and sort.
    BrowseChannels(crate::backend::ChannelQuery),
    MoreChannels,
    Membership { channel: String, join: bool },
    /// Moves a conversation to one of your sidebar sections, or out of
    /// them.
    MoveToSection { channel: String, section: Option<String> },
    SaveSection(Box<view::SectionForm>),
    /// Puts a sidebar section right above another.
    RaiseSection { id: String, above: String },
    DeleteSection(String),
    MarkRead(Vec<String>),
    MarkAllRead,
    /// Closes a DM.
    CloseDm(String),
    /// Opens the Add people dialog for a channel.
    AddPeople(String),
    Invite { channel: String, users: Vec<String> },
    Kick { channel: String, user: String },
    /// Archives a channel for everyone, or opens it again.
    Archive { channel: String, on: bool },
    Star(String),
    /// An emoji picked: it joins the picker's Frequently Used.
    EmojiUsed(String),
    SetSkinTone(Option<u8>),
    SetChannelInfo { channel: String, field: crate::backend::ChannelField, value: String },
    CreateChannel(NewChannel),
    SearchPeople(String),
    Search(String),
    /// Starts a search limited to this conversation, in the search box.
    SearchIn(String),
    MoreResults,
    /// A search result: its channel, and its thread when it is a reply.
    OpenResult { channel: String, ts: String, thread_ts: Option<String> },
    /// Shows a tab of the Activity feed, only its unread entries if asked.
    ActivityFilter { tab: crate::model::ActivityTab, unread_only: bool },
    /// Opens the Activity entry with this key where it happened.
    OpenActivity(String),
    ChannelDetails { channel: String, members: bool },
    SetNotify { channel: String, notify: crate::model::Notify },
    /// Opens Preferences.
    ShowPreferences,
    /// One of Preferences' Notifications choices for every conversation.
    SetGlobalNotify { name: &'static str, value: String },
    /// "Mute all messaging sounds from Slack".
    SetMuteSounds(bool),
    /// The workspace's theme, by its preset's id.
    SetTheme(&'static str),
    /// Mutes a conversation (`true`) or unmutes it.
    Mute { channel: String, on: bool },
    Files(attachments::FileAction),
    ListFiles(crate::backend::FileQuery),
    MoreFiles,
    ShowThreads,
    ShowDrafts,
    /// Drafts & sent, on its Scheduled tab.
    ShowScheduled,
    /// Schedules what a composer holds for `at` (Unix seconds).
    Schedule { channel: String, thread_ts: Option<String>, at: i64 },
    /// Another time for a scheduled message; sending it now; and taking it
    /// back to its composer.
    Reschedule { id: String, at: i64 },
    SendScheduled(String),
    Unschedule { id: String, channel: String, thread_ts: Option<String> },
    /// Shows the Home tab of an app's DM.
    ShowHome(String),
    /// Pins a message for everyone in its conversation, or un-pins it.
    Pin { channel: String, ts: String, on: bool },
    SaveBookmark(Box<view::BookmarkForm>),
    RemoveBookmark { channel: String, id: String },
    ShowSaved,
    /// Opens a saved message beside the Saved list (Slack's split view).
    OpenSaved { channel: String, ts: String },
    /// Goes to a saved message in its conversation (or thread).
    OpenSavedInHome { channel: String, ts: String },
    /// Takes a message out of your Saved list, saying so.
    ClearSaved { channel: String, ts: String },
    /// Empties the Saved view, once confirmed.
    ClearAllSaved,
    /// Closes the conversation beside the Saved list.
    CloseSplit,
    /// Opens the conversation (and thread) of a draft; a Slack draft
    /// comes as its id, to move into that composer.
    OpenDraft { channel: String, thread_ts: Option<String>, saved: Option<String> },
    /// Deletes a Slack draft or scheduled message by id.
    DeleteDraft(String),
    /// Adds a message to your Saved list (`true`) or takes it out.
    Save { channel: String, ts: String, on: bool },
    /// Saves a message with a reminder at `due` (Unix seconds).
    Remind { channel: String, ts: String, due: i64 },
    MarkUnread { channel: String, ts: String },
    /// Turns notifications for a thread's replies on or off.
    SubscribeThread { channel: String, thread_ts: String, on: bool },
    Forward { what: view::Forwarding, to: crate::backend::Recipient, text: String },
    /// An app's button or menu was used, and maybe confirmed.
    Use(Box<Interaction>),
    Confirmed(Box<Interaction>),
    /// Asks an app for its menu's options for the text typed in it.
    Suggest(Box<Interaction>),
    /// Runs what was typed as a slash command.
    RunCommand {
        channel: String,
        thread_ts: Option<String>,
        text: String,
        mentions: Vec<(String, String)>,
    },
    /// Runs an app's shortcut, on a message (its channel and `ts`) or not.
    RunShortcut(Box<crate::model::Shortcut>, Option<(String, String)>),
    /// Takes a message only you see off the conversation.
    Dismiss { channel: String, ts: String },
    /// Sends the form with this id.
    SubmitForm(String),
    /// Closes the form on top, or all of them.
    CloseForm { all: bool },
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let full = ui.max_rect();
    theme::gradient(ui.painter(), full, theme::chrome().window_top, theme::chrome().window_bottom);
    let top = Rect::from_min_size(full.min, vec2(full.width(), TOP_BAR));
    // The top bar moves the window, as its title bar; before its own
    // controls, which keep their clicks.
    fastframe_titlebar::drag(ui, top);
    if app.login.is_some() || app.workspaces.is_empty() {
        login::show(app, ui);
        window_controls(ui);
        return;
    }
    let rail_rect = Rect::from_min_max(pos2(full.left(), top.bottom()), pos2(full.left() + RAIL, full.bottom()));
    let container = Rect::from_min_max(
        pos2(rail_rect.right(), top.bottom()),
        pos2(full.right() - 4.0, full.bottom() - 4.0),
    );

    let mut app_actions = Vec::new();
    rail::show(ui, app, rail_rect, &mut app_actions);

    let cards = huddle::Card::all(app);
    let active = app.active;
    let ws = &mut app.workspaces[active];
    let mut view = std::mem::take(&mut ws.view);
    let before = view.overlays();
    let mut actions = Vec::new();
    // Clear of the window's buttons at either end, the search box still
    // centred in the window.
    let room = fastframe_titlebar::footprint(ui.ctx(), TOP_BAR);
    let bar = top.shrink2(vec2(room.left.max(room.right), 0.0));
    topbar::show(ui, ws, &mut view, bar, &mut actions);

    ui.painter()
        .rect_filled(container, CornerRadius::same(8), theme::MAIN_BG);
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(container)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(container);
    match ws.status.clone() {
        Status::Booting => loading(&mut child, ws),
        Status::Failed { error, auth } => failed(&mut child, ws, active, &error, auth, &mut app_actions),
        Status::Ready => workspace(&mut child, ws, &mut view, &cards, &mut actions, &mut app_actions),
    }
    ui.painter().rect_stroke(
        container,
        CornerRadius::same(8),
        Stroke::new(1.0, theme::chrome().container_border),
        StrokeKind::Inside,
    );

    view.claim_overlays(before, None);
    overlays(ui, ws, &mut view, &mut actions, None);
    preferences::show(ui.ctx(), ws, &app.agents, &mut view, &mut actions, &mut app_actions);
    toast(ui, ws);
    window_controls(ui);

    ws.view = view;
    let ctx = ui.ctx().clone();
    for action in actions {
        own_forms(ws, &action, None);
        apply(ws, action, &ctx);
    }
    app.apply(app_actions, &ctx);
    if let Some(ws) = app.workspaces.get_mut(app.active) {
        ws.track_place();
    }
}

/// The form an app opens for an element shows over the window it is in.
fn own_forms(ws: &mut Workspace, action: &Action, window: Option<&(String, String)>) {
    if matches!(action, Action::Use(_) | Action::RunCommand { .. } | Action::RunShortcut(..)) {
        ws.view.overlay_owner = window.cloned();
    }
}

/// The window's minimize, maximize and close buttons in the top bar, and
/// its resizable edges, while rlack draws the title bar (Windows and
/// Linux).
fn window_controls(ui: &mut Ui) {
    let style = fastframe_titlebar::Style {
        icon: theme::TEXT,
        button: theme::chrome().search_bg,
        header_height: TOP_BAR,
    };
    fastframe_titlebar::controls(ui, &style, &fastframe_titlebar::Labels::default());
    fastframe_titlebar::resize(ui);
}

/// The dialogs and popovers drawn over a window: the shared ones (emoji
/// picker, delete confirmation, forwarding, profile card and status, file
/// viewer and dialogs) over the window that opened them, `window` naming a
/// thread window or `None` for the main one; and the main window's own.
fn overlays(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    actions: &mut Vec<Action>,
    window: Option<&(String, String)>,
) {
    if view.overlay_owner.as_ref() == window {
        if let Some((target, name)) = picker::show(ui.ctx(), ws, view, actions) {
            actions.push(Action::EmojiUsed(name.clone()));
            match target {
                PickerTarget::Reaction { channel, ts } => actions.push(Action::React { channel, ts, name }),
                PickerTarget::Composer { key } => {
                    let emoji = crate::richtext::emoji_by_name(&name, None).unwrap_or_else(|| format!(":{name}:"));
                    composer::insert(ui.ctx(), view, &key, &emoji);
                }
                PickerTarget::Status => {
                    if let Some(form) = &mut view.status {
                        form.emoji = format!(":{name}:");
                    }
                }
                PickerTarget::Section => {
                    if let Some(Modal::Section(form)) = &mut view.modal {
                        form.emoji = format!(":{name}:");
                    }
                }
            }
        }
        confirm_delete(ui, view, actions);
        forward::show(ui.ctx(), ws, view, actions);
        schedule::show(ui.ctx(), ws, view, actions);
        profile::show(ui.ctx(), ws, view, actions);
        forms::show(ui.ctx(), ws, view, actions);
        filemenu::dialogs(ui.ctx(), ws, view, actions);
        attachments::viewer(ui.ctx(), ws, view, actions);
    }
    player::leave(ui.ctx(), ws, actions);
    if window.is_none() {
        browse::show(ui.ctx(), ws, view, actions);
        details::show(ui.ctx(), ws, view, actions);
        shelf::show(ui.ctx(), view, actions);
        members::show(ui.ctx(), ws, view, actions);
        sections::show(ui.ctx(), ws, view, actions);
        saved::confirm_clear_all(ui.ctx(), view, actions);
    }
}

/// Whether the window `ui` fills, not the main one, is being closed: by its
/// button, or with ⌘W (Ctrl+W on Windows and Linux). Call it before the
/// window is drawn: a text box would delete a word with Ctrl+W.
fn closing(ui: &Ui) -> bool {
    let pressed = ui.input_mut(|input| {
        let before = input.events.len();
        // Exactly those: AltGr+W is Ctrl+Alt+W, and writes on some keyboards.
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key { key: egui::Key::W, pressed: true, modifiers, .. } if modifiers.command_only()
            )
        });
        input.events.len() < before
    });
    pressed || ui.input(|input| input.viewport().close_requested())
}

/// The threads open in windows of their own, each drawn in its native
/// window every frame; closing a window forgets it.
pub fn thread_windows(app: &mut App, ctx: &egui::Context) {
    for ws in &mut app.workspaces {
        for key in ws.thread_windows.clone() {
            let (channel, ts) = &key;
            let place = match ws.conversation(channel) {
                Some(c) if c.is_channel() => format!("#{}", c.name),
                Some(c) => ws.title(c),
                None => channel.clone(),
            };
            let builder = egui::ViewportBuilder::default()
                .with_active(!crate::snapshot::enabled())
                .with_title(format!("Thread in {place} - rlack"))
                .with_app_id("rlack")
                .with_icon(theme::app_icon())
                .with_inner_size([520.0, 760.0])
                .with_min_inner_size([360.0, 420.0]);
            let mut actions = Vec::new();
            let closed = ctx.show_viewport_immediate(thread::window_id(ws, channel, ts), builder, |ui, _| {
                let closed = closing(ui);
                let mut view = std::mem::take(&mut ws.view);
                let before = view.overlays();
                let full = ui.max_rect();
                ui.painter().rect_filled(full, 0.0, theme::MAIN_BG);
                let mut child = ui.new_child(UiBuilder::new().max_rect(full).layout(Layout::top_down(Align::Min)));
                thread::show(&mut child, ws, &mut view, channel, ts, true, &mut actions);
                view.claim_overlays(before, Some(&key));
                overlays(ui, ws, &mut view, &mut actions, Some(&key));
                ws.view = view;
                closed
            });
            for action in actions {
                own_forms(ws, &action, Some(&key));
                apply(ws, action, ctx);
            }
            if closed {
                ws.close_thread_window(channel, ts);
            }
        }
    }
}

/// Shows `place` again, with the sidebar it belongs to.
fn go(ws: &mut Workspace, place: crate::workspace::Place, ctx: &egui::Context) {
    use crate::workspace::Place;
    if place != Place::Files && matches!(ws.view.sidebar, SidebarMode::Files | SidebarMode::Activity) {
        ws.view.sidebar = SidebarMode::Home;
    }
    match place {
        Place::Conversation(channel) => apply(ws, Action::Open(channel), ctx),
        Place::Threads => ws.show_threads(),
        Place::Drafts => ws.show_drafts(),
        Place::Saved => ws.show_saved(),
        Place::Files => {
            ws.view.sidebar = SidebarMode::Files;
            ws.open_files();
        }
        Place::Search => ws.pane = Pane::Search,
        Place::Directory(tab) => ws.show_directory(tab),
    }
}

fn workspace(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    cards: &[huddle::Card],
    actions: &mut Vec<Action>,
    app_actions: &mut Vec<AppAction>,
) {
    if view.sidebar == view::SidebarMode::Activity {
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(theme::MAIN_BG).corner_radius(CornerRadius::same(8)))
            .show(ui, |ui| {
                huddle::show(ui, cards, app_actions);
                activity::show(ui, ws, view, actions);
            });
        return;
    }
    egui::Panel::left("sidebar")
        .resizable(true)
        .default_size(300.0)
        .size_range(220.0..=520.0)
        .frame(Frame::NONE.fill(theme::chrome().sidebar).corner_radius(CornerRadius {
            nw: 8,
            sw: 8,
            ne: 0,
            se: 0,
        }))
        .show(ui, |ui| {
            huddle::show(ui, cards, app_actions);
            match view.sidebar {
                view::SidebarMode::Files => files::sidebar(ui, ws, view, actions),
                _ => sidebar::show(ui, ws, view, actions, app_actions),
            }
        });
    if let Some(user) = view.profile.clone() {
        side_panel(ui, |ui| profile::panel(ui, ws, view, &user, actions));
    } else if let Some((channel, ts)) = ws.thread.clone() {
        side_panel(ui, |ui| thread::show(ui, ws, view, &channel, &ts, false, actions));
    } else if ws.pane == Pane::Saved
        && let Some(channel) = ws.split.clone()
    {
        side_panel(ui, |ui| channel::conversation(ui, ws, view, &channel, true, actions));
    }
    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(theme::MAIN_BG))
        .show(ui, |ui| match ws.pane {
            Pane::Conversation => channel::show(ui, ws, view, actions),
            Pane::NewMessage => new_message::show(ui, ws, view, actions),
            Pane::Search => search::show(ui, ws, view, actions),
            Pane::Files => files::show(ui, ws, view, actions),
            Pane::Threads => threads_view::show(ui, ws, view, actions),
            Pane::Drafts => drafts::show(ui, ws, view, actions),
            Pane::Saved => saved::show(ui, ws, view, actions),
            Pane::Directory => browse::page(ui, ws, view, actions),
        });
}

/// The resizable pane on the right: a thread or a profile, one at a time.
fn side_panel(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    egui::Panel::right("side-panel")
        .resizable(true)
        .default_size(440.0)
        .size_range(320.0..=760.0)
        .frame(Frame::NONE.fill(theme::MAIN_BG).corner_radius(CornerRadius {
            nw: 0,
            sw: 0,
            ne: 8,
            se: 8,
        }))
        .show(ui, contents);
}

fn loading(ui: &mut Ui, ws: &Workspace) {
    let rect = ui.max_rect();
    ui.painter().text(
        rect.center() - vec2(0.0, 12.0),
        Align2::CENTER_CENTER,
        format!("Loading {}…", if ws.team.name.is_empty() { &ws.creds.domain } else { &ws.team.name }),
        theme::black(20.0),
        theme::TEXT_STRONG,
    );
    let spinner = Rect::from_center_size(rect.center() + vec2(0.0, 24.0), vec2(24.0, 24.0));
    ui.put(spinner, egui::Spinner::new().size(24.0).color(theme::MUTED));
}

fn failed(ui: &mut Ui, ws: &Workspace, index: usize, error: &str, auth: bool, app_actions: &mut Vec<AppAction>) {
    let rect = ui.max_rect();
    let card = Rect::from_center_size(rect.center(), vec2(460.0, 220.0));
    ui.scope_builder(UiBuilder::new().max_rect(card), |ui| {
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(if auth {
                    "Your session has expired"
                } else {
                    "Couldn't connect to Slack"
                })
                .font(theme::black(22.0))
                .color(theme::TEXT_STRONG),
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(if auth {
                    format!("Sign in to {} again to keep using it here.", ws.creds.team_name)
                } else {
                    error.to_owned()
                })
                .font(theme::regular(15.0))
                .color(theme::MUTED),
            );
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 300.0).max(0.0) / 2.0);
                if auth {
                    if widgets::primary_button(ui, "Sign in again", theme::SEND, true).clicked() {
                        app_actions.push(AppAction::AddWorkspace);
                    }
                } else if widgets::primary_button(ui, "Try again", theme::SEND, true).clicked() {
                    app_actions.push(AppAction::Restart(index));
                }
                if widgets::outline_button(ui, "Sign out").clicked() {
                    app_actions.push(AppAction::SignOut(index));
                }
            });
        });
    });
}

fn confirm_delete(ui: &mut Ui, view: &mut ViewState, actions: &mut Vec<Action>) {
    let Some((channel, ts)) = view.confirm_delete.clone() else { return };
    let modal = egui::Modal::new(egui::Id::unique("confirm-delete"))
        .frame(
            Frame::new()
                .fill(theme::POPUP_BG)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                .inner_margin(egui::Margin::same(24)),
        )
        .show(ui.ctx(), |ui| {
            ui.set_width(440.0);
            ui.label(egui::RichText::new("Delete message").font(theme::black(22.0)).color(theme::TEXT_STRONG));
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new("Are you sure you want to delete this message? This cannot be undone.")
                    .font(theme::regular(15.0))
                    .color(theme::TEXT),
            );
            ui.add_space(24.0);
            let mut result = None;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::primary_button(ui, "Delete", theme::DANGER, true).clicked() {
                    result = Some(true);
                }
                if widgets::outline_button(ui, "Cancel").clicked() {
                    result = Some(false);
                }
            });
            result
        });
    match modal.inner {
        Some(true) => {
            actions.push(Action::Delete { channel, ts });
            view.confirm_delete = None;
        }
        Some(false) => view.confirm_delete = None,
        None if modal.should_close() => view.confirm_delete = None,
        None => {}
    }
}

fn toast(ui: &mut Ui, ws: &mut Workspace) {
    let now = ui.input(|i| i.time);
    let Some((text, until)) = ws.toast.clone() else { return };
    if now > until {
        ws.toast = None;
        return;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(until - now));
    let screen = ui.ctx().content_rect();
    let galley = ui
        .painter()
        .layout(text, theme::regular(14.0), theme::TEXT_STRONG, 520.0);
    let size = galley.size() + vec2(32.0, 20.0);
    let rect = Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 60.0), size);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("toast")));
    painter.rect(
        rect,
        CornerRadius::same(8),
        theme::POPUP_BG,
        Stroke::new(1.0, theme::BORDER_SOFT),
        StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(16.0, 10.0), galley, theme::TEXT_STRONG);
}

pub fn apply(ws: &mut Workspace, action: Action, ctx: &egui::Context) {
    match action {
        Action::Open(channel) => {
            ws.view.tab = None;
            // A conversation goes with the channel list, as in Slack.
            if ws.view.sidebar == view::SidebarMode::Files {
                ws.view.sidebar = view::SidebarMode::Home;
            }
            if let Some(conversation) = ws.conversation(&channel)
                && conversation.has_unreads
            {
                ws.view
                    .unread_from
                    .insert(channel.clone(), conversation.last_read.clone());
            } else {
                ws.view.unread_from.remove(&channel);
            }
            if ws.conversation(&channel).is_some() {
                ws.open(&channel);
                ws.view.focus = Some(channel);
            } else {
                ws.backend.send(crate::backend::Command::FetchConversation(channel.clone()));
                ws.open(&channel);
            }
        }
        Action::OpenDm(user) => ws.message_people(&[user]),
        Action::MessagePeople(users) => ws.message_people(&users),
        Action::NewMessage => {
            ws.pane = Pane::NewMessage;
            ws.view.new_message = view::NewMessage::default();
            ws.view.drafts.remove(crate::workspace::NEW_MESSAGE);
            ws.staged.remove(crate::workspace::NEW_MESSAGE);
        }
        Action::EditStatus => ws.view.status = Some(profile::status_form(ws.users.get(&ws.self_id))),
        Action::SetAway(away) => ws.backend.send(crate::backend::Command::SetAway(away)),
        Action::Snooze(minutes) => ws.backend.send(crate::backend::Command::Snooze(minutes)),
        Action::ShowProfile(user) => {
            ws.refresh_profile(&user);
            // The profile takes the right-hand slot from a thread.
            ws.thread = None;
            ws.view.hover_card = None;
            ws.view.profile = Some(user);
        }
        Action::SetStatus { text, emoji, expiration } => ws.set_status(&text, &emoji, expiration),
        Action::Directory(tab) => ws.show_directory(tab),
        Action::BrowseChannels(query) => ws.browse_channels(query),
        Action::MoreChannels => ws.more_channels(),
        Action::Membership { channel, join } => ws.set_membership(&channel, join),
        Action::MoveToSection { channel, section } => ws.move_to_section(&channel, section),
        Action::SaveSection(form) => ws.save_section(form.id, &form.name, &form.emoji, form.channel),
        Action::RaiseSection { id, above } => ws.raise_section(id, above),
        Action::DeleteSection(id) => ws.delete_section(id),
        Action::MarkRead(channels) => ws.mark_all_read(&channels),
        Action::MarkAllRead => ws.mark_everything_read(ctx),
        Action::CloseDm(channel) => ws.backend.send(crate::backend::Command::Close(channel)),
        Action::AddPeople(channel) => {
            ws.view.modal = Some(Modal::AddPeople(view::AddPeople { channel, ..Default::default() }));
        }
        Action::Invite { channel, users } => ws.backend.send(crate::backend::Command::Invite { channel, users }),
        Action::Kick { channel, user } => ws.backend.send(crate::backend::Command::Kick { channel, user }),
        Action::Archive { channel, on } => ws.backend.send(crate::backend::Command::Archive { channel, on }),
        Action::Star(channel) => ws.toggle_star(&channel),
        Action::EmojiUsed(name) => {
            let base = name.split_once("::skin-tone-").map_or(name.as_str(), |(base, _)| base);
            ws.emoji_prefs.used(base);
        }
        Action::SetSkinTone(tone) => ws.set_skin_tone(tone),
        Action::ShowPreferences => {
            ws.view.modal = Some(view::Modal::Preferences(view::Preferences::default()));
        }
        Action::SetGlobalNotify { name, value } => ws.set_global_notify(name, value),
        Action::SetMuteSounds(mute) => ws.set_mute_sounds(mute),
        Action::SetTheme(id) => ws.set_theme(id),
        Action::SetChannelInfo { channel, field, value } => {
            ws.backend.send(crate::backend::Command::SetChannelInfo { channel, field, value });
        }
        Action::CreateChannel(form) => ws.create_channel(&form.name, form.private, &form.description),
        Action::SearchPeople(query) => ws.search_people(&query),
        Action::Search(query) => ws.search_messages(&query),
        Action::SearchIn(channel) => {
            let modifier = match ws.conversation(&channel) {
                Some(conversation) if conversation.is_channel() => format!("in:#{} ", conversation.name),
                Some(conversation) => match conversation.im_user() {
                    Some(user) => format!("in:<@{user}> "),
                    None => format!("in:{} ", ws.title(conversation)),
                },
                None => String::new(),
            };
            topbar::prefill(ctx, &mut ws.view, modifier);
        }
        Action::SetNotify { channel, notify } => ws.set_notify(&channel, notify),
        Action::Mute { channel, on } => ws.set_muted(&channel, on),
        Action::JoinHuddle(channel) => ws.join_huddle(&channel),
        Action::LeaveHuddle => ws.leave_huddle(),
        Action::MoreResults => ws.more_results(),
        Action::ListFiles(query) => ws.list_files(query),
        Action::MoreFiles => ws.more_files(),
        Action::OpenResult { channel, ts, thread_ts } => {
            apply(ws, Action::Open(channel.clone()), ctx);
            match thread_ts.filter(|thread| *thread != ts) {
                Some(thread_ts) => ws.open_thread(&channel, &thread_ts),
                // The conversation goes to the message.
                None => {
                    ws.view.jump.insert(channel, crate::model::ts_seconds(&ts));
                }
            }
        }
        Action::ActivityFilter { tab, unread_only } => ws.load_activity(tab, unread_only),
        Action::OpenActivity(key) => {
            if let Some((channel, ts, thread_ts)) = ws.open_activity(&key) {
                ws.view.sidebar = view::SidebarMode::Home;
                apply(ws, Action::OpenResult { channel, ts, thread_ts }, ctx);
            }
        }
        Action::ChannelDetails { channel, members } => {
            // A DM's details show the person's email from their full profile.
            match ws.conversation(&channel).and_then(|c| c.im_user()) {
                Some(user) => ws.refresh_profile(user),
                None => ws.refresh_members(&channel),
            }
            ws.view.modal = Some(Modal::ChannelDetails {
                channel,
                members,
                editing: None,
            });
        }
        Action::OpenThread { channel, ts } => {
            // A thread in a window of its own is shown there, not twice.
            if ws.thread_windows.iter().any(|(c, t)| *c == channel && *t == ts) {
                ctx.send_viewport_cmd_to(thread::window_id(ws, &channel, &ts), egui::ViewportCommand::Focus);
            } else {
                ws.open_thread(&channel, &ts);
            }
        }
        Action::CloseThread => ws.thread = None,
        Action::OpenThreadWindow { channel, ts } => {
            // Already open: bring it forward.
            if !ws.open_thread_window(&channel, &ts) {
                ctx.send_viewport_cmd_to(thread::window_id(ws, &channel, &ts), egui::ViewportCommand::Focus);
            }
        }
        Action::LoadOlder(channel) => ws.load_older(&channel),
        Action::Prefetch(channel) => ws.prefetch(&channel),
        Action::Send { channel, text, mentions, .. } if channel == crate::workspace::NEW_MESSAGE => {
            ws.send_new_message(&text, &mentions, ctx);
        }
        Action::Send {
            channel,
            thread_ts,
            text,
            broadcast,
            mentions,
        } => ws.submit(&channel, thread_ts, &text, broadcast, &mentions),
        Action::Resend { channel, ts } => ws.resend(&channel, &ts),
        Action::React { channel, ts, name } => ws.toggle_reaction(&channel, &ts, &name),
        Action::Edit { channel, ts, text, mentions } => ws.edit(&channel, &ts, &text, &mentions),
        Action::Delete { channel, ts } => ws.delete(&channel, &ts),
        Action::OpenUrl(url) if url.starts_with("slack-action://") => {
            if let Some((bot, payload)) = url["slack-action://".len()..].split_once('/') {
                ws.backend.send(crate::backend::Command::BotAction { bot: bot.to_owned(), payload: payload.to_owned() });
            }
        }
        Action::OpenUrl(url) if blockkit::is_workflow_link(&url) => {
            ws.start_workflow(&url, url.clone(), blockkit::Start::Link);
        }
        Action::StartWorkflow { channel, url } => {
            ws.start_workflow(&url, url.clone(), blockkit::Start::Channel(&channel));
        }
        Action::OpenUrl(url) => {
            if let Some((channel, ts, thread_ts)) = ws.own_link(&url) {
                let place = match ts {
                    Some(ts) => Action::OpenResult { channel, ts, thread_ts },
                    None => Action::Open(channel),
                };
                apply(ws, place, ctx);
            } else if let Err(error) = open::that_detached(&url) {
                log::warn!("opening {url}: {error}");
            }
        }
        Action::Typing { channel, thread_ts } => ws.typing(&channel, thread_ts),
        Action::Files(action) => attachments::apply(ws, action, ctx),
        Action::ShowThreads => ws.show_threads(),
        Action::ShowDrafts => ws.show_drafts(),
        Action::ShowScheduled => {
            ws.view.drafts_tab = view::DraftsTab::Scheduled;
            ws.show_drafts();
        }
        Action::Schedule { channel, thread_ts, at } => ws.schedule(&channel, thread_ts.as_deref(), at),
        Action::Reschedule { id, at } => ws.reschedule(&id, at),
        Action::SendScheduled(id) => ws.send_scheduled(&id),
        Action::ShowHome(channel) => ws.show_home(&channel),
        Action::Pin { channel, ts, on } => ws.pin(&channel, &ts, on),
        Action::SaveBookmark(form) => {
            let view::BookmarkForm { channel, id, link, title, emoji } = *form;
            ws.backend.send(crate::backend::Command::SaveBookmark { channel, id, title, link, emoji });
        }
        Action::RemoveBookmark { channel, id } => {
            ws.backend.send(crate::backend::Command::RemoveBookmark { channel, id });
        }
        Action::Unschedule { id, channel, thread_ts } => {
            ws.unschedule(&id, ctx);
            apply(ws, Action::OpenDraft { channel, thread_ts, saved: None }, ctx);
        }
        Action::ShowSaved => ws.show_saved(),
        Action::OpenSaved { channel, ts } => ws.open_saved(&channel, &ts),
        Action::OpenSavedInHome { channel, ts } => {
            let thread_ts = ws.saved_thread(&channel, &ts);
            apply(ws, Action::OpenResult { channel, ts, thread_ts }, ctx);
        }
        Action::ClearSaved { channel, ts } => {
            ws.set_saved(&channel, &ts, false);
            ws.toast("Saved item cleared".to_owned(), ctx);
        }
        Action::ClearAllSaved => {
            let items: Vec<(String, String)> = ws
                .saved_items()
                .into_iter()
                .map(|item| (item.channel.clone(), item.ts.clone()))
                .collect();
            for (channel, ts) in items {
                ws.set_saved(&channel, &ts, false);
            }
        }
        Action::CloseSplit => {
            ws.split = None;
            ws.saved_open = None;
        }
        Action::HistoryBack => {
            if let Some(place) = ws.go_back() {
                go(ws, place, ctx);
            }
        }
        Action::HistoryForward => {
            if let Some(place) = ws.go_forward() {
                go(ws, place, ctx);
            }
        }
        Action::GoTo(place) => go(ws, place, ctx),
        Action::OpenDraft { channel, thread_ts, saved } => {
            apply(ws, Action::Open(channel.clone()), ctx);
            ws.open_draft(&channel, thread_ts.as_deref(), saved);
        }
        Action::DeleteDraft(id) => ws.delete_draft(&id),
        Action::Save { channel, ts, on } => ws.set_saved(&channel, &ts, on),
        Action::Remind { channel, ts, due } => ws.remind(&channel, &ts, due),
        Action::MarkUnread { channel, ts } => ws.mark_unread(&channel, &ts),
        Action::SubscribeThread { channel, thread_ts, on } => ws.set_thread_subscription(&channel, &thread_ts, on),
        Action::Forward { what, to, text } => ws.forward(what, to, &text),
        Action::Use(interaction) => ws.interact(*interaction, ctx),
        Action::Confirmed(interaction) => ws.act(&interaction, ctx),
        Action::Suggest(interaction) => ws.suggest(&interaction),
        Action::RunCommand { channel, thread_ts, text, mentions } => {
            ws.run_command(&channel, thread_ts, &text, &mentions, ctx);
        }
        Action::RunShortcut(shortcut, message) => {
            ws.run_shortcut(&shortcut, message.as_ref().map(|(channel, ts)| (channel.as_str(), ts.as_str())));
        }
        Action::Dismiss { channel, ts } => ws.dismiss(&channel, &ts),
        Action::SubmitForm(id) => ws.submit_form(&id, ctx),
        Action::CloseForm { all } => ws.close_form(all, ctx),
        Action::Picker(target, pos) => {
            ws.view.picker_query.clear();
            ws.view.picker = Some((target, pos));
        }
    }
    ctx.request_repaint();
}
