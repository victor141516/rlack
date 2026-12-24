//! Huddles: who is in the one of each conversation, the one we are in, and
//! those we are called to.

use std::time::{Duration, Instant};

use super::Workspace;
use crate::backend::Command;
use crate::call::ink::Stroke;
use crate::call::video::Video;
use crate::call::{Call, Phase, Room, State, sound};
use crate::capture::screen::Source;
use crate::model::{Conversation, Huddle, Message};
use crate::notifications::{Notice, Target};

/// How long someone calling us rings.
const RINGING: Duration = Duration::from_secs(45);
/// A connection lost is tried again this many times in a row.
const TRIES: u8 = 3;

/// Someone calling us to a huddle.
pub struct Invite {
    pub channel: String,
    pub from: String,
    until: Instant,
    /// Rings while it lives.
    _ring: Option<sound::Ring>,
}

/// The huddle we are in, or on our way to.
#[derive(Default)]
pub struct Calls {
    /// Waiting for Slack to open this conversation's.
    opening: Option<String>,
    call: Option<Call>,
    /// When we came in, through every connection since.
    since: Option<Instant>,
    muted: bool,
    /// Its window is open, with the cameras and the shared screens.
    window: bool,
    /// Our camera is on.
    camera: bool,
    /// What we share.
    sharing: Option<Source>,
    lost: u8,
    pub invite: Option<Invite>,
}

/// How the huddle we are in shows.
pub struct Going {
    pub channel: String,
    /// Not there while it opens or is connected again.
    pub since: Option<Instant>,
    pub state: Option<State>,
    pub muted: bool,
}

impl Workspace {
    /// The huddle going on in a conversation, with someone in it.
    pub fn huddle(&self, channel: &str) -> Option<&Huddle> {
        self.huddles.get(channel)
    }

    /// Whether this conversation can have one: the workspace allows them,
    /// and there is someone else to talk to.
    pub fn takes_huddles(&self, conversation: &Conversation) -> bool {
        let app = |user: &str| user == self.self_id || self.users.get(user).is_some_and(|user| user.is_app());
        self.team.huddles && !conversation.is_archived && conversation.is_member && !conversation.im_user().is_some_and(app)
    }

    /// Slack's page for a conversation, asking to join its huddle or to
    /// start one: for its camera and its shared screens. The link Slack
    /// shares, `/huddle/…`, stops first at a page that looks for Slack's
    /// desktop app.
    pub fn huddle_link(&self, channel: &str) -> String {
        format!("https://app.slack.com/client/{}/{channel}?open=start_huddle", self.team.id)
    }

    /// The conversation whose huddle we are in, or on our way to.
    pub fn in_huddle(&self) -> Option<&str> {
        self.calls.call.as_ref().map(|call| call.channel.as_str()).or(self.calls.opening.as_deref())
    }

    /// Whether we have just asked to go into one.
    pub fn joining_huddle(&self) -> bool {
        self.calls.opening.is_some()
    }

    pub fn going(&self) -> Option<Going> {
        Some(Going {
            channel: self.in_huddle()?.to_owned(),
            since: self.calls.since,
            state: self.calls.call.as_ref().map(Call::state),
            muted: self.calls.muted,
        })
    }

    /// Goes into a conversation's huddle, starting it if there is none, and
    /// out of the one we were in.
    pub fn join_huddle(&mut self, channel: &str) {
        if self.in_huddle() == Some(channel) {
            return;
        }
        self.leave_huddle();
        if self.calls.invite.as_ref().is_some_and(|invite| invite.channel == channel) {
            self.calls.invite = None;
        }
        self.calls.muted = false;
        self.open_huddle(channel.to_owned());
    }

    fn open_huddle(&mut self, channel: String) {
        self.backend.send(Command::JoinHuddle(channel.clone()));
        self.calls.opening = Some(channel);
    }

    /// Slack opened the huddle we asked for, or didn't.
    pub(super) fn huddle_opened(&mut self, channel: &str, room: Result<Room, String>, ctx: &egui::Context) {
        // We thought better of it.
        if self.calls.opening.as_deref() != Some(channel) {
            return;
        }
        self.calls.opening = None;
        let devices = crate::settings::load().huddles;
        let call = room.and_then(|room| {
            Call::start(channel, room, self.calls.muted, devices, ctx.clone()).map_err(|error| error.to_string())
        });
        match call {
            Ok(call) => {
                call.watch(self.calls.window);
                if self.calls.camera {
                    call.camera(true);
                }
                if self.calls.sharing.is_some() {
                    call.share(self.calls.sharing.clone());
                }
                self.calls.call = Some(call);
            }
            Err(error) => {
                self.leave_huddle();
                self.toast(format!("Couldn't join the huddle: {error}"), ctx);
            }
        }
    }

    pub fn leave_huddle(&mut self) {
        self.calls.opening = None;
        self.calls.call = None;
        self.calls.since = None;
        self.calls.window = false;
        self.calls.camera = false;
        self.calls.sharing = None;
        self.calls.lost = 0;
    }

    /// Whether the huddle we are in has its window open.
    pub fn huddle_window(&self) -> bool {
        self.calls.window
    }

    /// Opens the window of the huddle we are in, or closes it. The others'
    /// videos are only received while it is open.
    pub fn show_huddle_window(&mut self, open: bool) {
        self.calls.window = open && self.in_huddle().is_some();
        if let Some(call) = &self.calls.call {
            call.watch(self.calls.window);
        }
    }

    /// Draws over a screen shared in the huddle we are in.
    pub fn draw_on_screen(&self, video: &Video, stroke: Stroke) {
        if let (Some(call), Some(ink)) = (&self.calls.call, &video.ink) {
            ink.draw(&self.self_id, stroke, Instant::now());
            call.draw(video.sharer(), stroke);
        }
    }

    /// Leaves for good, waiting for the others to be told.
    pub fn end_huddle(&mut self) {
        if let Some(call) = self.calls.call.take() {
            call.end();
        }
    }

    pub fn mute_huddle(&mut self, on: bool) {
        self.calls.muted = on;
        if let Some(call) = &self.calls.call {
            call.mute(on);
        }
    }

    /// Turns our camera on or off in the huddle we are in.
    pub fn film_huddle(&mut self, on: bool) {
        self.calls.camera = on;
        if let Some(call) = &self.calls.call {
            call.camera(on);
        }
    }

    /// Shares a screen or a window in the huddle we are in, or stops.
    pub fn share_in_huddle(&mut self, source: Option<Source>) {
        if let Some(call) = &self.calls.call {
            call.share(source.clone());
        }
        self.calls.sharing = source;
    }

    /// Changes the devices of the huddle we are in.
    pub fn use_devices(&self, devices: &sound::Devices) {
        if let Some(call) = &self.calls.call {
            call.use_devices(devices.clone());
        }
    }

    /// Follows the call and those calling us, once a frame.
    pub(super) fn tick_huddles(&mut self, ctx: &egui::Context) {
        if let Some(invite) = &self.calls.invite {
            let left = invite.until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.calls.invite = None;
            } else {
                ctx.request_repaint_after(left);
            }
        }
        let Some(call) = &self.calls.call else { return };
        let state = call.state();
        match state.phase {
            Phase::Joining => {}
            Phase::On(at) => {
                self.calls.since.get_or_insert(at);
                if at.elapsed() > Duration::from_secs(30) {
                    self.calls.lost = 0;
                }
                // The clock.
                ctx.request_repaint_after(Duration::from_secs(1));
            }
            Phase::Left => self.leave_huddle(),
            // Lost while in it: in again.
            Phase::Lost if self.calls.since.is_some() && self.calls.lost < TRIES => {
                let channel = call.channel.clone();
                self.calls.lost += 1;
                self.calls.call = None;
                self.open_huddle(channel);
            }
            Phase::Lost => {
                self.leave_huddle();
                self.toast(format!("The huddle ended: {}", state.trouble.unwrap_or_default()), ctx);
            }
        }
    }

    /// Someone came into a huddle or left it, or it ended.
    pub(super) fn huddle_changed(&mut self, channel: &str, huddle: Huddle) {
        let same = self.huddles.get(channel).is_none_or(|known| known.id == huddle.id);
        if !huddle.over && !huddle.participants.is_empty() {
            self.huddles.insert(channel.to_owned(), huddle.clone());
        } else if same {
            self.huddles.remove(channel);
        }
        // Answered in another of our apps, or whoever called is gone.
        let deserted = huddle.participants.is_empty() && !huddle.came.is_empty();
        if huddle.over || deserted || huddle.participants.contains(&self.self_id) {
            self.huddle_uninvite(channel);
        }
        let Some(history) = self.histories.get_mut(channel) else { return };
        let ours = |message: &&mut Message| message.huddle.as_ref().is_some_and(|known| known.id == huddle.id);
        if let Some(message) = history.messages.iter_mut().rev().find(ours) {
            message.huddle = Some(Box::new(huddle));
            message.touch();
        }
    }

    /// A conversation's messages are here: its last huddle may be going on.
    pub(super) fn note_huddle(&mut self, channel: &str) {
        let last = self
            .histories
            .get(channel)
            .and_then(|history| history.messages.iter().rev().find_map(|message| message.huddle.as_deref()));
        if let Some(huddle) = last.cloned() {
            self.huddle_changed(channel, huddle);
        }
    }

    /// Someone calls you to a huddle: it rings and there is a notification,
    /// unless you paused or muted them.
    pub(super) fn huddle_invite(&mut self, channel: &str, from: &str) {
        let now = chrono::Utc::now().timestamp();
        if self.dnd.paused_until(now).is_some() || self.notify.muted(channel) || self.in_huddle() == Some(channel) {
            return;
        }
        // In another huddle, the notification is enough.
        let ring = (!self.mute_sounds && self.in_huddle().is_none()).then(sound::Ring::start).flatten();
        let (from, until) = (from.to_owned(), Instant::now() + RINGING);
        let person = self.user_label(&from);
        self.calls.invite = Some(Invite { channel: channel.to_owned(), from, until, _ring: ring });
        let place = match self.conversation(channel) {
            Some(conversation) if conversation.is_channel() => format!("a huddle in #{}", conversation.name),
            _ => "a huddle".to_owned(),
        };
        self.notices.push(Notice {
            title: person.clone(),
            body: format!("{person} is inviting you to {place}"),
            sound: false,
            target: Target {
                team: self.team.id.clone(),
                channel: channel.to_owned(),
                thread_ts: None,
            },
        });
    }

    /// They hung up, or it was answered elsewhere.
    pub(super) fn huddle_uninvite(&mut self, channel: &str) {
        if self.calls.invite.as_ref().is_some_and(|invite| invite.channel == channel) {
            self.calls.invite = None;
        }
    }

    pub fn dismiss_invite(&mut self) {
        self.calls.invite = None;
    }

    pub fn invite(&self) -> Option<&Invite> {
        self.calls.invite.as_ref()
    }
}
