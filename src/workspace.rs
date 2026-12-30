//! One signed-in workspace: its backend, everything Slack told us about
//! it, and the view state of its window.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

use crate::auth::Credentials;
use crate::backend::{
    Backend, ChannelQuery, Command, ConnState, CustomEmoji, Event, FileQuery, Listing, Recipient, Rtm, StagedFile, Upload,
};
use crate::model::{
    ActivityItem, ActivityTab, AppCommand, Bookmark, BotIdentity, ChannelInfo, ConvKind, Dnd, EmojiPrefs, Conversation, FileInfo, FollowedThread, Huddle, Message, Notify, NotifyPrefs,
    Pin, Profile, SavedItem, SearchHit, Section, ServerDraft, Shortcut, Team, User, UserGroup,
};
use crate::posting::{Standing, Trigger};
use crate::ui::view::{DirectoryTab, Forwarding, ViewState};

pub mod commands;
pub mod schedule;
mod huddles;
mod sections;
mod shelf;
mod drafts;
mod forms;
mod notify;
mod posting;

/// The draft key (and staged files key) of the New message pane's composer.
pub const NEW_MESSAGE: &str = "new-message";

/// How many of the People directory's people get presence updates.
const DIRECTORY_PRESENCE: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Booting,
    Ready,
    Failed { error: String, auth: bool },
}

#[derive(Default)]
pub struct History {
    pub messages: Vec<Message>,
    pub has_more: bool,
    pub loading: bool,
    pub loaded: bool,
    pub error: Option<String>,
    /// Loaded before the connection dropped while not on screen: messages
    /// may be missing, so opening it fetches the latest again.
    pub stale: bool,
}

/// How many conversations are fetched ahead once the workspace is ready.
const PREFETCH: usize = 12;

/// The conversations to fetch ahead, first first: those the sidebar shows
/// (but `current`), the ones with something unread before the rest, each
/// by latest activity, up to [`PREFETCH`].
fn prefetch_order(conversations: &[Conversation], current: Option<&str>) -> Vec<String> {
    let mut candidates: Vec<&Conversation> = conversations
        .iter()
        .filter(|c| match &c.kind {
            ConvKind::Channel { .. } => c.is_member && !c.is_archived,
            _ => (c.is_open || c.has_unreads) && !c.is_archived,
        })
        .filter(|c| current != Some(c.id.as_str()))
        .collect();
    let unread = |c: &Conversation| c.has_unreads || c.mentions > 0;
    candidates.sort_by(|a, b| unread(b).cmp(&unread(a)).then_with(|| b.latest.cmp(&a.latest)));
    candidates.into_iter().take(PREFETCH).map(|c| c.id.clone()).collect()
}

#[derive(Default)]
pub struct Thread {
    /// The parent first, then the replies, oldest first.
    pub messages: Vec<Message>,
    pub loading: bool,
}

/// A message whose files are on their way to Slack.
pub struct Sending {
    pub channel: String,
    /// The composer it came from, if any, which gets the files back on
    /// failure.
    pub key: Option<String>,
    pub text: String,
    pub files: Vec<StagedFile>,
    pub sent: u64,
    pub total: u64,
    /// Slack's ids for the files once shared; the message that carries
    /// them replaces our greyed copy.
    pub file_ids: Vec<String>,
}

pub struct Typist {
    pub user: String,
    pub thread_ts: Option<String>,
    pub until: f64,
}

/// What the main pane shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Conversation,
    NewMessage,
    Search,
    Files,
    Threads,
    /// Drafts & sent.
    Drafts,
    Saved,
    Directory,
}

/// A place the window has shown, for the history arrows and the search
/// box's recent places.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Conversation(String),
    Threads,
    Drafts,
    Saved,
    Files,
    Search,
    Directory(DirectoryTab),
}

/// Where the window has been: the history arrows' stacks and the recent
/// places, most recent first.
#[derive(Default)]
pub struct Places {
    pub back: Vec<Place>,
    pub forward: Vec<Place>,
    pub recent: Vec<Place>,
    shown: Option<Place>,
    /// The next place comes from the arrows, not from going somewhere new.
    travelling: bool,
}

/// How many places each history stack keeps.
const PLACES: usize = 50;

/// The Directories page's channels, page by page.
#[derive(Default)]
pub struct Directory {
    pub query: ChannelQuery,
    pub items: Vec<ChannelInfo>,
    pub page: u32,
    pub pages: u32,
    pub loading: bool,
}

/// Everyone in the workspace, for the People directory, as Slack lists
/// them (deleted people and bots included).
#[derive(Default)]
pub struct Everyone {
    pub ids: Vec<String>,
    pub loading: bool,
    pub loaded: bool,
}

/// The workspace's user groups, for their mentions and the Directories page.
#[derive(Default)]
pub struct Groups {
    pub items: Vec<UserGroup>,
    pub loading: bool,
}

/// The New message pane's message, waiting for its conversation to open.
struct FirstMessage {
    users: Vec<String>,
    text: String,
    mentions: Vec<(String, String)>,
    files: Vec<StagedFile>,
}

/// A message search and the pages of it loaded so far.
#[derive(Default)]
pub struct Results {
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub total: u32,
    pub page: u32,
    pub pages: u32,
    pub loading: bool,
    pub error: Option<String>,
}

/// The Activity view: the tab shown, whether only unread entries, and
/// what the feed returned for them.
#[derive(Default)]
pub struct Activity {
    pub tab: ActivityTab,
    pub unread_only: bool,
    pub items: Vec<ActivityItem>,
    pub loading: bool,
    pub error: Option<String>,
    /// The messages entries pointed at so far, by `(channel, ts)`, so that
    /// switching tabs fetches only new ones.
    messages: HashMap<(String, String), Message>,
}

/// The Files view's list, page by page.
#[derive(Default)]
pub struct FileList {
    pub query: FileQuery,
    pub files: Vec<FileInfo>,
    pub page: u32,
    pub pages: u32,
    pub loading: bool,
    pub error: Option<String>,
    /// Starred files; `None` until `stars.list` answers (or if it can't).
    pub starred: Option<Vec<FileInfo>>,
}

/// A channel's member count and its first members.
pub struct Members {
    pub count: u32,
    pub ids: Vec<String>,
}

/// A thread in the Threads view; its messages live in `Workspace::threads`
/// like an open thread's, so sending, edits and reactions keep it current.
pub struct Followed {
    pub channel: String,
    pub ts: String,
    /// Replies unread when the view opened, or since.
    pub unread: u32,
}

/// The threads the user follows, newest activity first.
#[derive(Default)]
pub struct FollowedThreads {
    pub items: Vec<Followed>,
    /// Unread replies across them, for the sidebar's Threads row.
    pub unread: u32,
    pub loading: bool,
    pub loaded: bool,
}

/// Drafts & sent: what Slack keeps to send later, and what was sent.
#[derive(Default)]
pub struct Outbox {
    /// Drafts and scheduled messages saved on Slack.
    pub drafts: Vec<ServerDraft>,
    pub sent: Vec<SearchHit>,
    pub loading: bool,
    pub sent_loading: bool,
}

/// The Create a channel request in flight, or why Slack refused it.
#[derive(Default)]
pub struct Creating {
    pub busy: bool,
    /// The name asked for, which the error is about.
    pub name: String,
    pub error: Option<String>,
}

pub struct Workspace {
    pub creds: Credentials,
    pub backend: Backend,
    pub status: Status,
    pub conn: ConnState,
    was_offline: bool,
    pub self_id: String,
    pub team: Team,
    pub conversations: Vec<Conversation>,
    pub users: HashMap<String, User>,
    /// Full profiles fetched for the profile panel.
    pub profiles: HashMap<String, Profile>,
    pub bots: HashMap<String, BotIdentity>,
    pub active: HashSet<String>,
    pub emoji: HashMap<String, CustomEmoji>,
    pub sections: Vec<Section>,
    pub starred: Vec<String>,
    /// The user groups you are in: mentioning one mentions you.
    pub my_groups: HashSet<String>,
    /// Each conversation's notifications (mutes, mentions only).
    pub notify: NotifyPrefs,
    /// "Mute all messaging sounds from Slack".
    pub mute_sounds: bool,
    /// The `ia_theme` preference, as Slack keeps it.
    pub theme: String,
    /// Desktop notifications for the window to show.
    pub notices: Vec<crate::notifications::Notice>,
    /// The window shows this workspace (and has the keyboard focus).
    pub foreground: bool,
    pub emoji_prefs: EmojiPrefs,
    pub dnd: Dnd,
    pub places: Places,
    /// Threads open in windows of their own, as `(channel, thread ts)`.
    pub thread_windows: Vec<(String, String)>,
    /// Conversations to fetch ahead, so they open without a wait.
    prefetch: VecDeque<String>,
    /// The one fetched ahead now.
    prefetching: Option<String>,
    pub histories: HashMap<String, History>,
    pub threads: HashMap<(String, String), Thread>,
    pub current: Option<String>,
    pub thread: Option<(String, String)>,
    pub typing: HashMap<String, Vec<Typist>>,
    pub view: ViewState,
    pub toast: Option<(String, f64)>,
    /// By conversation, of those opened: what is pinned there, the last
    /// first, and its bookmarks.
    pins: HashMap<String, Vec<Pin>>,
    bookmarks: HashMap<String, Vec<Bookmark>>,
    /// The sound or video file playing, and whether they play muted.
    pub player: Option<crate::media::Player>,
    /// The video under the pointer, playing without sound.
    pub preview: Option<crate::ui::player::Preview>,
    pub muted: bool,
    /// By conversation, the huddles going on.
    huddles: HashMap<String, Huddle>,
    calls: huddles::Calls,
    /// By conversation: what the apps' DMs opened offer.
    pub homes: HashMap<String, crate::blockkit::AppHome>,
    /// What you are here, which channels' rules go by.
    standing: Standing,
    /// What the channels' own workflows start with, by trigger.
    pub triggers: HashMap<String, Trigger>,
    pub pane: Pane,
    pub directory: Directory,
    pub everyone: Everyone,
    pub groups: Groups,
    pub results: Results,
    pub activity: Activity,
    pub files: FileList,
    pub creating: Creating,
    pub followed: FollowedThreads,
    pub outbox: Outbox,
    /// The composers' texts kept on Slack as drafts.
    draft_sync: drafts::DraftSync,
    /// What apps' buttons, menus and forms are waiting for.
    pub apps: forms::Apps,
    pub commands: Vec<AppCommand>,
    pub shortcuts: Vec<Shortcut>,
    /// The recipient search's query and the people Slack found for it.
    pub people: (String, Vec<String>),
    members: HashMap<String, Members>,
    wanted_members: RefCell<HashSet<String>>,
    requested_members: HashSet<String>,
    /// A first message for people whose conversation is being opened.
    pending_message: Option<FirstMessage>,
    wanted_users: RefCell<HashSet<String>>,
    wanted_bots: RefCell<HashSet<String>>,
    wanted_groups: RefCell<HashSet<String>>,
    /// Files waiting in each composer (by draft key) for the next message.
    pub staged: HashMap<String, Vec<StagedFile>>,
    /// Messages with files being uploaded, by `client_msg_id`.
    pub uploads: HashMap<String, Sending>,
    requested_users: HashSet<String>,
    requested_bots: HashSet<String>,
    requested_groups: HashSet<String>,
    subscribed: HashSet<String>,
    marked: HashMap<String, String>,
    /// Your Saved list (to-dos too) by `(channel, ts)`.
    pub saved: HashMap<(String, String), SavedItem>,
    /// Saved messages fetched for the Saved view, `None` for those Slack
    /// no longer has.
    saved_messages: HashMap<(String, String), Option<Message>>,
    /// Saved messages are on their way.
    pub saved_loading: bool,
    /// The saved message open beside the Saved list.
    pub saved_open: Option<(String, String)>,
    /// The conversation shown beside the Saved list (Slack's split view).
    pub split: Option<String>,
    /// The open conversation you marked unread: it stays unread until you
    /// open a conversation again, as in Slack.
    held_unread: Option<String>,
}

impl Workspace {
    pub fn new(creds: Credentials, ctx: &egui::Context) -> Self {
        let backend = Backend::start(creds.clone(), ctx.clone());
        let team = Team {
            id: creds.team_id.clone(),
            name: creds.team_name.clone(),
            domain: creds.domain.clone(),
            icon: creds.icon.clone(),
            huddles: false,
        };
        Self {
            creds,
            backend,
            status: Status::Booting,
            conn: ConnState::Connecting,
            was_offline: false,
            self_id: String::new(),
            team,
            conversations: Vec::new(),
            users: HashMap::new(),
            profiles: HashMap::new(),
            bots: HashMap::new(),
            active: HashSet::new(),
            emoji: HashMap::new(),
            sections: Vec::new(),
            starred: Vec::new(),
            my_groups: HashSet::new(),
            notify: NotifyPrefs::default(),
            mute_sounds: false,
            theme: String::new(),
            notices: Vec::new(),
            foreground: false,
            emoji_prefs: EmojiPrefs::default(),
            dnd: Dnd::default(),
            places: Places::default(),
            thread_windows: Vec::new(),
            prefetch: VecDeque::new(),
            prefetching: None,
            histories: HashMap::new(),
            threads: HashMap::new(),
            current: None,
            thread: None,
            typing: HashMap::new(),
            view: ViewState::default(),
            toast: None,
            pins: HashMap::new(),
            bookmarks: HashMap::new(),
            player: None,
            preview: None,
            // Snapshots are taken without disturbing.
            muted: crate::snapshot::enabled(),
            huddles: HashMap::new(),
            calls: huddles::Calls::default(),
            homes: HashMap::new(),
            standing: Standing::default(),
            triggers: HashMap::new(),
            pane: Pane::default(),
            directory: Directory::default(),
            everyone: Everyone::default(),
            groups: Groups::default(),
            results: Results::default(),
            activity: Activity::default(),
            files: FileList::default(),
            creating: Creating::default(),
            followed: FollowedThreads::default(),
            outbox: Outbox::default(),
            draft_sync: drafts::DraftSync::default(),
            apps: forms::Apps::default(),
            commands: Vec::new(),
            shortcuts: Vec::new(),
            people: (String::new(), Vec::new()),
            members: HashMap::new(),
            wanted_members: RefCell::default(),
            requested_members: HashSet::new(),
            pending_message: None,
            wanted_users: RefCell::default(),
            wanted_bots: RefCell::default(),
            wanted_groups: RefCell::default(),
            staged: HashMap::new(),
            uploads: HashMap::new(),
            requested_users: HashSet::new(),
            requested_bots: HashSet::new(),
            requested_groups: HashSet::new(),
            subscribed: HashSet::new(),
            marked: HashMap::new(),
            saved: HashMap::new(),
            saved_messages: HashMap::new(),
            saved_loading: false,
            saved_open: None,
            split: None,
            held_unread: None,
        }
    }

    // --- Lookups the views use. They note what is missing, and `tick`
    // asks the backend for it once.

    pub fn user(&self, id: &str) -> Option<&User> {
        let user = self.users.get(id);
        if user.is_none() && !id.is_empty() {
            self.wanted_users.borrow_mut().insert(id.to_owned());
        }
        user
    }

    pub fn user_label(&self, id: &str) -> String {
        self.user(id)
            .map(|user| user.label().to_owned())
            .unwrap_or_else(|| id.to_owned())
    }

    pub fn conversation(&self, id: &str) -> Option<&Conversation> {
        self.conversations.iter().find(|c| c.id == id)
    }

    fn conversation_mut(&mut self, id: &str) -> Option<&mut Conversation> {
        self.conversations.iter_mut().find(|c| c.id == id)
    }

    pub fn channel_label(&self, id: &str) -> String {
        match self.conversation(id) {
            Some(conversation) if conversation.is_channel() => conversation.name.clone(),
            Some(conversation) => self.title(conversation),
            None => id.to_owned(),
        }
    }

    /// The name the sidebar and header show.
    pub fn title(&self, conversation: &Conversation) -> String {
        match &conversation.kind {
            ConvKind::Channel { .. } => conversation.name.clone(),
            ConvKind::Im { user } => self.user_label(user),
            ConvKind::Mpim => {
                let names: Vec<String> = if conversation.members.is_empty() {
                    // `mpdm-alice--bob--carol-1`: usernames.
                    conversation
                        .name
                        .trim_start_matches("mpdm-")
                        .rsplit_once('-')
                        .map(|(names, _)| names)
                        .unwrap_or(&conversation.name)
                        .split("--")
                        .filter(|name| {
                            self.users
                                .get(&self.self_id)
                                .is_none_or(|me| me.name != *name)
                        })
                        .map(|name| {
                            self.users
                                .values()
                                .find(|user| user.name == name)
                                .map(|user| user.label().to_owned())
                                .unwrap_or_else(|| name.to_owned())
                        })
                        .collect()
                } else {
                    conversation
                        .members
                        .iter()
                        .filter(|member| **member != self.self_id)
                        .map(|member| self.user_label(member))
                        .collect()
                };
                names.join(", ")
            }
        }
    }

    /// A channel's member count and first members.
    pub fn members(&self, channel: &str) -> Option<&Members> {
        let members = self.members.get(channel);
        if members.is_none() && !channel.is_empty() {
            self.wanted_members.borrow_mut().insert(channel.to_owned());
        }
        members
    }

    /// The DM or group DM with exactly `users` (and us).
    pub fn conversation_with(&self, users: &[String]) -> Option<&Conversation> {
        let mut wanted: Vec<&str> = users.iter().map(String::as_str).filter(|u| *u != self.self_id).collect();
        wanted.sort_unstable();
        wanted.dedup();
        self.conversations.iter().find(|c| match &c.kind {
            ConvKind::Im { user } => match wanted.as_slice() {
                [] => *user == self.self_id,
                [only] => user == only,
                _ => false,
            },
            ConvKind::Mpim if wanted.len() > 1 => {
                let mut members: Vec<&str> =
                    c.members.iter().map(String::as_str).filter(|m| *m != self.self_id).collect();
                members.sort_unstable();
                members == wanted
            }
            _ => false,
        })
    }

    pub fn bot(&self, id: &str) -> Option<&BotIdentity> {
        let bot = self.bots.get(id);
        if bot.is_none() && !id.is_empty() {
            self.wanted_bots.borrow_mut().insert(id.to_owned());
        }
        bot
    }

    pub fn group(&self, id: &str) -> Option<&UserGroup> {
        self.groups.items.iter().find(|group| group.id == id)
    }

    /// Has the user groups fetched, once: one may be about to be mentioned.
    pub fn want_groups(&self) {
        self.wanted_groups.borrow_mut().insert(String::new());
    }

    /// A user group's mention, `@design`; `name` is what the message calls
    /// it, if anything.
    pub fn group_label(&self, id: &str, name: Option<&str>) -> String {
        let known = self.group(id).map(|group| group.handle.as_str()).filter(|handle| !handle.is_empty());
        if known.is_none() && name.is_none() && !id.is_empty() {
            self.wanted_groups.borrow_mut().insert(id.to_owned());
        }
        format!("@{}", known.or(name).unwrap_or(id).trim_start_matches('@'))
    }

    /// Who wrote `message` and their picture.
    pub fn author(&self, message: &Message) -> (String, Option<String>, bool) {
        if let Some(bot) = &message.bot
            && (message.user.is_none() || message.subtype.as_deref() == Some("bot_message"))
        {
            return (bot.name.clone(), bot.icon.clone(), true);
        }
        if let Some(user) = message.user.as_deref() {
            return match self.user(user) {
                Some(found) => (found.label().to_owned(), found.avatar.clone(), found.is_bot),
                None => (message.bot.as_ref().map(|bot| bot.name.clone()).unwrap_or_default(), None, false),
            };
        }
        if let Some(bot_id) = message.bot_id.as_deref()
            && let Some(bot) = self.bot(bot_id)
        {
            return (bot.name.clone(), bot.icon.clone(), true);
        }
        (String::from("Unknown"), None, true)
    }

    pub fn custom_emoji_url(&self, name: &str) -> Option<&str> {
        match self.emoji.get(name)? {
            CustomEmoji::Url(url) => Some(url),
            CustomEmoji::Unicode(_) => None,
        }
    }

    /// An emoji by name as text (standard or an alias of one).
    pub fn emoji_text(&self, name: &str) -> Option<String> {
        crate::richtext::emoji_by_name(name, None).or_else(|| match self.emoji.get(name)? {
            CustomEmoji::Unicode(text) => Some(text.clone()),
            CustomEmoji::Url(_) => None,
        })
    }

    pub fn is_active(&self, user: &str) -> bool {
        self.active.contains(user) || self.users.get(user).is_some_and(|u| u.always_active)
    }

    pub fn typists(&self, channel: &str, thread_ts: Option<&str>, now: f64) -> Vec<String> {
        self.typing
            .get(channel)
            .map(|typists| {
                typists
                    .iter()
                    .filter(|t| t.until > now && t.thread_ts.as_deref() == thread_ts && t.user != self.self_id)
                    .map(|t| self.user_label(&t.user))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether a message mentions you: by name, in a user group of yours,
    /// or everybody.
    pub fn mentions_me(&self, message: &Message) -> bool {
        message.mentions(&self.self_id, &self.my_groups)
    }

    // --- Actions

    pub fn open(&mut self, channel: &str) {
        self.held_unread = None;
        self.current = Some(channel.to_owned());
        self.pane = Pane::Conversation;
        if let Some(conversation) = self.conversation_mut(channel)
            && conversation.is_dm()
        {
            conversation.is_open = true;
        }
        self.load_history(channel);
        self.load_shelf(channel);
        self.open_app(channel);
        self.load_posting(channel);
        if self.thread.as_ref().is_some_and(|(c, _)| c != channel) {
            self.thread = None;
        }
    }

    /// Fetches a conversation's latest messages unless they are here and
    /// current.
    fn load_history(&mut self, channel: &str) {
        let history = self.histories.entry(channel.to_owned()).or_default();
        if (!history.loaded || history.stale) && !history.loading {
            history.loading = true;
            history.stale = false;
            self.backend.send(Command::LoadHistory {
                channel: channel.to_owned(),
                before: None,
            });
        }
    }

    /// Queues the conversations likely to be opened next, and starts on
    /// them.
    fn plan_prefetch(&mut self) {
        self.prefetch = prefetch_order(&self.conversations, self.current.as_deref()).into();
        self.prefetch_next();
    }

    /// Fetches the next queued conversation, one at a time, and not while
    /// the one on screen is loading: what the person opens goes first.
    fn prefetch_next(&mut self) {
        let on_screen_loading = self
            .current
            .as_ref()
            .and_then(|channel| self.histories.get(channel))
            .is_some_and(|history| history.loading);
        if self.prefetching.is_some() || on_screen_loading {
            return;
        }
        while let Some(channel) = self.prefetch.pop_front() {
            if self.histories.get(&channel).is_some_and(|h| h.loaded || h.loading) {
                continue;
            }
            self.load_history(&channel);
            self.prefetching = Some(channel);
            return;
        }
    }

    /// Fetches a conversation the pointer rests on, unless it is here.
    pub fn prefetch(&mut self, channel: &str) {
        if !self.histories.contains_key(channel) {
            self.load_history(channel);
        }
    }

    /// The place the main pane shows (the New message pane is not one).
    pub fn place(&self) -> Option<Place> {
        match self.pane {
            Pane::Conversation => self.current.clone().map(Place::Conversation),
            Pane::Threads => Some(Place::Threads),
            Pane::Drafts => Some(Place::Drafts),
            Pane::Saved => Some(Place::Saved),
            Pane::Files => Some(Place::Files),
            Pane::Search => Some(Place::Search),
            Pane::Directory => Some(Place::Directory(self.view.directory.tab)),
            Pane::NewMessage => None,
        }
    }

    /// Notes where the window is, once per frame after the actions ran: a
    /// new place goes on the back stack and the recent places.
    pub fn track_place(&mut self) {
        let Some(place) = self.place() else { return };
        if self.places.shown.as_ref() == Some(&place) {
            return;
        }
        // What played stays behind with its controls.
        self.player = None;
        self.preview = None;
        if let Some(previous) = self.places.shown.replace(place.clone())
            && !self.places.travelling
        {
            self.places.back.push(previous);
            if self.places.back.len() > PLACES {
                self.places.back.remove(0);
            }
            self.places.forward.clear();
        }
        self.places.travelling = false;
        self.places.recent.retain(|known| *known != place);
        self.places.recent.insert(0, place);
        self.places.recent.truncate(PLACES);
    }

    /// The place before this one, to go to; this one becomes forward.
    pub fn go_back(&mut self) -> Option<Place> {
        let place = self.places.back.pop()?;
        if let Some(shown) = self.places.shown.clone() {
            self.places.forward.push(shown);
        }
        self.places.travelling = true;
        Some(place)
    }

    /// The place gone back from, to go to again.
    pub fn go_forward(&mut self) -> Option<Place> {
        let place = self.places.forward.pop()?;
        if let Some(shown) = self.places.shown.clone() {
            self.places.back.push(shown);
        }
        self.places.travelling = true;
        Some(place)
    }

    pub fn load_older(&mut self, channel: &str) {
        let Some(history) = self.histories.get_mut(channel) else { return };
        if history.loading || !history.has_more {
            return;
        }
        let Some(oldest) = history.messages.first().map(|m| m.ts.clone()) else { return };
        history.loading = true;
        self.backend.send(Command::LoadHistory {
            channel: channel.to_owned(),
            before: Some(oldest),
        });
    }

    pub fn open_thread(&mut self, channel: &str, ts: &str) {
        let key = self.load_thread(channel, ts);
        // The thread takes the right-hand slot from a profile.
        self.view.profile = None;
        self.thread = Some(key);
    }

    /// Opens a thread in a window of its own, taking it out of the side
    /// pane if it was there. False when that window is already open.
    pub fn open_thread_window(&mut self, channel: &str, ts: &str) -> bool {
        let key = self.load_thread(channel, ts);
        if self.thread.as_ref() == Some(&key) {
            self.thread = None;
        }
        if self.thread_windows.contains(&key) {
            return false;
        }
        self.thread_windows.push(key);
        true
    }

    pub fn close_thread_window(&mut self, channel: &str, ts: &str) {
        self.thread_windows.retain(|(c, t)| c != channel || t != ts);
        if self.view.overlay_owner.as_ref().is_some_and(|(c, t)| c == channel && t == ts) {
            self.view.overlay_owner = None;
        }
    }

    /// Fetches a thread's replies, its parent shown meanwhile when known.
    fn load_thread(&mut self, channel: &str, ts: &str) -> (String, String) {
        let key = (channel.to_owned(), ts.to_owned());
        let thread = self.threads.entry(key.clone()).or_default();
        if thread.messages.is_empty()
            && let Some(parent) = self
                .histories
                .get(channel)
                .and_then(|h| h.messages.iter().find(|m| m.ts == ts))
        {
            thread.messages.push(parent.clone());
        }
        thread.loading = true;
        self.load_posting(channel);
        self.backend.send(Command::LoadReplies {
            channel: channel.to_owned(),
            thread_ts: ts.to_owned(),
        });
        key
    }

    /// Sends `text`, showing it at once (greyed until Slack confirms).
    pub fn send(&mut self, channel: &str, thread_ts: Option<String>, text: &str, broadcast: bool, mentions: &[(String, String)]) {
        let emoji = &self.emoji;
        let is_custom = |name: &str| emoji.contains_key(name);
        let blocks = crate::richtext::to_blocks(text, mentions, &is_custom);
        self.send_blocks(channel, thread_ts, text, blocks, broadcast);
    }

    /// Sends `blocks`, whose plain text is `text`, shown at once.
    fn send_blocks(&mut self, channel: &str, thread_ts: Option<String>, text: &str, blocks: serde_json::Value, broadcast: bool) {
        let client_msg_id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now();
        let ts = format!("{}.{:06}", now.timestamp(), now.timestamp_subsec_micros());
        let mut local = Message::from_json(&serde_json::json!({
            "ts": ts,
            "user": self.self_id,
            "text": text,
            "blocks": blocks,
            "client_msg_id": client_msg_id,
            "thread_ts": thread_ts,
        }))
        .expect("local message");
        local.pending = true;
        self.place_local(channel, thread_ts.as_deref(), broadcast, local);
        self.backend.send(Command::Send {
            channel: channel.to_owned(),
            thread_ts,
            broadcast,
            blocks,
            client_msg_id,
        });
    }

    /// A composer's send: the text alone, or with the files staged in that
    /// composer, uploaded and then shared in one message (which Slack can't
    /// also send to the channel from a thread, so `broadcast` is text-only).
    pub fn submit(&mut self, channel: &str, thread_ts: Option<String>, text: &str, broadcast: bool, mentions: &[(String, String)]) {
        let key = match &thread_ts {
            Some(ts) => format!("{channel}/{ts}"),
            None => channel.to_owned(),
        };
        self.end_draft(&key);
        match self.staged.remove(&key).filter(|files| !files.is_empty()) {
            Some(files) => self.send_files(channel, thread_ts, text, mentions, files, Some(key)),
            None => self.send(channel, thread_ts, text, broadcast, mentions),
        }
    }

    /// Uploads `files` and shares them in one message with `text`, shown at
    /// once. Should it fail they go back to the composer `key`, if any.
    pub fn send_files(
        &mut self,
        channel: &str,
        thread_ts: Option<String>,
        text: &str,
        mentions: &[(String, String)],
        files: Vec<StagedFile>,
        key: Option<String>,
    ) {
        let emoji = &self.emoji;
        let is_custom = |name: &str| emoji.contains_key(name);
        let blocks = (!text.is_empty()).then(|| crate::richtext::to_blocks(text, mentions, &is_custom));
        let client_msg_id = uuid::Uuid::new_v4().to_string();
        let now = chrono::Utc::now();
        let ts = format!("{}.{:06}", now.timestamp(), now.timestamp_subsec_micros());
        let local_files: Vec<serde_json::Value> = files.iter().map(local_file).collect();
        let mut local = Message::from_json(&serde_json::json!({
            "ts": ts,
            "user": self.self_id,
            "text": text,
            "blocks": blocks,
            "files": local_files,
            "client_msg_id": client_msg_id,
            "thread_ts": thread_ts,
        }))
        .expect("local message");
        local.pending = true;
        self.place_local(channel, thread_ts.as_deref(), false, local);
        self.uploads.insert(
            client_msg_id.clone(),
            Sending {
                channel: channel.to_owned(),
                key,
                text: text.to_owned(),
                files: files.clone(),
                sent: 0,
                total: files.iter().map(|file| file.bytes.len() as u64).sum(),
                file_ids: Vec::new(),
            },
        );
        self.backend.send(Command::Upload(Upload {
            channel: channel.to_owned(),
            thread_ts,
            blocks,
            files,
            client_msg_id,
        }));
    }

    /// Shows our greyed copy of a message being sent where it will land.
    fn place_local(&mut self, channel: &str, thread_ts: Option<&str>, broadcast: bool, local: Message) {
        if let Some(thread_ts) = thread_ts {
            if let Some(thread) = self.threads.get_mut(&(channel.to_owned(), thread_ts.to_owned())) {
                thread.messages.push(local.clone());
            }
            if broadcast && let Some(history) = self.histories.get_mut(channel) {
                history.messages.push(local);
            }
        } else if let Some(history) = self.histories.get_mut(channel) {
            history.messages.push(local);
        }
    }

    /// Takes a file back out of a composer.
    pub fn unstage(&mut self, key: &str, id: &str, ctx: &egui::Context) {
        if let Some(files) = self.staged.get_mut(key) {
            files.retain(|file| {
                let keep = file.id != id;
                if !keep && file.image.is_some() {
                    ctx.forget_image(&file.preview_uri());
                }
                keep
            });
        }
    }

    /// Drops our greyed copies of uploads whose message Slack delivered.
    fn finish_uploads(&mut self, ctx: &egui::Context) {
        let done: Vec<String> = self
            .uploads
            .iter()
            .filter(|(_, sending)| {
                !sending.file_ids.is_empty() && self.delivered(&sending.channel, &sending.file_ids)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in done {
            if let Some(sending) = self.uploads.remove(&id) {
                self.remove_local(&sending.channel, &id);
                forget_previews(&sending.files, ctx);
            }
        }
    }

    /// Whether a confirmed message in `channel` carries any of `file_ids`.
    fn delivered(&self, channel: &str, file_ids: &[String]) -> bool {
        let carries = |messages: &[Message]| {
            messages
                .iter()
                .any(|m| !m.pending && m.files.iter().any(|file| file_ids.contains(&file.id)))
        };
        self.histories.get(channel).is_some_and(|h| carries(&h.messages))
            || self
                .threads
                .iter()
                .any(|((thread_channel, _), thread)| thread_channel == channel && carries(&thread.messages))
    }

    fn remove_local(&mut self, channel: &str, client_msg_id: &str) {
        let mine = |m: &Message| m.pending && m.client_msg_id.as_deref() == Some(client_msg_id);
        if let Some(history) = self.histories.get_mut(channel) {
            history.messages.retain(|m| !mine(m));
        }
        for ((thread_channel, _), thread) in &mut self.threads {
            if thread_channel == channel {
                thread.messages.retain(|m| !mine(m));
            }
        }
    }

    /// Sends a message that failed again, in its place.
    pub fn resend(&mut self, channel: &str, ts: &str) {
        let mut found: Option<Message> = None;
        if let Some(history) = self.histories.get_mut(channel)
            && let Some(index) = history.messages.iter().position(|m| m.ts == ts && m.failed)
        {
            found = Some(history.messages.remove(index));
        }
        for ((thread_channel, _), thread) in &mut self.threads {
            if thread_channel == channel
                && let Some(index) = thread.messages.iter().position(|m| m.ts == ts && m.failed)
            {
                found = Some(thread.messages.remove(index));
            }
        }
        if let Some(message) = found {
            let broadcast = message.subtype.as_deref() == Some("thread_broadcast");
            let text = crate::ui::message::editable_text(self, &message);
            let mentions = crate::ui::message::mentions(self, &message.blocks);
            self.send(channel, message.thread_ts.clone(), &text, broadcast, &mentions);
        }
    }

    pub fn edit(&mut self, channel: &str, ts: &str, text: &str, mentions: &[(String, String)]) {
        let emoji = &self.emoji;
        let is_custom = |name: &str| emoji.contains_key(name);
        let blocks = crate::richtext::to_blocks(text, mentions, &is_custom);
        self.backend.send(Command::Edit {
            channel: channel.to_owned(),
            ts: ts.to_owned(),
            blocks,
        });
    }

    pub fn delete(&mut self, channel: &str, ts: &str) {
        self.backend.send(Command::Delete {
            channel: channel.to_owned(),
            ts: ts.to_owned(),
        });
    }

    /// Adds our reaction, or takes it back when it is already there.
    pub fn toggle_reaction(&mut self, channel: &str, ts: &str, name: &str) {
        let me = self.self_id.clone();
        let mut add = true;
        self.for_message(channel, ts, |message| {
            if let Some(reaction) = message.reactions.iter().find(|r| r.name == name) {
                add = !reaction.users.contains(&me);
            }
        });
        self.set_reaction(channel, ts, name, add);
    }

    /// Adds our reaction to a message, or takes it back; shown at once.
    pub fn set_reaction(&mut self, channel: &str, ts: &str, name: &str, add: bool) {
        let me = self.self_id.clone();
        self.apply_reaction(channel, ts, name, &me, add);
        self.backend.send(Command::React {
            channel: channel.to_owned(),
            ts: ts.to_owned(),
            name: name.to_owned(),
            add,
        });
    }

    pub fn typing(&self, channel: &str, thread_ts: Option<String>) {
        // The New message composer has no conversation to type in yet.
        if self.conversation(channel).is_none() {
            return;
        }
        self.backend.send(Command::Typing {
            channel: channel.to_owned(),
            thread_ts,
        });
    }

    /// Opens the conversation with `users` (one person, or several for a
    /// group DM), creating it when there is none.
    pub fn message_people(&mut self, users: &[String]) {
        match self.conversation_with(users).map(|c| c.id.clone()) {
            Some(channel) => {
                self.open(&channel);
                self.view.focus = Some(channel);
            }
            None => {
                self.pending_message = None;
                self.backend.send(Command::OpenDm(users.to_vec()));
            }
        }
    }

    /// Sends the New message pane's message, with the files staged in its
    /// composer, to its recipients, opening (or creating) their
    /// conversation.
    pub fn send_new_message(&mut self, text: &str, mentions: &[(String, String)], ctx: &egui::Context) {
        let users = std::mem::take(&mut self.view.new_message.recipients);
        if users.is_empty() {
            // Nothing to send it to: the message stays in the composer.
            let draft = self.view.draft(NEW_MESSAGE);
            text.clone_into(&mut draft.text);
            draft.mentions = mentions.to_vec();
            self.toast("Add someone to send this message to.".to_owned(), ctx);
            return;
        }
        let first = FirstMessage {
            users,
            text: text.to_owned(),
            mentions: mentions.to_vec(),
            files: self.staged.remove(NEW_MESSAGE).unwrap_or_default(),
        };
        self.start_conversation(first);
    }

    /// Sends a message in the conversation of its recipients, opened (or
    /// created) for it.
    fn start_conversation(&mut self, first: FirstMessage) {
        match self.conversation_with(&first.users).map(|c| c.id.clone()) {
            Some(channel) => {
                self.open(&channel);
                self.deliver(&channel, first);
                self.view.focus = Some(channel);
            }
            None => {
                self.backend.send(Command::OpenDm(first.users.clone()));
                self.pending_message = Some(first);
            }
        }
    }

    /// Sends a New message pane's message in its conversation, its files
    /// going through that conversation's composer.
    fn deliver(&mut self, channel: &str, first: FirstMessage) {
        if !first.files.is_empty() {
            self.staged.entry(channel.to_owned()).or_default().extend(first.files);
        }
        self.submit(channel, None, &first.text, false, &first.mentions);
    }

    /// Shows the Directories page on `tab`, loading what it lists.
    pub fn show_directory(&mut self, tab: DirectoryTab) {
        self.pane = Pane::Directory;
        self.view.directory.tab = tab;
        match tab {
            DirectoryTab::Channels => self.browse_channels(self.directory.query.clone()),
            DirectoryTab::People => {
                if !self.everyone.loaded && !self.everyone.loading {
                    self.everyone = Everyone {
                        loading: true,
                        ..Everyone::default()
                    };
                    self.backend.send(Command::ListPeople);
                }
            }
            DirectoryTab::Groups => {
                self.load_groups();
            }
        }
    }

    fn load_groups(&mut self) {
        if !self.groups.loading {
            self.groups.loading = true;
            self.backend.send(Command::ListGroups);
        }
    }

    /// Starts the Directories page's channel list over for `query`.
    pub fn browse_channels(&mut self, query: ChannelQuery) {
        // The previous results stay up until the new ones arrive.
        self.directory.query = query.clone();
        self.directory.loading = true;
        self.backend.send(Command::BrowseChannels { query, page: 1 });
    }

    pub fn more_channels(&mut self) {
        let directory = &mut self.directory;
        if directory.loading || directory.page >= directory.pages {
            return;
        }
        directory.loading = true;
        self.backend.send(Command::BrowseChannels {
            query: directory.query.clone(),
            page: directory.page + 1,
        });
    }

    /// The emoji picker's skin tone, kept on Slack.
    pub fn set_skin_tone(&mut self, tone: Option<u8>) {
        self.emoji_prefs.skin_tone = tone;
        self.backend.send(Command::SetPref {
            name: "preferred_skin_tone",
            value: tone.map(|tone| tone.to_string()).unwrap_or_default(),
        });
    }

    /// Stars or unstars a conversation; the sidebar's Starred section
    /// follows at once.
    pub fn toggle_star(&mut self, channel: &str) {
        self.set_starred(channel, !self.starred.iter().any(|id| id == channel));
    }

    /// Stars a conversation (`true`) or takes the star off.
    pub fn set_starred(&mut self, channel: &str, on: bool) {
        self.starred.retain(|id| id != channel);
        if on {
            self.starred.push(channel.to_owned());
        }
        self.backend.send(Command::Star {
            channel: channel.to_owned(),
            on,
        });
    }

    /// Chooses what `channel` notifies about; shown at once.
    pub fn set_notify(&mut self, channel: &str, notify: Notify) {
        self.notify.set(channel, notify);
        self.backend.send(Command::SetNotify {
            channel: channel.to_owned(),
            notify,
        });
    }

    /// Mutes `channel` or unmutes it; shown at once.
    pub fn set_muted(&mut self, channel: &str, muted: bool) {
        self.notify.set_muted(channel, muted);
        self.backend.send(Command::SetMuted {
            channel: channel.to_owned(),
            muted,
        });
    }

    pub fn set_membership(&mut self, channel: &str, join: bool) {
        let channel = channel.to_owned();
        self.backend.send(if join { Command::Join(channel) } else { Command::Leave(channel) });
    }

    pub fn create_channel(&mut self, name: &str, private: bool, description: &str) {
        self.creating = Creating {
            busy: true,
            name: name.to_owned(),
            error: None,
        };
        self.backend.send(Command::CreateChannel {
            name: name.to_owned(),
            private,
            description: description.trim().to_owned(),
        });
    }

    /// Asks Slack for the people matching `query` (the New message field).
    pub fn search_people(&mut self, query: &str) {
        if self.people.0 == query {
            return;
        }
        self.people.0 = query.to_owned();
        if !query.is_empty() {
            self.backend.send(Command::SearchPeople(query.to_owned()));
        }
    }

    /// Searches messages for `query` and shows the results.
    pub fn search_messages(&mut self, query: &str) {
        self.pane = Pane::Search;
        self.results = Results {
            query: query.to_owned(),
            loading: true,
            ..Results::default()
        };
        self.backend.send(Command::SearchMessages {
            query: query.to_owned(),
            page: 1,
        });
    }

    /// Shows the Files view, listing afresh what it last listed.
    pub fn open_files(&mut self) {
        self.list_files(self.files.query.clone());
        self.backend.send(Command::StarredFiles);
    }

    /// Lists the files `query` asks for in the Files view.
    pub fn list_files(&mut self, query: FileQuery) {
        self.pane = Pane::Files;
        // The previous files stay up until the new ones arrive.
        let files = &mut self.files;
        files.query = query.clone();
        files.loading = true;
        files.error = None;
        self.backend.send(Command::ListFiles {
            query,
            page: 1,
            me: self.self_id.clone(),
        });
    }

    pub fn more_files(&mut self) {
        let files = &mut self.files;
        if files.loading || files.page >= files.pages {
            return;
        }
        files.loading = true;
        self.backend.send(Command::ListFiles {
            query: files.query.clone(),
            page: files.page + 1,
            me: self.self_id.clone(),
        });
    }

    pub fn more_results(&mut self) {
        let results = &mut self.results;
        if results.loading || results.page >= results.pages {
            return;
        }
        results.loading = true;
        self.backend.send(Command::SearchMessages {
            query: results.query.clone(),
            page: results.page + 1,
        });
    }

    /// Shows the threads the user follows, fetched afresh.
    pub fn show_threads(&mut self) {
        self.pane = Pane::Threads;
        self.thread = None;
        self.followed.loading = true;
        self.backend.send(Command::LoadThreads);
    }

    /// Marks every followed thread read, as looking at the Threads view
    /// does; their unread marks stay until the view is opened again.
    fn read_followed(&mut self) {
        self.followed.unread = 0;
        for item in self.followed.items.iter().filter(|item| item.unread > 0) {
            let Some(latest) = self
                .threads
                .get(&(item.channel.clone(), item.ts.clone()))
                .and_then(|thread| thread.messages.iter().rev().find(|m| !m.pending))
            else {
                continue;
            };
            self.backend.send(Command::MarkThread {
                channel: item.channel.clone(),
                thread_ts: item.ts.clone(),
                ts: latest.ts.clone(),
                read: true,
            });
        }
    }

    /// Shows the Saved view, the list fetched afresh.
    pub fn show_saved(&mut self) {
        self.pane = Pane::Saved;
        self.thread = None;
        self.split = None;
        self.saved_open = None;
        self.backend.send(Command::LoadSaved);
        self.load_saved_messages();
    }

    /// The Saved view's items, newest first: saved messages, not to-dos.
    pub fn saved_items(&self) -> Vec<&SavedItem> {
        let mut items: Vec<&SavedItem> = self.saved.values().filter(|item| !item.todo).collect();
        items.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.ts.cmp(&a.ts)));
        items
    }

    /// A saved message to show: the loaded copy when its conversation or
    /// thread is here, else the one fetched for the Saved view; `None`
    /// while it comes, `Some(None)` when Slack no longer has it.
    pub fn saved_message(&self, channel: &str, ts: &str) -> Option<Option<&Message>> {
        if let Some(message) = self.find_message(channel, ts) {
            return Some(Some(message));
        }
        self.saved_messages
            .get(&(channel.to_owned(), ts.to_owned()))
            .map(Option::as_ref)
    }

    /// Asks for the saved messages the Saved view lacks, one batch at a
    /// time.
    fn load_saved_messages(&mut self) {
        if self.saved_loading {
            return;
        }
        let missing: Vec<(String, String)> = self
            .saved_items()
            .into_iter()
            .filter(|item| self.saved_message(&item.channel, &item.ts).is_none())
            .map(|item| (item.channel.clone(), item.ts.clone()))
            .collect();
        if !missing.is_empty() {
            self.saved_loading = true;
            self.backend.send(Command::LoadSavedMessages(missing));
        }
    }

    /// Opens a saved message beside the Saved list, as Slack's split view:
    /// its conversation at the message, or its thread for a reply.
    pub fn open_saved(&mut self, channel: &str, ts: &str) {
        self.saved_open = Some((channel.to_owned(), ts.to_owned()));
        self.view.profile = None;
        match self.saved_thread(channel, ts) {
            Some(thread_ts) => {
                self.split = None;
                self.open_thread(channel, &thread_ts);
            }
            None => {
                self.thread = None;
                self.split = Some(channel.to_owned());
                self.load_history(channel);
                self.view.jump.insert(channel.to_owned(), crate::model::ts_seconds(ts));
            }
        }
    }

    /// The thread a saved message belongs to, when it is a reply.
    pub fn saved_thread(&self, channel: &str, ts: &str) -> Option<String> {
        self.saved_message(channel, ts)
            .flatten()
            .filter(|message| message.is_reply())
            .and_then(|message| message.thread_ts.clone())
    }

    /// Shows Drafts & sent, fetched afresh.
    pub fn show_drafts(&mut self) {
        self.pane = Pane::Drafts;
        self.outbox.loading = true;
        self.outbox.sent_loading = true;
        self.backend.send(Command::LoadDrafts);
        self.backend.send(Command::LoadSent { user: self.self_id.clone() });
    }

    /// Opens the conversation (and thread) a draft is for; the Slack draft
    /// `saved` moves into that composer unless it holds text already.
    pub fn open_draft(&mut self, channel: &str, thread_ts: Option<&str>, saved: Option<String>) {
        let key = match thread_ts {
            Some(ts) => format!("{channel}/{ts}"),
            None => channel.to_owned(),
        };
        if let Some(id) = saved {
            self.adopt_draft(&id);
        }
        if let Some(ts) = thread_ts {
            self.open_thread(channel, ts);
        }
        self.view.focus = Some(key);
    }

    /// Deletes a Slack draft or scheduled message.
    pub fn delete_draft(&mut self, id: &str) {
        self.draft_gone(id);
        self.backend.send(Command::DeleteDraft(id.to_owned()));
    }

    /// Loads the Activity feed's `tab`, only unread entries if `unread_only`.
    pub fn load_activity(&mut self, tab: ActivityTab, unread_only: bool) {
        let activity = &mut self.activity;
        if activity.tab != tab || activity.unread_only != unread_only {
            activity.items.clear();
        }
        activity.tab = tab;
        activity.unread_only = unread_only;
        activity.loading = true;
        activity.error = None;
        let known = activity.messages.keys().cloned().collect();
        self.backend.send(Command::LoadActivity { tab, unread_only, known });
    }

    /// Opens an Activity entry's conversation (and thread) at its message,
    /// marking it read.
    pub fn open_activity(&mut self, key: &str) -> Option<(String, String, Option<String>)> {
        let item = self.activity.items.iter_mut().find(|item| item.key == key)?;
        if item.unread {
            item.unread = false;
            self.backend.send(Command::MarkActivityRead {
                key: item.key.clone(),
                kind: item.kind.clone(),
                feed_ts: item.feed_ts.clone(),
            });
        }
        Some((item.channel.clone(), item.ts.clone(), item.reply_thread().map(str::to_owned)))
    }

    /// Fetches a person's full profile for their card.
    pub fn refresh_profile(&self, user: &str) {
        self.backend.send(Command::FetchProfile(user.to_owned()));
    }

    /// Sets your status (`emoji` as `:name:`) until `expiration` (Unix
    /// seconds, 0 for never); empty text and emoji clear it.
    pub fn set_status(&self, text: &str, emoji: &str, expiration: i64) {
        self.backend.send(Command::SetStatus {
            me: self.self_id.clone(),
            text: text.to_owned(),
            emoji: emoji.to_owned(),
            expiration,
        });
    }

    /// The message's reminder (0 for none) when it is in your Saved list.
    pub fn saved_due(&self, channel: &str, ts: &str) -> Option<i64> {
        self.saved.get(&(channel.to_owned(), ts.to_owned())).map(|item| item.due)
    }

    /// Adds a message to your Saved list or takes it out; shown at once.
    pub fn set_saved(&mut self, channel: &str, ts: &str, on: bool) {
        let key = (channel.to_owned(), ts.to_owned());
        if on {
            self.saved.entry(key).or_insert_with(|| SavedItem {
                channel: channel.to_owned(),
                ts: ts.to_owned(),
                due: 0,
                created: chrono::Utc::now().timestamp(),
                todo: false,
            });
        } else {
            self.saved.remove(&key);
            if self.saved_open.as_ref() == Some(&key) {
                self.saved_open = None;
            }
        }
        self.for_message(channel, ts, Message::touch);
        self.backend.send(Command::Save {
            channel: channel.to_owned(),
            ts: ts.to_owned(),
            on,
        });
    }

    /// Saves a message with a reminder at `due` (Unix seconds).
    pub fn remind(&mut self, channel: &str, ts: &str, due: i64) {
        // Slack makes it a to-do, out of the Saved view.
        let item = self
            .saved
            .entry((channel.to_owned(), ts.to_owned()))
            .or_insert_with(|| SavedItem {
                channel: channel.to_owned(),
                ts: ts.to_owned(),
                due,
                created: chrono::Utc::now().timestamp(),
                todo: true,
            });
        item.due = due;
        item.todo = true;
        self.for_message(channel, ts, Message::touch);
        self.backend.send(Command::Remind {
            channel: channel.to_owned(),
            ts: ts.to_owned(),
            due,
        });
    }

    /// Marks `channel` read up to just before `ts`, so that message and
    /// the ones after it are unread again, with the "New" line above it.
    pub fn mark_unread(&mut self, channel: &str, ts: &str) {
        let before = crate::model::ts_before(ts);
        if let Some(conversation) = self.conversation_mut(channel) {
            conversation.last_read = before.clone();
            conversation.has_unreads = true;
        }
        self.view.unread_from.insert(channel.to_owned(), before.clone());
        self.marked.insert(channel.to_owned(), before.clone());
        if self.current.as_deref() == Some(channel) {
            self.held_unread = Some(channel.to_owned());
        }
        self.backend.send(Command::Mark {
            channel: channel.to_owned(),
            ts: before,
        });
    }

    /// Marks `channel` read up to `ts`.
    pub fn mark_read(&mut self, channel: &str, ts: &str) {
        if self.held_unread.as_deref() == Some(channel) {
            self.held_unread = None;
        }
        self.show_read(channel, ts);
        self.marked.insert(channel.to_owned(), ts.to_owned());
        self.backend.send(Command::Mark {
            channel: channel.to_owned(),
            ts: ts.to_owned(),
        });
    }

    fn show_read(&mut self, channel: &str, ts: &str) {
        if let Some(conversation) = self.conversation_mut(channel) {
            ts.clone_into(&mut conversation.last_read);
            conversation.has_unreads = false;
            conversation.mentions = 0;
        }
    }

    /// Marks a thread's replies read up to `ts`.
    pub fn mark_thread_read(&mut self, channel: &str, thread_ts: &str, ts: &str) {
        if let Some(item) = self.followed.items.iter_mut().find(|item| item.channel == channel && item.ts == thread_ts) {
            self.followed.unread = self.followed.unread.saturating_sub(item.unread);
            item.unread = 0;
        }
        self.backend.send(Command::MarkThread {
            channel: channel.to_owned(),
            thread_ts: thread_ts.to_owned(),
            ts: ts.to_owned(),
            read: true,
        });
    }

    /// Marks a thread's reply at `ts` and those after it unread.
    pub fn mark_thread_unread(&mut self, channel: &str, thread_ts: &str, ts: &str) {
        let key = (channel.to_owned(), thread_ts.to_owned());
        let replies = self.threads.get(&key).map_or(0, |thread| {
            thread.messages.iter().filter(|m| m.ts != thread_ts && m.time() >= crate::model::ts_seconds(ts)).count() as u32
        });
        if let Some(item) = self.followed.items.iter_mut().find(|item| item.channel == channel && item.ts == thread_ts) {
            self.followed.unread = self.followed.unread.saturating_sub(item.unread) + replies;
            item.unread = replies;
        }
        self.backend.send(Command::MarkThread {
            channel: key.0,
            thread_ts: key.1,
            ts: ts.to_owned(),
            read: false,
        });
    }

    /// Whether you are notified of the replies to the thread at
    /// `thread_ts`, as its parent says.
    pub fn thread_subscribed(&self, channel: &str, thread_ts: &str) -> bool {
        let thread = self.threads.get(&(channel.to_owned(), thread_ts.to_owned()));
        thread
            .and_then(|thread| thread.messages.iter().find(|m| m.ts == thread_ts))
            .or_else(|| self.histories.get(channel)?.messages.iter().find(|m| m.ts == thread_ts))
            .and_then(|parent| parent.subscribed)
            .unwrap_or(false)
    }

    /// Turns notifications for a thread's replies on or off; shown at once.
    pub fn set_thread_subscription(&mut self, channel: &str, thread_ts: &str, on: bool) {
        self.for_message(channel, thread_ts, |parent| parent.subscribed = Some(on));
        self.backend.send(Command::SubscribeThread {
            channel: channel.to_owned(),
            thread_ts: thread_ts.to_owned(),
            on,
        });
    }

    /// Forwards a message or a file; the Forward dialog waits for Slack's
    /// answer.
    pub fn forward(&mut self, what: Forwarding, to: Recipient, text: &str) {
        // A person's DM, when it is open already, is the conversation.
        let to = match to {
            Recipient::Person(user) => match self.conversation_with(std::slice::from_ref(&user)) {
                Some(conversation) => Recipient::Conversation(conversation.id.clone()),
                None => Recipient::Person(user),
            },
            to => to,
        };
        let text = text.trim().to_owned();
        self.backend.send(match what {
            Forwarding::Message { channel, ts } => Command::Forward { channel, ts, to, text },
            Forwarding::File(file) => {
                let is_custom = |name: &str| self.emoji.contains_key(name);
                let note = (!text.is_empty()).then(|| crate::richtext::to_blocks(&text, &[], &is_custom));
                Command::ShareFile { file: file.id, to, note }
            }
        });
    }

    /// The copies of a file in the messages.
    fn shared_copies(&mut self, id: &str) -> impl Iterator<Item = &mut FileInfo> {
        let threads = self.threads.values_mut().flat_map(|thread| &mut thread.messages);
        let messages = self.histories.values_mut().flat_map(|history| &mut history.messages).chain(threads);
        messages.flat_map(|message| &mut message.files).filter(move |file| file.id == id)
    }

    /// A file as Slack has it now.
    fn file_changed(&mut self, file: &FileInfo) {
        self.shared_copies(&file.id).for_each(|old| *old = file.clone());
        let listed = self.files.files.iter_mut().chain(&mut self.view.recent_files);
        listed.filter(|old| old.id == file.id).for_each(|old| *old = file.clone());
        if let Some(viewer) = self.view.viewer.as_mut().filter(|viewer| viewer.file.id == file.id) {
            viewer.file = file.clone();
        }
        if let Some(dialog) = &mut self.view.file_dialog
            && dialog.file.id == file.id
        {
            dialog.file = file.clone();
        }
        if let Some(starred) = &mut self.files.starred {
            starred.retain(|old| old.id != file.id);
            if file.starred {
                starred.insert(0, file.clone());
            }
        }
    }

    fn file_deleted(&mut self, id: &str) {
        self.shared_copies(id).for_each(|file| file.deleted = true);
        self.files.files.retain(|file| file.id != id);
        self.view.recent_files.retain(|file| file.id != id);
        if let Some(starred) = &mut self.files.starred {
            starred.retain(|file| file.id != id);
        }
        self.view.viewer.take_if(|viewer| viewer.file.id == id);
        self.player.take_if(|player| player.file == id);
        self.preview.take_if(|preview| preview.player.file == id);
    }

    /// Fetches a channel's members again (its details were opened).
    pub fn refresh_members(&mut self, channel: &str) {
        self.requested_members.insert(channel.to_owned());
        self.backend.send(Command::FetchMembers(channel.to_owned()));
    }

    /// A conversation's history arrived (`ok`) or failed: the next one may
    /// be fetched ahead. A failed fetch ahead (Slack's rate limit, say)
    /// ends the fetching ahead.
    fn prefetched(&mut self, channel: &str, ok: bool) {
        if self.prefetching.as_deref() == Some(channel) {
            self.prefetching = None;
            if !ok {
                self.prefetch.clear();
            }
        }
        self.prefetch_next();
    }

    /// The message at `ts` when its conversation or a thread of it is here.
    fn find_message(&self, channel: &str, ts: &str) -> Option<&Message> {
        let in_history = self
            .histories
            .get(channel)
            .and_then(|history| history.messages.iter().find(|m| m.ts == ts));
        in_history.or_else(|| {
            self.threads
                .iter()
                .filter(|((thread_channel, _), _)| thread_channel == channel)
                .find_map(|(_, thread)| thread.messages.iter().find(|m| m.ts == ts))
        })
    }

    fn for_message(&mut self, channel: &str, ts: &str, mut f: impl FnMut(&mut Message)) {
        if let Some(history) = self.histories.get_mut(channel)
            && let Some(message) = history.messages.iter_mut().find(|m| m.ts == ts)
        {
            f(message);
        }
        for ((thread_channel, _), thread) in &mut self.threads {
            if thread_channel == channel
                && let Some(message) = thread.messages.iter_mut().find(|m| m.ts == ts)
            {
                f(message);
            }
        }
    }

    fn apply_reaction(&mut self, channel: &str, ts: &str, name: &str, user: &str, added: bool) {
        self.for_message(channel, ts, |message| {
            match message.reactions.iter().position(|r| r.name == name) {
                Some(index) => {
                    let reaction = &mut message.reactions[index];
                    let has = reaction.users.iter().any(|u| u == user);
                    if added && !has {
                        reaction.users.push(user.to_owned());
                        reaction.count += 1;
                    } else if !added && has {
                        reaction.users.retain(|u| u != user);
                        reaction.count = reaction.count.saturating_sub(1);
                        if reaction.count == 0 {
                            message.reactions.remove(index);
                        }
                    }
                }
                None if added => message.reactions.push(crate::model::Reaction {
                    name: name.to_owned(),
                    count: 1,
                    users: vec![user.to_owned()],
                }),
                None => {}
            }
            message.touch();
        });
    }

    // --- Events

    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let events: Vec<Event> = self.backend.poll().collect();
        let changed = !events.is_empty();
        for event in events {
            self.apply(event, ctx);
        }
        self.tick_huddles(ctx);
        changed
    }

    /// Keeps a conversation Slack told about: a new one, or one here that
    /// is open again.
    pub fn keep_conversation(&mut self, conversation: Conversation) {
        match self.conversation_mut(&conversation.id) {
            Some(existing) => existing.is_open = true,
            None => self.conversations.push(conversation),
        }
    }

    pub fn apply(&mut self, event: Event, ctx: &egui::Context) {
        match event {
            Event::Booted(boot) => {
                let boot = *boot;
                self.self_id = boot.self_id;
                self.standing = boot.standing;
                self.team = boot.team;
                self.conversations = boot.conversations;
                for user in boot.users {
                    self.users.insert(user.id.clone(), user);
                }
                for count in boot.counts {
                    if let Some(conversation) = self.conversation_mut(&count.id) {
                        conversation.last_read = count.last_read;
                        conversation.latest = count.latest;
                        conversation.has_unreads = count.has_unreads;
                        conversation.mentions = count.mentions;
                    }
                }
                self.sections = boot.sections;
                self.starred = boot.starred;
                self.my_groups = boot.my_groups.into_iter().collect();
                self.mute_sounds = boot.mute_sounds;
                self.theme = boot.theme;
                self.followed.loading = true;
                self.backend.send(Command::LoadThreads);
                self.backend.send(Command::LoadSaved);
                self.backend.send(Command::LoadDrafts);
                self.backend.send(Command::LoadCommands);
                self.notify = boot.notify;
                self.status = Status::Ready;
                // Keep the saved credentials in step with the workspace.
                let mut creds = self.creds.clone();
                creds.team_id = self.team.id.clone();
                creds.team_name = self.team.name.clone();
                creds.domain = self.team.domain.clone();
                creds.user_id = Some(self.self_id.clone());
                creds.icon = self.team.icon.clone();
                if creds != self.creds {
                    self.creds = creds;
                    if let Err(error) = crate::auth::upsert(std::slice::from_ref(&self.creds)) {
                        log::warn!("saving workspace: {error:#}");
                    }
                }
                if let Some(current) = self.current.clone() {
                    self.load_posting(&current);
                } else {
                    let first = self
                        .conversations
                        .iter()
                        .find(|c| c.is_general)
                        .or_else(|| self.conversations.iter().find(|c| c.is_channel() && c.is_member))
                        .map(|c| c.id.clone());
                    if let Some(first) = first {
                        self.open(&first);
                    }
                }
                self.plan_prefetch();
            }
            Event::BootFailed { error, auth } => self.status = Status::Failed { error, auth },
            Event::Emoji(map) => self.emoji = map,
            Event::EmojiPrefs(prefs) => self.emoji_prefs = prefs,
            Event::History {
                channel,
                messages,
                has_more,
                older,
            } => {
                let history = self.histories.entry(channel.clone()).or_default();
                history.loading = false;
                history.error = None;
                if older {
                    let mut merged = messages;
                    merged.retain(|m| !m.is_reply() || m.subtype.as_deref() == Some("thread_broadcast"));
                    merged.extend(std::mem::take(&mut history.messages));
                    history.messages = merged;
                    history.has_more = has_more;
                    self.view.prepended.insert(channel.clone());
                } else {
                    if !history.loaded {
                        history.has_more = has_more;
                    }
                    history.loaded = true;
                    for message in messages {
                        match history.messages.iter().position(|m| m.ts == message.ts) {
                            Some(index) => history.messages[index].replace_with(message),
                            None => history.messages.push(message),
                        }
                    }
                    history.messages.sort_by(|a, b| a.time().total_cmp(&b.time()));
                }
                self.note_people(&channel);
                self.note_huddle(&channel);
                self.prefetched(&channel, true);
            }
            Event::HistoryFailed { channel, error } => {
                let history = self.histories.entry(channel.clone()).or_default();
                history.loading = false;
                history.error = Some(error);
                self.prefetched(&channel, false);
            }
            Event::Replies {
                channel,
                thread_ts,
                messages,
            } => {
                let thread = self.threads.entry((channel.clone(), thread_ts.clone())).or_default();
                thread.loading = false;
                let pending: Vec<Message> = thread.messages.drain(..).filter(|m| m.pending).collect();
                thread.messages = messages;
                for message in pending {
                    if !thread.messages.iter().any(|m| m.client_msg_id == message.client_msg_id) {
                        thread.messages.push(message);
                    }
                }
                let ids: Vec<String> = thread
                    .messages
                    .iter()
                    .flat_map(|m| m.user.clone())
                    .collect();
                for id in ids {
                    self.user(&id);
                }
            }
            Event::Users(users) => {
                for user in users {
                    self.users.insert(user.id.clone(), user);
                }
            }
            Event::Profile { user, profile } => {
                self.profiles.insert(user, profile);
            }
            Event::Bots(bots) => {
                for (id, bot) in bots {
                    self.bots.insert(id, bot);
                }
            }
            Event::Conversation(conversation) => {
                match self.conversation_mut(&conversation.id) {
                    Some(existing) => {
                        existing.name = conversation.name;
                        existing.topic = conversation.topic;
                        existing.purpose = conversation.purpose;
                        self.posting_told(&conversation.id, conversation.posting);
                    }
                    None => self.conversations.push(conversation),
                }
            }
            Event::Opened(conversation) => {
                let id = conversation.id.clone();
                self.keep_conversation(conversation);
                self.open(&id);
                if let Some(first) = self.pending_message.take() {
                    if self.conversation_with(&first.users).is_some_and(|c| c.id == id) {
                        self.deliver(&id, first);
                    } else {
                        self.pending_message = Some(first);
                    }
                }
                self.view.focus = Some(id);
            }
            Event::Created(conversation) => {
                let id = conversation.id.clone();
                if self.conversation(&id).is_none() {
                    self.conversations.push(conversation);
                }
                self.creating = Creating::default();
                self.view.modal = None;
                self.open(&id);
                self.view.focus = Some(id);
            }
            Event::CreateFailed(error) => {
                self.creating.busy = false;
                self.creating.error = Some(error);
            }
            Event::Channels {
                query,
                page,
                pages,
                items,
            } => {
                let directory = &mut self.directory;
                if query == directory.query {
                    if page <= 1 {
                        directory.items = items;
                    } else {
                        directory.items.extend(items);
                    }
                    directory.page = page;
                    directory.pages = pages;
                    directory.loading = false;
                }
            }
            Event::Everyone { users, more } => {
                self.everyone.ids.extend(users.iter().map(|user| user.id.clone()));
                for user in users {
                    self.users.insert(user.id.clone(), user);
                }
                if !more {
                    let users = &self.users;
                    self.everyone
                        .ids
                        .sort_by_cached_key(|id| users.get(id).map(|user| user.label().to_lowercase()));
                    self.everyone.loading = false;
                    self.everyone.loaded = true;
                }
            }
            Event::UserGroups(mut items) => {
                items.sort_by_cached_key(|group| group.name.to_lowercase());
                self.groups = Groups { items, loading: false };
            }
            Event::People { query, users } => {
                if query == self.people.0 {
                    self.people.1 = users.iter().map(|user| user.id.clone()).collect();
                }
                for user in users {
                    self.users.insert(user.id.clone(), user);
                }
            }
            Event::SearchResults {
                query,
                page,
                pages,
                total,
                hits,
            } => {
                let results = &mut self.results;
                if query == results.query {
                    for hit in &hits {
                        if let Some(user) = hit.message.user.as_deref() {
                            self.wanted_users.borrow_mut().insert(user.to_owned());
                        }
                    }
                    results.hits.extend(hits);
                    results.page = page;
                    results.pages = pages;
                    results.total = total;
                    results.loading = false;
                }
            }
            Event::Activity { tab, unread_only, items } => {
                let activity = &mut self.activity;
                if tab == activity.tab && unread_only == activity.unread_only {
                    activity.items = items;
                    for item in &mut activity.items {
                        let key = (item.channel.clone(), item.ts.clone());
                        match &item.message {
                            Some(message) => {
                                activity.messages.insert(key, message.clone());
                            }
                            None => item.message = activity.messages.get(&key).cloned(),
                        }
                    }
                    activity.loading = false;
                }
            }
            Event::ActivityFailed { tab, unread_only, error } => {
                let activity = &mut self.activity;
                if tab == activity.tab && unread_only == activity.unread_only {
                    activity.loading = false;
                    activity.error = Some(error);
                }
            }
            Event::SearchFailed { query, error } => {
                if query == self.results.query {
                    self.results.loading = false;
                    self.results.error = Some(error);
                }
            }
            Event::Files { query, page, pages, files } => {
                let list = &mut self.files;
                if query == list.query {
                    if page == 1 {
                        list.files = files;
                    } else {
                        list.files.extend(files);
                    }
                    list.page = page;
                    list.pages = pages;
                    list.loading = false;
                }
            }
            Event::FilesFailed { query, error } => {
                if query == self.files.query {
                    self.files.loading = false;
                    self.files.error = Some(error);
                }
            }
            Event::StarredFiles(files) => self.files.starred = Some(files),
            Event::Members { channel, count, members } => {
                self.members.insert(channel, Members { count, ids: members });
            }
            Event::Sent {
                channel,
                client_msg_id,
                message,
            } => self.confirm(&channel, &client_msg_id, message),
            Event::SendFailed {
                channel,
                client_msg_id,
                error,
            } => {
                let key = Some(client_msg_id);
                if let Some(history) = self.histories.get_mut(&channel) {
                    for message in history.messages.iter_mut().filter(|m| m.client_msg_id == key) {
                        message.pending = false;
                        message.failed = true;
                        message.touch();
                    }
                }
                for thread in self.threads.values_mut() {
                    for message in thread.messages.iter_mut().filter(|m| m.client_msg_id == key) {
                        message.pending = false;
                        message.failed = true;
                        message.touch();
                    }
                }
                self.toast(format!("Message not sent: {error}"), ctx);
            }
            Event::Rtm(rtm) => self.apply_rtm(rtm, ctx),
            Event::Connection(state) => {
                if state == ConnState::Offline {
                    self.was_offline = true;
                }
                if state == ConnState::Connected && self.was_offline {
                    self.was_offline = false;
                    // Drafts written elsewhere meanwhile.
                    self.backend.send(Command::LoadDrafts);
                    self.reload_shelves();
                    // Catch up on what arrived while we were away: the
                    // conversation on screen now, the others once opened.
                    for (channel, history) in &mut self.histories {
                        if !history.loaded {
                            continue;
                        }
                        if Some(channel) == self.current.as_ref() {
                            history.loading = true;
                            self.backend.send(Command::LoadHistory {
                                channel: channel.clone(),
                                before: None,
                            });
                        } else {
                            history.stale = true;
                        }
                    }
                }
                if state == ConnState::Connected {
                    self.subscribed.clear();
                }
                self.conn = state;
            }
            Event::Error(error) => self.toast(error, ctx),
            Event::HuddleOpened { channel, room } => self.huddle_opened(&channel, room, ctx),
            Event::Staged { key, files } => {
                show_previews(&files, ctx);
                self.staged.entry(key.clone()).or_default().extend(files);
                self.view.focus = Some(key);
            }
            Event::UploadProgress {
                client_msg_id,
                sent,
                total,
            } => {
                if let Some(sending) = self.uploads.get_mut(&client_msg_id) {
                    sending.sent = sent;
                    sending.total = total;
                }
            }
            Event::Uploaded { client_msg_id, file_ids } => {
                if let Some(sending) = self.uploads.get_mut(&client_msg_id) {
                    sending.sent = sending.total;
                    sending.file_ids = file_ids;
                }
                // The socket may have brought the message already.
                self.finish_uploads(ctx);
            }
            Event::UploadFailed { client_msg_id, error } => {
                if let Some(sending) = self.uploads.remove(&client_msg_id) {
                    self.remove_local(&sending.channel, &client_msg_id);
                    match sending.key {
                        // The files and the text go back to their composer.
                        Some(key) => {
                            let staged = self.staged.entry(key.clone()).or_default();
                            let later = std::mem::replace(staged, sending.files);
                            staged.extend(later);
                            let draft = self.view.draft(&key);
                            if draft.text.trim().is_empty() {
                                draft.text = sending.text;
                            }
                        }
                        None => forget_previews(&sending.files, ctx),
                    }
                }
                self.toast(format!("Upload failed: {error}"), ctx);
            }
            // Only ever asked for, never shown.
            Event::Downloaded { .. } => {}
            Event::FileSaved(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                self.toast(format!("{name} is in your Downloads folder"), ctx);
            }
            Event::File(file) => self.file_changed(&file),
            Event::FileDeleted(id) => {
                self.file_deleted(&id);
                self.toast("File deleted".to_owned(), ctx);
            }
            Event::Threads { threads, unread } => {
                self.followed.loading = false;
                self.followed.loaded = true;
                self.followed.unread = unread;
                let items = threads.into_iter().map(|thread| self.follow(thread)).collect();
                self.followed.items = items;
                if self.pane == Pane::Threads {
                    self.read_followed();
                }
            }
            Event::Drafts(drafts) => {
                self.take_drafts(&drafts);
                self.outbox.drafts = drafts;
                self.outbox.loading = false;
            }
            Event::DraftSaved { key, draft } => self.draft_saved(&key, draft),
            Event::DraftNotSaved { key, error } => self.draft_not_saved(&key, &error),
            Event::Scheduled(draft) => self.message_scheduled(*draft, ctx),
            Event::Pins { channel, pins } => {
                self.pins.insert(channel, pins);
            }
            Event::Pinned { channel, ts, by } => self.pin_changed(&channel, &ts, by),
            Event::Sections(sections) => self.sections = sections,
            Event::Home { channel, home } => {
                self.homes.insert(channel, *home);
            }
            Event::Bookmarks { channel, bookmarks } => {
                self.bookmarks.insert(channel, bookmarks);
            }
            Event::NotScheduled { request, error } => self.not_scheduled(*request, &error, ctx),
            Event::SentMessages(hits) => {
                self.outbox.sent = hits;
                self.outbox.sent_loading = false;
            }
            Event::ListingFailed { listing, error } => {
                match listing {
                    Listing::Threads => self.followed.loading = false,
                    Listing::Drafts => self.outbox.loading = false,
                    Listing::Sent => self.outbox.sent_loading = false,
                    Listing::Channels => self.directory.loading = false,
                    Listing::People => self.everyone.loading = false,
                    Listing::Groups => {
                        self.groups.loading = false;
                        // Asked for a mention's name, not by the person.
                        if self.pane != Pane::Directory {
                            return;
                        }
                    }
                }
                self.toast(error, ctx);
            }
            Event::Saved(items) => {
                let fresh: HashMap<(String, String), SavedItem> = items
                    .into_iter()
                    .map(|item| ((item.channel.clone(), item.ts.clone()), item))
                    .collect();
                // The messages whose marker comes or goes measure again.
                let changed: Vec<(String, String)> = fresh
                    .iter()
                    .filter(|(key, item)| self.saved.get(*key).map(|old| old.due) != Some(item.due))
                    .map(|(key, _)| key.clone())
                    .chain(self.saved.keys().filter(|key| !fresh.contains_key(*key)).cloned())
                    .collect();
                self.saved = fresh;
                for (channel, ts) in changed {
                    self.for_message(&channel, &ts, Message::touch);
                }
                if self.pane == Pane::Saved {
                    self.load_saved_messages();
                }
            }
            Event::SavedMessages(found) => {
                self.saved_loading = false;
                self.saved_messages.extend(found);
                if self.pane == Pane::Saved {
                    self.load_saved_messages();
                }
            }
            Event::Forwarded(channel) => {
                let file = matches!(self.view.forward.take(), Some(form) if matches!(form.what, Forwarding::File(_)));
                let done = if file { "File shared" } else { "Message forwarded" };
                let text = match self.conversation(&channel) {
                    Some(conversation) if conversation.is_channel() => format!("{done} to #{}", conversation.name),
                    Some(conversation) => format!("{done} to {}", self.title(conversation)),
                    None => {
                        self.backend.send(Command::FetchConversation(channel));
                        done.to_owned()
                    }
                };
                self.toast(text, ctx);
            }
            Event::ForwardFailed(error) => {
                let mut what = "message";
                if let Some(form) = &mut self.view.forward {
                    form.sending = false;
                    if matches!(form.what, Forwarding::File(_)) {
                        what = "file";
                    }
                }
                self.toast(format!("Couldn't forward the {what}: {error}"), ctx);
            }
            Event::Acted { key } => {
                self.apps.acting.remove(&key);
            }
            Event::Suggestions { key, query, options } => self.suggested(&key, &query, options),
            Event::Triggers { asked, found } => self.triggers_loaded(&asked, found),
            Event::Commands(commands, shortcuts) => {
                self.commands = commands;
                self.shortcuts = shortcuts;
            }
            Event::CommandRan { channel, thread_ts, text, reply } => {
                self.command_ran(&channel, thread_ts.as_deref(), &text, reply, ctx);
            }
            Event::Form(view) => self.form_loaded(*view, ctx),
            Event::Answered { id, answer } => self.form_answered(&id, answer, ctx),
        }
    }

    /// Keeps a followed thread's messages with the open threads', merged
    /// into what is there already.
    fn follow(&mut self, thread: FollowedThread) -> Followed {
        for user in thread.root.reply_users.iter().chain(&thread.root.user) {
            self.user(user);
        }
        let ts = thread.root.ts.clone();
        let entry = self.threads.entry((thread.channel.clone(), ts.clone())).or_default();
        for message in std::iter::once(thread.root).chain(thread.replies) {
            insert(&mut entry.messages, message);
        }
        Followed {
            channel: thread.channel,
            ts,
            unread: thread.unread,
        }
    }

    /// A new reply: its followed thread moves to the top and counts it
    /// unread, or the list is fetched again when the reply may have made
    /// a thread followed (ours, or one under our message).
    fn followed_reply(&mut self, channel: &str, thread_ts: &str, ts: &str, from_me: bool, focused: bool) {
        let key = (channel.to_owned(), thread_ts.to_owned());
        let Some(index) = self.followed.items.iter().position(|item| item.channel == channel && item.ts == thread_ts)
        else {
            let root_mine = self
                .threads
                .get(&key)
                .and_then(|thread| thread.messages.first())
                .or_else(|| self.histories.get(channel)?.messages.iter().find(|m| m.ts == thread_ts))
                .is_some_and(|root| root.user.as_deref() == Some(self.self_id.as_str()));
            if self.followed.loaded && !self.followed.loading && (from_me || root_mine) {
                self.followed.loading = true;
                self.backend.send(Command::LoadThreads);
            }
            return;
        };
        let item = self.followed.items.remove(index);
        self.followed.items.insert(0, item);
        if from_me {
            return;
        }
        self.followed.items[0].unread += 1;
        if self.pane == Pane::Threads && focused {
            self.backend.send(Command::MarkThread {
                channel: key.0,
                thread_ts: key.1,
                ts: ts.to_owned(),
                read: true,
            });
        } else {
            self.followed.unread += 1;
        }
    }

    /// Keeps the channel browser and the member counts in step with a join
    /// or leave (ours arrives twice: as the answer and over the socket).
    fn membership_changed(&mut self, channel: &str, member: bool) {
        if let Some(item) = self.directory.items.iter_mut().find(|item| item.id == channel)
            && item.is_member != member
        {
            item.is_member = member;
            item.members = if member { item.members + 1 } else { item.members.saturating_sub(1) };
        }
        self.members.remove(channel);
        self.requested_members.remove(channel);
    }

    pub fn toast(&mut self, text: String, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.toast = Some((text, now + 6.0));
    }

    /// Replaces our greyed copy with what Slack stored.
    fn confirm(&mut self, channel: &str, client_msg_id: &str, message: Message) {
        let key = Some(client_msg_id.to_owned());
        let replace = |messages: &mut Vec<Message>, message: &Message| {
            let duplicate = messages.iter().any(|m| m.ts == message.ts && !m.pending);
            if let Some(index) = messages.iter().position(|m| m.client_msg_id == key && m.pending) {
                if duplicate {
                    messages.remove(index);
                } else {
                    messages[index].replace_with(message.clone());
                }
            }
        };
        if let Some(history) = self.histories.get_mut(channel) {
            replace(&mut history.messages, &message);
        }
        if let Some(thread_ts) = message.thread_ts.as_deref()
            && let Some(thread) = self.threads.get_mut(&(channel.to_owned(), thread_ts.to_owned()))
        {
            replace(&mut thread.messages, &message);
        }
    }

    fn apply_rtm(&mut self, rtm: Rtm, ctx: &egui::Context) {
        match rtm {
            Rtm::Message { channel, message } if message.ephemeral => self.show_ephemeral(&channel, message),
            Rtm::Message { channel, message } => {
                if let Some(typists) = self.typing.get_mut(&channel) {
                    typists.retain(|t| Some(&t.user) != message.user.as_ref());
                }
                if let Some(user) = message.user.as_deref() {
                    self.user(user);
                }
                let from_me = message.user.as_deref() == Some(self.self_id.as_str());
                let reply = message.is_reply();
                let broadcast = message.subtype.as_deref() == Some("thread_broadcast");
                let viewing = self.current.as_deref() == Some(channel.as_str()) && ctx.input(|i| i.focused);
                let mentions = self.mentions_me(&message);
                self.consider_notifying(&channel, &message, ctx.input(|i| i.focused));
                if let Some(conversation) = self.conversation_mut(&channel) {
                    if !reply || broadcast {
                        conversation.latest = message.ts.clone();
                        if !from_me && !viewing {
                            conversation.has_unreads = true;
                            if conversation.is_dm() || mentions {
                                conversation.mentions += 1;
                            }
                        }
                        if conversation.is_dm() {
                            conversation.is_open = true;
                        }
                    }
                } else {
                    self.backend.send(Command::FetchConversation(channel.clone()));
                }
                if let Some(thread_ts) = message.thread_ts.as_deref()
                    && let Some(thread) = self.threads.get_mut(&(channel.clone(), thread_ts.to_owned()))
                {
                    insert(&mut thread.messages, message.clone());
                }
                if reply && let Some(thread_ts) = message.thread_ts.clone() {
                    let focused = ctx.input(|i| i.focused);
                    self.followed_reply(&channel, &thread_ts, &message.ts, from_me, focused);
                }
                if (!reply || broadcast)
                    && let Some(history) = self.histories.get_mut(&channel)
                    && history.loaded
                {
                    insert(&mut history.messages, message);
                }
                if !self.uploads.is_empty() {
                    self.finish_uploads(ctx);
                }
            }
            Rtm::Changed { channel, message } => {
                if let Some(huddle) = message.huddle.as_deref() {
                    self.huddle_changed(&channel, huddle.clone());
                }
                let ts = message.ts.clone();
                self.for_message(&channel, &ts, |existing| existing.replace_with(message.clone()));
            }
            Rtm::Deleted { channel, ts } => {
                if let Some(history) = self.histories.get_mut(&channel) {
                    history.messages.retain(|m| m.ts != ts);
                }
                for ((thread_channel, _), thread) in &mut self.threads {
                    if *thread_channel == channel {
                        thread.messages.retain(|m| m.ts != ts);
                    }
                }
            }
            Rtm::Replied { channel, parent } => {
                let ts = parent.ts.clone();
                self.for_message(&channel, &ts, |existing| {
                    existing.reply_count = parent.reply_count;
                    existing.reply_users = parent.reply_users.clone();
                    existing.latest_reply = parent.latest_reply.clone();
                    existing.thread_ts = parent.thread_ts.clone();
                    existing.touch();
                });
            }
            Rtm::Reaction {
                channel,
                ts,
                name,
                user,
                added,
            } => {
                // Our own reactions were applied when clicked.
                if user != self.self_id {
                    self.apply_reaction(&channel, &ts, &name, &user, added);
                }
            }
            Rtm::Marked {
                channel,
                ts,
                unread,
                mentions,
            } => {
                if let Some(conversation) = self.conversation_mut(&channel) {
                    conversation.last_read = ts;
                    conversation.has_unreads = unread > 0;
                    conversation.mentions = mentions;
                }
            }
            Rtm::Typing {
                channel,
                thread_ts,
                user,
            } => {
                let until = ctx.input(|i| i.time) + 6.0;
                let typists = self.typing.entry(channel).or_default();
                typists.retain(|t| t.user != user || t.thread_ts != thread_ts);
                typists.push(Typist { user, thread_ts, until });
                ctx.request_repaint_after(std::time::Duration::from_secs(7));
            }
            Rtm::Presence { users, active } => {
                for user in users {
                    if active {
                        self.active.insert(user);
                    } else {
                        self.active.remove(&user);
                    }
                }
            }
            Rtm::UserChange(user) => {
                self.users.insert(user.id.clone(), user);
            }
            Rtm::Joined(conversation) => {
                self.membership_changed(&conversation.id, true);
                match self.conversation_mut(&conversation.id) {
                    Some(existing) => {
                        existing.is_member = true;
                        existing.is_open = true;
                    }
                    None => self.conversations.push(conversation),
                }
            }
            Rtm::Left(channel) => {
                self.membership_changed(&channel, false);
                if let Some(conversation) = self.conversation_mut(&channel) {
                    conversation.is_member = false;
                    conversation.is_open = false;
                }
            }
            Rtm::Posting { channel, posting } => self.posting_changed(&channel, posting),
            Rtm::Renamed { channel, name } => {
                if let Some(conversation) = self.conversation_mut(&channel) {
                    conversation.name = name;
                }
            }
            Rtm::Opened(channel) => {
                if let Some(conversation) = self.conversation_mut(&channel) {
                    conversation.is_open = true;
                } else {
                    self.backend.send(Command::FetchConversation(channel));
                }
            }
            Rtm::Closed(channel) => {
                if let Some(conversation) = self.conversation_mut(&channel) {
                    conversation.is_open = false;
                }
            }
            Rtm::NotifyPrefs(prefs) => self.notify = prefs,
            Rtm::Pref { name, value } => match name.as_str() {
                "mute_sounds" => self.mute_sounds = value.as_bool() == Some(true) || value == "true",
                "ia_theme" => self.theme = value.as_str().unwrap_or_default().to_owned(),
                _ => {}
            },
            Rtm::Dnd(dnd) => self.dnd = dnd,
            Rtm::Draft(draft) => {
                self.take_draft(&draft);
                self.keep_listed(draft);
            }
            Rtm::DraftGone(id) => self.draft_gone(&id),
            Rtm::Pinned { channel, ts, by } => self.pin_changed(&channel, &ts, by),
            Rtm::Bookmarks(channel) => self.bookmarks_changed(channel),
            Rtm::SectionsChanged => self.backend.send(Command::LoadSections),
            Rtm::Huddle { channel, huddle } => self.huddle_changed(&channel, huddle),
            Rtm::HuddleInvite { channel, from } => self.huddle_invite(&channel, &from),
            Rtm::HuddleUninvite(channel) => self.huddle_uninvite(&channel),
            Rtm::MembersChanged(channel) => {
                if self.members.contains_key(&channel) {
                    self.refresh_members(&channel);
                }
            }
            Rtm::Archived { channel, on } => {
                if let Some(conversation) = self.conversation_mut(&channel) {
                    conversation.is_archived = on;
                }
                if let Some(item) = self.directory.items.iter_mut().find(|item| item.id == channel) {
                    item.archived = on;
                }
            }
            Rtm::MyGroup { id, member } => {
                if member {
                    self.my_groups.insert(id);
                } else {
                    self.my_groups.remove(&id);
                }
            }
            Rtm::ViewOpened { id, token, view } => self.form_opened(id, &token, view.map(|view| *view), false, ctx),
            Rtm::ViewUpdated { id, view } => self.form_updated(id, view.map(|view| *view), ctx),
            Rtm::HomeOpened(channel) => self.backend.send(Command::LoadHome(channel)),
            Rtm::DialogOpened { id, token } => self.form_opened(id, &token, None, true, ctx),
            Rtm::AppsChanged => self.backend.send(Command::LoadCommands),
        }
    }

    /// Asks for the people a channel's messages name.
    fn note_people(&self, channel: &str) {
        let Some(history) = self.histories.get(channel) else { return };
        for message in &history.messages {
            if let Some(user) = message.user.as_deref() {
                self.user(user);
            } else if message.bot.is_none()
                && let Some(bot) = message.bot_id.as_deref()
            {
                self.bot(bot);
            }
            for user in message.reply_users.iter().take(5) {
                self.user(user);
            }
        }
    }

    /// Once per frame: marks the open channel read, and fetches the people
    /// and bots the frame needed.
    pub fn tick(&mut self, focused: bool) {
        if self.status != Status::Ready {
            return;
        }
        // Another tab open, its messages aren't seen.
        if focused
            && self.view.tab.is_none()
            && let Some(channel) = self.current.clone()
            && self.held_unread.as_ref() != Some(&channel)
            && let Some(latest) = self
                .histories
                .get(&channel)
                .filter(|h| h.loaded)
                .and_then(|h| h.messages.iter().rev().find(|m| !m.pending))
                .map(|m| m.ts.clone())
            && let Some(conversation) = self.conversation(&channel)
        {
            let behind = crate::model::ts_seconds(&conversation.last_read) < crate::model::ts_seconds(&latest);
            if behind || conversation.has_unreads || conversation.mentions > 0 {
                if self.marked.get(&channel) == Some(&latest) {
                    self.show_read(&channel, &latest);
                } else {
                    self.mark_read(&channel, &latest);
                }
            }
        }

        let wanted: Vec<String> = self
            .wanted_users
            .borrow_mut()
            .drain()
            .filter(|id| !self.users.contains_key(id) && !self.requested_users.contains(id))
            .collect();
        if !wanted.is_empty() {
            self.requested_users.extend(wanted.iter().cloned());
            self.backend.send(Command::FetchUsers(wanted));
        }
        let bots: Vec<String> = self
            .wanted_bots
            .borrow_mut()
            .drain()
            .filter(|id| !self.bots.contains_key(id) && !self.requested_bots.contains(id))
            .collect();
        if !bots.is_empty() {
            self.requested_bots.extend(bots.iter().cloned());
            self.backend.send(Command::FetchBots(bots));
        }
        let groups: Vec<String> = self
            .wanted_groups
            .borrow_mut()
            .drain()
            .filter(|id| !self.requested_groups.contains(id))
            .collect();
        if !groups.is_empty() {
            self.requested_groups.extend(groups);
            self.load_groups();
        }
        let channels: Vec<String> = self
            .wanted_members
            .borrow_mut()
            .drain()
            .filter(|id| !self.members.contains_key(id) && !self.requested_members.contains(id))
            .collect();
        for channel in channels {
            self.refresh_members(&channel);
        }

        // Presence for the people in view: DM partners and recent authors.
        if self.conn == ConnState::Connected {
            let mut people: Vec<String> = self
                .conversations
                .iter()
                .filter(|c| c.is_open)
                .filter_map(|c| c.im_user().map(str::to_owned))
                .collect();
            if let Some(history) = self.current.as_ref().and_then(|c| self.histories.get(c)) {
                people.extend(history.messages.iter().rev().take(60).filter_map(|m| m.user.clone()));
            }
            if self.pane == Pane::Directory && self.view.directory.tab == DirectoryTab::People {
                people.extend(self.everyone.ids.iter().take(DIRECTORY_PRESENCE).cloned());
            }
            people.sort();
            people.dedup();
            let fresh: Vec<String> = people.into_iter().filter(|p| !self.subscribed.contains(p)).collect();
            if !fresh.is_empty() {
                self.subscribed.extend(fresh);
                self.backend
                    .send(Command::SubscribePresence(self.subscribed.iter().cloned().collect()));
            }
        }
    }
}

/// How a staged file shows in our greyed copy of its message: pictures
/// draw from their registered preview.
fn local_file(file: &StagedFile) -> serde_json::Value {
    let extension = file.name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()).unwrap_or_default();
    let mut value = serde_json::json!({
        "id": file.id,
        "name": file.name,
        "title": file.name,
        "filetype": extension,
        "size": file.bytes.len(),
    });
    if let Some((mime, [width, height])) = file.image {
        value["mimetype"] = mime.into();
        value["thumb_480"] = file.preview_uri().into();
        value["thumb_480_w"] = width.into();
        value["thumb_480_h"] = height.into();
    }
    value
}

/// Registers the pictures among `files` for the interface to draw.
pub fn show_previews(files: &[StagedFile], ctx: &egui::Context) {
    for file in files.iter().filter(|file| file.image.is_some()) {
        ctx.include_bytes(file.preview_uri(), egui::load::Bytes::Shared(file.bytes.clone()));
    }
}

fn forget_previews(files: &[StagedFile], ctx: &egui::Context) {
    for file in files.iter().filter(|file| file.image.is_some()) {
        ctx.forget_image(&file.preview_uri());
    }
}

/// Inserts in time order, replacing a copy with the same ts or our own
/// greyed copy with the same `client_msg_id`.
fn insert(messages: &mut Vec<Message>, message: Message) {
    if let Some(index) = messages.iter().position(|m| {
        m.ts == message.ts || (m.pending && m.client_msg_id.is_some() && m.client_msg_id == message.client_msg_id)
    }) {
        messages[index].replace_with(message);
        return;
    }
    let position = messages
        .iter()
        .rposition(|m| m.time() <= message.time())
        .map_or(0, |index| index + 1);
    messages.insert(position, message);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation(json: serde_json::Value, latest: &str, unread: bool) -> Conversation {
        let mut c = Conversation::from_json(&json).unwrap();
        c.latest = latest.to_owned();
        c.has_unreads = unread;
        c
    }

    #[test]
    fn prefetch_takes_unread_then_recent_sidebar_conversations() {
        let mut conversations = vec![
            conversation(serde_json::json!({"id": "C_OPEN", "is_channel": true}), "9", true),
            conversation(serde_json::json!({"id": "C_OLD", "is_channel": true}), "1", false),
            conversation(serde_json::json!({"id": "C_NEW", "is_channel": true}), "5", false),
            conversation(serde_json::json!({"id": "C_UNREAD", "is_channel": true}), "2", true),
            conversation(serde_json::json!({"id": "C_LEFT", "is_channel": true, "is_member": false}), "8", true),
            conversation(serde_json::json!({"id": "C_GONE", "is_channel": true, "is_archived": true}), "8", true),
            conversation(serde_json::json!({"id": "D_CLOSED", "is_im": true, "user": "U1", "is_open": false}), "7", false),
            conversation(serde_json::json!({"id": "D_UNREAD_CLOSED", "is_im": true, "user": "U2", "is_open": false}), "1", true),
        ];
        assert_eq!(
            prefetch_order(&conversations, Some("C_OPEN")),
            ["C_UNREAD", "D_UNREAD_CLOSED", "C_NEW", "C_OLD"]
        );

        conversations.extend((0..20).map(|n| {
            conversation(serde_json::json!({"id": format!("C{n:02}"), "is_channel": true}), &format!("{n:02}"), false)
        }));
        assert_eq!(prefetch_order(&conversations, None).len(), PREFETCH);
    }
}
