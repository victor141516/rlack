//! The interface's handle to one workspace's tokio runtime, on a thread of
//! its own. The two sides talk only through [`Command`] (interface to
//! runtime) and [`Event`] (runtime to interface); every event wakes the
//! window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc as std_mpsc;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::auth::Credentials;
use crate::blockkit::{Answer, AppHome, Choice, Request, View, choices};
use crate::model::{
    ActivityItem, ActivityTab, AppCommand, Bookmark, Boot, BotIdentity, ChannelInfo, Dnd, EmojiPrefs, Conversation, Count, FileInfo, FollowedThread, Huddle, Message,
    Notify, NotifyPrefs, Pin, Profile, SavedItem, SearchHit, Section, ServerDraft, Shortcut, Team, User, UserGroup,
    commands_from_json,
};
use crate::posting::{self, Posting, Standing, Trigger};
use crate::slack::api::{self, Client};
use crate::workspace::commands::Reply;

pub enum Command {
    /// Opens a conversation's huddle for us, starting it if there is none.
    JoinHuddle(String),
    LoadHistory { channel: String, before: Option<String> },
    LoadReplies { channel: String, thread_ts: String },
    Send {
        channel: String,
        thread_ts: Option<String>,
        broadcast: bool,
        blocks: Value,
        client_msg_id: String,
    },
    Edit { channel: String, ts: String, blocks: Value },
    Delete { channel: String, ts: String },
    React { channel: String, ts: String, name: String, add: bool },
    Mark { channel: String, ts: String },
    FetchUsers(Vec<String>),
    FetchBots(Vec<String>),
    FetchConversation(String),
    /// Opens the DM with one person, or the group DM with several.
    OpenDm(Vec<String>),
    /// A page of the Directories page's channels for `query`.
    BrowseChannels { query: ChannelQuery, page: u32 },
    /// Everyone in the workspace, page by page, for the People directory.
    ListPeople,
    /// The workspace's user groups with their members.
    ListGroups,
    Join(String),
    Leave(String),
    /// Stars (`true`) or unstars a conversation.
    Star { channel: String, on: bool },
    /// Renames a channel or sets its topic or description.
    SetChannelInfo { channel: String, field: ChannelField, value: String },
    CreateChannel { name: String, private: bool, description: String },
    /// People matching `query`, for the New message recipient field.
    SearchPeople(String),
    SearchMessages { query: String, page: u32 },
    /// A tab of the Activity feed with the messages it points at, except
    /// those in `known` (`(channel, ts)` the interface already has).
    LoadActivity {
        tab: ActivityTab,
        unread_only: bool,
        known: Vec<(String, String)>,
    },
    /// Marks an Activity entry read: its key, raw type and feed time.
    MarkActivityRead { key: String, kind: String, feed_ts: String },
    /// A page of the Files view's list; `me` is our user id, for the
    /// owner filters.
    ListFiles { query: FileQuery, page: u32, me: String },
    StarredFiles,
    /// The full profile of a person, for their profile card.
    FetchProfile(String),
    /// Sets your status (`emoji` as `:name:`), cleared by Slack at
    /// `expiration` (Unix seconds, 0 for never); empty clears it.
    SetStatus { me: String, text: String, emoji: String, expiration: i64 },
    /// A channel's member count and members, for its header and details.
    FetchMembers(String),
    Typing { channel: String, thread_ts: Option<String> },
    SubscribePresence(Vec<String>),
    /// Opens the system file dialog; the picked files come back staged.
    PickFiles { key: String },
    /// Reads dropped files into the composer `key`.
    StagePaths { key: String, paths: Vec<PathBuf> },
    /// A pasted picture, staged as a PNG.
    StageImage { key: String, image: Arc<egui::ColorImage> },
    /// Uploads files and shares them in one message.
    Upload(Upload),
    /// The file with this id and its bytes.
    Download(String),
    /// Keeps a file in the person's Downloads folder.
    SaveFile { name: String, url: String },
    /// What Slack knows of the file with this id, the messages it was
    /// shared in among it.
    LoadFile(String),
    /// Shares a file already on Slack in another conversation.
    ShareFile { file: String, to: Recipient, note: Option<Value> },
    /// Adds a file to your starred ones, or takes it out.
    StarFile { file: String, on: bool },
    /// Puts a file among a conversation's bookmarks, or in one of their
    /// folders.
    BookmarkFile { channel: String, file: String, title: String, link: String, folder: Option<String> },
    /// Makes the picture at these milliseconds a video's thumbnail.
    SetThumbnail { file: String, at: u64 },
    /// Deletes a file for everyone.
    DeleteFile(String),
    /// Chooses a conversation's notifications (its header's bell).
    SetNotify { channel: String, notify: Notify },
    /// Mutes a conversation or unmutes it, keeping what it notifies about.
    SetMuted { channel: String, muted: bool },
    /// One of Preferences' Notifications choices for every conversation
    /// (`global_desktop`, `threads_everything`, `global_keywords`…).
    SetGlobalNotify { name: &'static str, value: String },
    /// Another of your preferences (`mute_sounds`, `ia_theme`,
    /// `preferred_skin_tone`).
    SetPref { name: &'static str, value: String },
    /// Pauses notifications for some minutes, or resumes them (`None`).
    Snooze(Option<u32>),
    /// Sets yourself away (`true`) or back to automatic presence.
    SetAway(bool),
    /// The threads the user follows, for the Threads view.
    LoadThreads,
    /// Marks a followed thread read up to `ts` (`read`), or unread from it.
    MarkThread { channel: String, thread_ts: String, ts: String, read: bool },
    /// The drafts and scheduled messages saved on Slack.
    LoadDrafts,
    /// Keeps a composer's text on Slack as a draft: a new one, or the
    /// draft `id` changed. `key` is the composer's.
    SaveDraft {
        key: String,
        id: Option<String>,
        channel: String,
        thread_ts: Option<String>,
        blocks: serde_json::Value,
    },
    DeleteDraft(String),
    /// A file's contents, or a piece of a stream, for whoever plays it.
    Fetch { url: String, to: std_mpsc::Sender<Result<Vec<u8>>> },
    /// What an app's DM offers, its Home tab with it.
    LoadHome(String),
    /// Tells an app its DM opened, on its Home tab or its messages: apps
    /// bring their Home up to date then.
    AppOpened { channel: String, home: bool },
    LoadSections,
    ChangeSections(SectionChange),
    /// Marks every conversation read.
    MarkAllRead,
    /// Closes a DM: it leaves the sidebar until someone writes.
    Close(String),
    /// Adds people to a channel, or takes one out.
    Invite { channel: String, users: Vec<String> },
    Kick { channel: String, user: String },
    /// Archives a channel for everyone, or opens it again.
    Archive { channel: String, on: bool },
    /// Schedules a message, or moves one to another time.
    Schedule(Box<Schedule>),
    /// What is pinned in a conversation, and its bookmarks.
    LoadPins(String),
    LoadBookmarks(String),
    /// Pins a message, `by` yourself, or un-pins it.
    Pin { channel: String, ts: String, by: Option<String> },
    /// Adds a bookmark, or changes the one `id` names.
    SaveBookmark {
        channel: String,
        id: Option<String>,
        title: String,
        link: String,
        emoji: Option<String>,
    },
    RemoveBookmark { channel: String, id: String },
    /// The recent messages of `user` (yourself), for the Sent tab.
    LoadSent { user: String },
    /// Every message in your Saved list.
    LoadSaved,
    /// The saved messages at these `(channel, ts)`, for the Saved view.
    LoadSavedMessages(Vec<(String, String)>),
    /// Adds a message to your Saved list (`true`) or takes it out.
    Save { channel: String, ts: String, on: bool },
    /// Saves a message with a reminder at `due` (Unix seconds).
    Remind { channel: String, ts: String, due: i64 },
    /// Turns notifications for a thread's replies on or off.
    SubscribeThread { channel: String, thread_ts: String, on: bool },
    /// Shares the message at `ts` of `channel` in another conversation,
    /// with `text` above it.
    Forward { channel: String, ts: String, to: Recipient, text: String },
    /// Tells an app one of its buttons or menus was used; `key` is the
    /// element's.
    Act { key: String, request: Request },
    /// Asks an app for the options of one of its menus.
    Suggest { key: String, query: String, request: Request },
    /// Starts a workflow; its link opens in the browser if Slack wants
    /// something of you first.
    StartWorkflow { key: String, url: String, request: Request },
    /// Asks what the workflows of a channel start with, by trigger.
    LoadTriggers(Vec<String>),
    /// The form an app opened: a view, or an older dialog.
    LoadForm { id: String, dialog: bool },
    /// Sends a form as `answers`, once the files of its fields are up.
    SubmitForm {
        id: String,
        dialog: bool,
        answers: Value,
        files: Vec<FormFiles>,
        token: String,
    },
    /// The slash commands and apps' shortcuts there are.
    LoadCommands,
    /// Runs a slash command typed in a conversation as `text`.
    Slash {
        channel: String,
        thread_ts: Option<String>,
        text: String,
        name: String,
        /// What follows the command.
        blocks: Option<Value>,
        token: String,
    },
    /// Runs an app's shortcut, on a message (its channel and `ts`) or not.
    RunShortcut {
        app: String,
        action: String,
        team: String,
        message: Option<(String, String)>,
        token: String,
    },
    /// Follows a `slack-action://` link in a command's answer.
    BotAction { bot: String, payload: String },
    /// A form was closed unsent; with `root`, every one stacked on it.
    CloseForm { id: String, root: Option<String>, dialog: bool, token: String },
}

/// The files given in a form's field.
pub struct FormFiles {
    pub block_id: String,
    pub action_id: String,
    pub files: Vec<StagedFile>,
}

/// Where a message is forwarded: a conversation, or a person whose DM may
/// not be open yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recipient {
    Conversation(String),
    Person(String),
}

/// Which channels the Directories page lists: its channel type filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChannelKind {
    #[default]
    Any,
    Public,
    Private,
    Archived,
}

/// The order of the Directories page's channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChannelSort {
    #[default]
    AToZ,
    ZToA,
    MostMembers,
    FewestMembers,
}

/// What the Directories page's channel list asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelQuery {
    pub text: String,
    pub kind: ChannelKind,
    pub sort: ChannelSort,
}

impl ChannelQuery {
    /// `search.modules.channels`' `channel_type`; Slack has no public-only
    /// value, so public channels are the unarchived ones minus private.
    fn channel_type(&self) -> &'static str {
        match self.kind {
            ChannelKind::Any | ChannelKind::Public => "exclude_archived",
            ChannelKind::Private => "private",
            ChannelKind::Archived => "archived",
        }
    }

    /// `(sort, sort_dir)`.
    fn order(&self) -> (&'static str, &'static str) {
        match self.sort {
            ChannelSort::AToZ => ("name", "asc"),
            ChannelSort::ZToA => ("name", "desc"),
            ChannelSort::MostMembers => ("member_count", "desc"),
            ChannelSort::FewestMembers => ("member_count", "asc"),
        }
    }
}

/// How many people `users.list` returns at a time.
const PEOPLE_PAGE: &str = "200";

/// How many files the Files view asks for at a time.
const FILE_PAGE: usize = 50;

/// The largest file [`Command::Download`] fetches.
const DOWNLOAD_LIMIT: u64 = 50 * 1024 * 1024;

/// Which kind of files the Files view lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileCategory {
    #[default]
    All,
    Canvases,
    Lists,
}

/// Whose files the Files view lists: its All / Created by you / Shared
/// with you chips.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileOwner {
    #[default]
    Anyone,
    Me,
    Others,
}

/// What the Files view asks for; searching when `text` isn't empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileQuery {
    pub category: FileCategory,
    pub owner: FileOwner,
    pub text: String,
}

/// A change to the sidebar's sections, which are named by their ids.
pub enum SectionChange {
    /// A new section above another, with a conversation in it, taken from
    /// the section it was in.
    Make {
        name: String,
        emoji: String,
        above: Option<String>,
        channel: Option<(String, Option<String>)>,
    },
    /// `above` is the section it is above now: Slack puts it last without.
    Rename { id: String, name: String, emoji: String, above: Option<String> },
    Raise { id: String, above: String },
    Delete(String),
    Move { channel: String, from: Option<String>, to: Option<String> },
}

/// A message to go out at `at` (Unix seconds).
pub struct Schedule {
    /// The one already scheduled that changes.
    pub id: Option<String>,
    pub channel: String,
    pub thread_ts: Option<String>,
    /// From a thread, also to the channel.
    pub broadcast: bool,
    pub blocks: Value,
    /// Files Slack has already, and those to upload.
    pub file_ids: Vec<String>,
    pub files: Vec<StagedFile>,
    pub at: i64,
    /// The text and mentions of the composer it came from.
    pub typed: Option<(String, Vec<(String, String)>)>,
}

/// Files to share in one message, with its text as `blocks`.
pub struct Upload {
    pub channel: String,
    /// A thread reply; `files.completeUploadExternal` cannot also send it to
    /// the channel (it ignores `reply_broadcast`).
    pub thread_ts: Option<String>,
    pub blocks: Option<Value>,
    pub files: Vec<StagedFile>,
    pub client_msg_id: String,
}

/// A file waiting in a composer to go with the next message.
#[derive(Clone)]
pub struct StagedFile {
    /// Local and unique: names the preview picture and the remove button.
    pub id: String,
    pub name: String,
    pub bytes: Arc<[u8]>,
    /// For pictures the interface can draw: their MIME type and size.
    pub image: Option<(&'static str, [u32; 2])>,
}

impl StagedFile {
    fn new(name: String, bytes: Arc<[u8]>) -> Self {
        let image = image::ImageReader::new(std::io::Cursor::new(&bytes[..]))
            .with_guessed_format()
            .ok()
            .and_then(|reader| {
                let mime = reader.format()?.to_mime_type();
                let (width, height) = reader.into_dimensions().ok()?;
                Some((mime, [width, height]))
            });
        Self {
            id: uuid::Uuid::new_v4().simple().to_string(),
            name,
            bytes,
            image,
        }
    }

    /// The `bytes://` URI its preview is registered under.
    pub fn preview_uri(&self) -> String {
        format!("bytes://staged/{}", self.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnState {
    Connecting,
    Connected,
    Offline,
}

/// A custom emoji: its picture, or the standard emoji it aliases.
#[derive(Clone, Debug)]
pub enum CustomEmoji {
    Url(String),
    Unicode(String),
}

pub enum Event {
    /// The way into the huddle asked for, or why there is none.
    HuddleOpened { channel: String, room: Result<crate::call::Room, String> },
    Booted(Box<Boot>),
    BootFailed { error: String, auth: bool },
    Emoji(HashMap<String, CustomEmoji>),
    EmojiPrefs(EmojiPrefs),
    History {
        channel: String,
        messages: Vec<Message>,
        has_more: bool,
        older: bool,
    },
    HistoryFailed { channel: String, error: String },
    Replies {
        channel: String,
        thread_ts: String,
        messages: Vec<Message>,
    },
    Users(Vec<User>),
    /// A person's contact details and custom fields, for their profile.
    Profile { user: String, profile: Profile },
    Bots(Vec<(String, BotIdentity)>),
    Conversation(Conversation),
    /// A DM opened on request, to show at once.
    Opened(Conversation),
    /// A channel we created, to show at once.
    Created(Conversation),
    CreateFailed(String),
    Channels {
        query: ChannelQuery,
        page: u32,
        pages: u32,
        items: Vec<ChannelInfo>,
    },
    /// A page of everyone in the workspace; `more` until the last one.
    Everyone { users: Vec<User>, more: bool },
    UserGroups(Vec<UserGroup>),
    People { query: String, users: Vec<User> },
    SearchResults {
        query: String,
        page: u32,
        pages: u32,
        total: u32,
        hits: Vec<SearchHit>,
    },
    SearchFailed { query: String, error: String },
    Activity {
        tab: ActivityTab,
        unread_only: bool,
        items: Vec<ActivityItem>,
    },
    ActivityFailed {
        tab: ActivityTab,
        unread_only: bool,
        error: String,
    },
    Files {
        query: FileQuery,
        page: u32,
        pages: u32,
        files: Vec<FileInfo>,
    },
    FilesFailed { query: FileQuery, error: String },
    StarredFiles(Vec<FileInfo>),
    Members {
        channel: String,
        count: u32,
        members: Vec<String>,
    },
    Sent {
        channel: String,
        client_msg_id: String,
        message: Message,
    },
    SendFailed {
        channel: String,
        client_msg_id: String,
        error: String,
    },
    Rtm(Rtm),
    Connection(ConnState),
    Error(String),
    Staged { key: String, files: Vec<StagedFile> },
    UploadProgress { client_msg_id: String, sent: u64, total: u64 },
    /// The files are shared; the message itself arrives over the socket.
    Uploaded { client_msg_id: String, file_ids: Vec<String> },
    UploadFailed { client_msg_id: String, error: String },
    Downloaded { file: FileInfo, bytes: Vec<u8> },
    /// A file was kept here.
    FileSaved(PathBuf),
    /// How a file is now.
    File(Box<FileInfo>),
    FileDeleted(String),
    /// The followed threads, and how many of their replies are unread.
    Threads { threads: Vec<FollowedThread>, unread: u32 },
    Drafts(Vec<ServerDraft>),
    /// A composer's draft as Slack keeps it now, or the save that failed.
    DraftSaved { key: String, draft: ServerDraft },
    Scheduled(Box<ServerDraft>),
    Pins { channel: String, pins: Vec<Pin> },
    /// A message pinned by someone, or no longer pinned.
    Pinned { channel: String, ts: String, by: Option<String> },
    Bookmarks { channel: String, bookmarks: Vec<Bookmark> },
    Home { channel: String, home: Box<AppHome> },
    /// The sidebar's sections, in their order.
    Sections(Vec<Section>),
    NotScheduled { request: Box<Schedule>, error: String },
    DraftNotSaved { key: String, error: String },
    SentMessages(Vec<SearchHit>),
    ListingFailed { listing: Listing, error: String },
    /// Your whole Saved list, as Slack has it now.
    Saved(Vec<SavedItem>),
    /// Saved messages asked for, `None` for those Slack no longer has.
    SavedMessages(Vec<((String, String), Option<Message>)>),
    /// A message was forwarded to this conversation.
    Forwarded(String),
    ForwardFailed(String),
    /// The app was told of its element used, or couldn't be.
    Acted { key: String },
    Suggestions { key: String, query: String, options: Vec<Choice> },
    Triggers { asked: Vec<String>, found: HashMap<String, Trigger> },
    Commands(Vec<AppCommand>, Vec<Shortcut>),
    CommandRan {
        channel: String,
        thread_ts: Option<String>,
        text: String,
        reply: Result<Reply, String>,
    },
    /// A form asked for.
    Form(Box<View>),
    Answered { id: String, answer: Answer },
}

/// The lists of the Threads and Drafts & sent views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    Threads,
    Drafts,
    Sent,
    Channels,
    People,
    Groups,
}

/// The editable parts of a channel's details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelField {
    Name,
    Topic,
    Purpose,
}

pub enum Rtm {
    /// A channel was changed; its rules for writing in it now.
    Posting { channel: String, posting: Posting },
    Message { channel: String, message: Message },
    Changed { channel: String, message: Message },
    Deleted { channel: String, ts: String },
    Replied { channel: String, parent: Message },
    Reaction {
        channel: String,
        ts: String,
        name: String,
        user: String,
        added: bool,
    },
    Marked {
        channel: String,
        ts: String,
        unread: u32,
        mentions: u32,
    },
    Typing {
        channel: String,
        thread_ts: Option<String>,
        user: String,
    },
    Presence { users: Vec<String>, active: bool },
    UserChange(User),
    Joined(Conversation),
    Left(String),
    Renamed { channel: String, name: String },
    Opened(String),
    Closed(String),
    /// Notification preferences changed (here or in another client).
    NotifyPrefs(NotifyPrefs),
    /// Another of your preferences changed (here or in another client).
    Pref { name: String, value: serde_json::Value },
    /// Your Do Not Disturb schedule or snooze changed.
    Dnd(Dnd),
    /// A draft was written or changed, here or in another client.
    Draft(ServerDraft),
    /// A draft was deleted or sent.
    DraftGone(String),
    /// You were added to a user group (`true`) or taken out.
    MyGroup { id: String, member: bool },
    /// An app opened a form: for whoever pressed with `token`, here or in
    /// another client.
    ViewOpened { id: String, token: String, view: Option<Box<View>> },
    ViewUpdated { id: String, view: Option<Box<View>> },
    DialogOpened { id: String, token: String },
    /// Apps came, went or changed what they offer.
    AppsChanged,
    Pinned { channel: String, ts: String, by: Option<String> },
    /// A conversation's bookmarks changed.
    Bookmarks(String),
    /// An app put a Home tab in its DM for the first time.
    HomeOpened(String),
    /// Someone came into a conversation or left it.
    MembersChanged(String),
    /// The sidebar's sections, or what they hold.
    SectionsChanged,
    /// Someone came into a huddle or left it, or it ended.
    Huddle { channel: String, huddle: Huddle },
    /// Someone calls you to a huddle.
    HuddleInvite { channel: String, from: String },
    /// They don't any more.
    HuddleUninvite(String),
    Archived { channel: String, on: bool },
}

impl Event {
    /// How the command it answers went, for the events that say so: the id
    /// Slack gave (a message's `ts`, a draft's id…), or why it failed.
    fn outcome(&self) -> Option<Result<String, String>> {
        match self {
            Event::Sent { message, .. } => Some(Ok(message.ts.clone())),
            Event::Uploaded { file_ids, .. } => Some(Ok(file_ids.join(","))),
            Event::DraftSaved { draft, .. } => Some(Ok(draft.id.clone())),
            Event::Scheduled(draft) => Some(Ok(draft.id.clone())),
            Event::Forwarded(channel) => Some(Ok(channel.clone())),
            Event::HistoryFailed { error, .. }
            | Event::SearchFailed { error, .. }
            | Event::ActivityFailed { error, .. }
            | Event::FilesFailed { error, .. }
            | Event::SendFailed { error, .. }
            | Event::UploadFailed { error, .. }
            | Event::DraftNotSaved { error, .. }
            | Event::NotScheduled { error, .. }
            | Event::ListingFailed { error, .. }
            | Event::CreateFailed(error)
            | Event::ForwardFailed(error) => Some(Err(error.clone())),
            _ => None,
        }
    }
}

/// Sends events to the interface and wakes it.
#[derive(Clone)]
pub struct Events {
    tx: std_mpsc::Sender<Event>,
    ctx: egui::Context,
    /// Also told how the command went, when somebody waits for it.
    outcome: Option<std_mpsc::Sender<Result<String, String>>>,
}

impl Events {
    pub fn emit(&self, event: Event) {
        if let Some(outcome) = &self.outcome
            && let Some(result) = event.outcome()
        {
            let _ = outcome.send(result);
        }
        if self.tx.send(event).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

/// Who, besides the interface, waits for a command.
enum Waiter {
    Nobody,
    /// Takes the events themselves; the interface doesn't get them.
    Events(oneshot::Sender<Result<Vec<Event>>>),
    /// Hears how it went, with the id Slack gave if any; the interface gets
    /// the events as ever.
    Outcome(oneshot::Sender<Result<Option<String>>>),
}

struct Job {
    command: Command,
    waiter: Waiter,
}

/// How a command sent on somebody's behalf went, once it is done.
pub type Receipt = oneshot::Receiver<Result<Option<String>>>;

pub struct Backend {
    commands: mpsc::UnboundedSender<Job>,
    events: std_mpsc::Receiver<Event>,
    /// Since [`Backend::keep_receipts`]: the receipts of what was sent.
    receipts: RefCell<Option<Vec<Receipt>>>,
}

impl Backend {
    pub fn start(creds: Credentials, ctx: egui::Context) -> Self {
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = std_mpsc::channel();
        let events = Events {
            tx: event_tx,
            ctx,
            outcome: None,
        };
        std::thread::Builder::new()
            .name(format!("slack-{}", creds.domain))
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("tokio runtime");
                runtime.block_on(worker(creds, command_rx, events));
            })
            .expect("backend thread");
        Self {
            commands: command_tx,
            events: event_rx,
            receipts: RefCell::default(),
        }
    }

    pub fn send(&self, command: Command) {
        let mut receipts = self.receipts.borrow_mut();
        let waiter = match receipts.as_mut() {
            Some(receipts) => {
                let (tx, rx) = oneshot::channel();
                receipts.push(rx);
                Waiter::Outcome(tx)
            }
            None => Waiter::Nobody,
        };
        let _ = self.commands.send(Job { command, waiter });
    }

    /// Fetches Slack's files for a player, on its own thread.
    pub fn fetcher(&self) -> crate::media::Fetch {
        let commands = self.commands.clone();
        Box::new(move |url| {
            let (to, coming) = std_mpsc::channel();
            let command = Command::Fetch { url: url.to_owned(), to };
            let _ = commands.send(Job { command, waiter: Waiter::Nobody });
            coming
        })
    }

    /// Runs `command` for its answer alone: its events go to the caller and
    /// change nothing the interface shows.
    pub fn ask(&self, command: Command) -> oneshot::Receiver<Result<Vec<Event>>> {
        let (tx, rx) = oneshot::channel();
        let _ = self.commands.send(Job {
            command,
            waiter: Waiter::Events(tx),
        });
        rx
    }

    /// From here to [`Backend::take_receipts`], every command sent leaves a
    /// receipt.
    pub fn keep_receipts(&self) {
        *self.receipts.borrow_mut() = Some(Vec::new());
    }

    pub fn take_receipts(&self) -> Vec<Receipt> {
        self.receipts.borrow_mut().take().unwrap_or_default()
    }

    pub fn poll(&self) -> std_mpsc::TryIter<'_, Event> {
        self.events.try_iter()
    }
}

async fn worker(creds: Credentials, mut commands: mpsc::UnboundedReceiver<Job>, events: Events) {
    let client = match Client::new(creds) {
        Ok(client) => client,
        Err(error) => {
            events.emit(Event::BootFailed {
                error: error.to_string(),
                auth: false,
            });
            return;
        }
    };
    match boot(&client).await {
        Ok(boot) => events.emit(Event::Booted(Box::new(boot))),
        Err(error) => {
            log::error!("boot: {error:#}");
            events.emit(Event::BootFailed {
                auth: api::is_auth_error(&error),
                error: format!("{error:#}"),
            });
            return;
        }
    }

    {
        let client = client.clone();
        let events = events.clone();
        tokio::spawn(async move {
            match emoji(&client).await {
                Ok(map) => events.emit(Event::Emoji(map)),
                Err(error) => log::warn!("emoji.list: {error:#}"),
            }
            // The picker's frequent emoji and skin tone (not in the boot).
            match client.call("users.prefs.get", &[]).await {
                Ok(value) => events.emit(Event::EmojiPrefs(EmojiPrefs::from_prefs(&value["prefs"]))),
                Err(error) => log::warn!("users.prefs.get: {error:#}"),
            }
            match client.call("dnd.info", &[]).await {
                Ok(value) => events.emit(Event::Rtm(Rtm::Dnd(Dnd::from_json(&value)))),
                Err(error) => log::warn!("dnd.info: {error:#}"),
            }
        });
    }

    let (socket_tx, socket_rx) = mpsc::unbounded_channel();
    tokio::spawn(crate::slack::rtm::run(client.clone(), events.clone(), socket_rx));

    while let Some(Job { command, waiter }) = commands.recv().await {
        match command {
            Command::Typing { channel, thread_ts } => {
                let mut message = json!({"type": "user_typing", "channel": channel});
                if let Some(thread_ts) = thread_ts {
                    message["thread_ts"] = Value::String(thread_ts);
                }
                let _ = socket_tx.send(message);
            }
            Command::SubscribePresence(ids) => {
                let _ = socket_tx.send(json!({"type": "presence_sub", "ids": ids}));
            }
            command => {
                tokio::spawn(run(client.clone(), events.clone(), command, waiter));
            }
        }
    }
}

/// Runs a command, for the interface and whoever waits for it.
async fn run(client: Client, mut events: Events, command: Command, waiter: Waiter) {
    let (outcome_tx, outcome_rx) = std_mpsc::channel();
    let (private_tx, private_rx) = std_mpsc::channel();
    match waiter {
        Waiter::Nobody => {}
        Waiter::Outcome(_) => events.outcome = Some(outcome_tx),
        Waiter::Events(_) => {
            events.outcome = Some(outcome_tx);
            events.tx = private_tx;
        }
    }
    let result = handle(&client, &events, command).await;
    if let Err(error) = &result {
        log::warn!("{error:#}");
        if !matches!(waiter, Waiter::Events(_)) {
            events.emit(Event::Error(format!("{error:#}")));
        }
    }
    let outcome = result.and_then(|()| match outcome_rx.try_iter().last() {
        Some(Ok(id)) => Ok(Some(id)),
        Some(Err(error)) => Err(anyhow::Error::msg(error)),
        None => Ok(None),
    });
    match waiter {
        Waiter::Nobody => {}
        Waiter::Outcome(tx) => {
            let _ = tx.send(outcome);
        }
        Waiter::Events(tx) => {
            let _ = tx.send(outcome.map(|_| private_rx.try_iter().collect()));
        }
    }
}

/// The message an Activity entry points at: a reply from its thread, any
/// other from the conversation's history.
async fn activity_message(client: &Client, item: &ActivityItem) -> Result<Option<Message>> {
    let (method, mut params) = match item.reply_thread() {
        Some(thread) => ("conversations.replies", vec![("ts", thread)]),
        None => ("conversations.history", Vec::new()),
    };
    params.extend([
        ("channel", item.channel.as_str()),
        ("oldest", item.ts.as_str()),
        ("latest", item.ts.as_str()),
        ("inclusive", "true"),
        ("limit", "1"),
    ]);
    let value = client.call(method, &params).await?;
    // `conversations.replies` always leads with the thread's parent.
    Ok(value["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|message| message["ts"].as_str() == Some(item.ts.as_str()))
        .and_then(Message::from_json))
}

async fn handle(client: &Client, events: &Events, command: Command) -> Result<()> {
    match command {
        Command::LoadHistory { channel, before } => {
            let older = before.is_some();
            let mut params = vec![
                ("channel", channel.as_str()),
                ("limit", "42"),
                ("include_pin_count", "true"),
                ("no_user_profile", "true"),
                ("include_free_team_extra_messages", "true"),
                ("include_date_joined", "true"),
                ("cached_latest_updates", "{}"),
            ];
            if let Some(before) = before.as_deref() {
                params.push(("latest", before));
                params.push(("inclusive", "false"));
            } else {
                params.push(("inclusive", "true"));
            }
            match client.call("conversations.history", &params).await {
                Ok(value) => {
                    let mut messages: Vec<Message> = value["messages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Message::from_json)
                        .collect();
                    messages.reverse();
                    events.emit(Event::History {
                        channel,
                        messages,
                        has_more: value["has_more"].as_bool().unwrap_or(false),
                        older,
                    });
                }
                Err(error) => events.emit(Event::HistoryFailed {
                    channel,
                    error: format!("{error:#}"),
                }),
            }
        }
        Command::LoadReplies { channel, thread_ts } => {
            let mut messages = Vec::new();
            let mut cursor = String::new();
            for _ in 0..10 {
                let mut params = vec![
                    ("channel", channel.as_str()),
                    ("ts", thread_ts.as_str()),
                    ("inclusive", "true"),
                    ("limit", "200"),
                ];
                if !cursor.is_empty() {
                    params.push(("cursor", cursor.as_str()));
                }
                let value = client.call("conversations.replies", &params).await?;
                messages.extend(
                    value["messages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Message::from_json),
                );
                cursor = value["response_metadata"]["next_cursor"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                if cursor.is_empty() || value["has_more"].as_bool() != Some(true) {
                    break;
                }
            }
            messages.sort_by(|a, b| a.time().total_cmp(&b.time()));
            messages.dedup_by(|a, b| a.ts == b.ts);
            events.emit(Event::Replies {
                channel,
                thread_ts,
                messages,
            });
        }
        Command::Send {
            channel,
            thread_ts,
            broadcast,
            blocks,
            client_msg_id,
        } => {
            let blocks = blocks.to_string();
            let mut params = vec![
                ("channel", channel.as_str()),
                ("type", "message"),
                ("xArgs", "{}"),
                ("unfurl", "[]"),
                ("include_channel_perm_error", "true"),
                ("client_msg_id", client_msg_id.as_str()),
                ("blocks", blocks.as_str()),
                ("client_context_team_id", client.creds.team_id.as_str()),
            ];
            if let Some(thread_ts) = thread_ts.as_deref() {
                params.push(("thread_ts", thread_ts));
                params.push(("reply_broadcast", if broadcast { "true" } else { "false" }));
            }
            match client.call("chat.postMessage", &params).await {
                Ok(value) => {
                    if let Some(message) = Message::from_json(&value["message"]) {
                        events.emit(Event::Sent {
                            channel,
                            client_msg_id,
                            message,
                        });
                    }
                }
                Err(error) => events.emit(Event::SendFailed {
                    channel,
                    client_msg_id,
                    error: format!("{error:#}"),
                }),
            }
        }
        Command::Edit { channel, ts, blocks } => {
            let blocks = blocks.to_string();
            client
                .call(
                    "chat.update",
                    &[
                        ("channel", channel.as_str()),
                        ("ts", ts.as_str()),
                        ("blocks", blocks.as_str()),
                        ("parse", "none"),
                    ],
                )
                .await?;
        }
        Command::Delete { channel, ts } => {
            client
                .call("chat.delete", &[("channel", channel.as_str()), ("ts", ts.as_str())])
                .await?;
        }
        Command::React { channel, ts, name, add } => {
            let method = if add { "reactions.add" } else { "reactions.remove" };
            let result = client
                .call(
                    method,
                    &[
                        ("channel", channel.as_str()),
                        ("timestamp", ts.as_str()),
                        ("name", name.as_str()),
                    ],
                )
                .await;
            // Racing clicks answer already_reacted / no_reaction: harmless.
            if let Err(error) = result
                && !format!("{error}").contains("already_reacted")
                && !format!("{error}").contains("no_reaction")
            {
                return Err(error);
            }
        }
        Command::Mark { channel, ts } => {
            client
                .call("conversations.mark", &[("channel", channel.as_str()), ("ts", ts.as_str())])
                .await?;
        }
        Command::FetchUsers(ids) => {
            let users = fetch_users(client, &ids).await?;
            events.emit(Event::Users(users));
        }
        Command::FetchBots(ids) => {
            let mut bots = Vec::new();
            for id in ids {
                if let Ok(value) = client.call("bots.info", &[("bot", id.as_str())]).await {
                    let bot = &value["bot"];
                    bots.push((
                        id,
                        BotIdentity {
                            name: bot["name"].as_str().unwrap_or_default().to_owned(),
                            icon: bot["icons"]["image_72"]
                                .as_str()
                                .or_else(|| bot["icons"]["image_48"].as_str())
                                .map(str::to_owned),
                        },
                    ));
                }
            }
            events.emit(Event::Bots(bots));
        }
        Command::FetchConversation(id) => {
            let value = client
                .call("conversations.info", &[("channel", id.as_str())])
                .await?;
            if let Some(conversation) = Conversation::from_json(&value["channel"]) {
                events.emit(Event::Conversation(conversation));
            }
        }
        Command::OpenDm(users) => {
            let joined = users.join(",");
            let value = client
                .call(
                    "conversations.open",
                    &[("users", joined.as_str()), ("return_im", "true")],
                )
                .await?;
            if let Some(mut conversation) = Conversation::from_json(&value["channel"]) {
                if conversation.im_user().is_some_and(str::is_empty)
                    && let [user] = users.as_slice()
                {
                    conversation.kind = crate::model::ConvKind::Im { user: user.clone() };
                }
                if conversation.kind == crate::model::ConvKind::Mpim && conversation.members.is_empty() {
                    conversation.members = users;
                }
                conversation.is_open = true;
                events.emit(Event::Opened(conversation));
            }
        }
        Command::BrowseChannels { query, page } => {
            let page_text = page.to_string();
            let (sort, sort_dir) = query.order();
            let answer = client
                .call(
                    "search.modules.channels",
                    &[
                        ("module", "channels"),
                        ("query", query.text.as_str()),
                        ("page", page_text.as_str()),
                        ("count", "50"),
                        ("sort", sort),
                        ("sort_dir", sort_dir),
                        ("channel_type", query.channel_type()),
                        ("browse", "standard"),
                        ("search_context", "desktop_channel_browser"),
                        ("extracts", "1"),
                    ],
                )
                .await;
            let value = match answer {
                Ok(value) => value,
                Err(error) => {
                    failed(events, Listing::Channels, &error);
                    return Ok(());
                }
            };
            let items = value["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(ChannelInfo::from_json)
                .filter(|item| query.kind != ChannelKind::Public || !item.private)
                .collect();
            events.emit(Event::Channels {
                query,
                page,
                pages: value["pagination"]["page_count"].as_u64().unwrap_or(1) as u32,
                items,
            });
        }
        Command::ListPeople => {
            let mut cursor = String::new();
            loop {
                let answer = client
                    .call("users.list", &[("limit", PEOPLE_PAGE), ("cursor", cursor.as_str())])
                    .await;
                let value = match answer {
                    Ok(value) => value,
                    Err(error) => {
                        failed(events, Listing::People, &error);
                        return Ok(());
                    }
                };
                cursor = value["response_metadata"]["next_cursor"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let users = value["members"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(User::from_json)
                    .collect();
                let more = !cursor.is_empty();
                events.emit(Event::Everyone { users, more });
                if !more {
                    break;
                }
            }
        }
        Command::ListGroups => {
            let answer = client
                .call(
                    "usergroups.list",
                    &[("include_count", "true"), ("include_users", "true"), ("include_disabled", "true")],
                )
                .await;
            match answer {
                Ok(value) => events.emit(Event::UserGroups(
                    value["usergroups"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(UserGroup::from_json)
                        .collect(),
                )),
                Err(error) => failed(events, Listing::Groups, &error),
            }
        }
        Command::Join(channel) => {
            let value = client.call("conversations.join", &[("channel", channel.as_str())]).await?;
            if let Some(conversation) = Conversation::from_json(&value["channel"]) {
                events.emit(Event::Rtm(Rtm::Joined(conversation)));
            }
        }
        Command::Leave(channel) => {
            client.call("conversations.leave", &[("channel", channel.as_str())]).await?;
            events.emit(Event::Rtm(Rtm::Left(channel)));
        }
        // The player may be gone by the time it is here.
        Command::Fetch { url, to } => drop(to.send(client.download(&url).await)),
        Command::LoadHome(channel) => {
            let params = [("channel", channel.as_str()), ("return_app_home", "true")];
            if let Some(home) = AppHome::from_json(&client.call("conversations.info", &params).await?) {
                events.emit(Event::Home { channel, home: Box::new(home) });
            }
        }
        // Only the app misses it: nothing to tell the person.
        Command::AppOpened { channel, home } => {
            let tab = if home { "home" } else { "messages" };
            let params = [("id", channel.as_str()), ("type", tab)];
            if let Err(error) = client.call("apps.home.dispatchOpenEvent", &params).await {
                log::warn!("opening the app of {channel}: {error:#}");
            }
        }
        Command::LoadSections => events.emit(Event::Sections(sections(client).await?)),
        Command::ChangeSections(change) => {
            let changed = change_sections(client, change).await;
            // As Slack has them now, whether or not it took the change.
            events.emit(Event::Sections(sections(client).await?));
            changed.context("Couldn't change the sidebar")?;
        }
        Command::MarkAllRead => {
            client.call("users.markAllRead", &[]).await?;
        }
        Command::Close(channel) => {
            client.call("conversations.close", &[("channel", channel.as_str())]).await?;
            events.emit(Event::Rtm(Rtm::Closed(channel)));
        }
        Command::Invite { channel, users } => {
            let ids = users.join(",");
            // Those it can't add don't keep the others out.
            let params = [("channel", channel.as_str()), ("users", ids.as_str()), ("force", "true")];
            let answer = client.answer("conversations.invite", &params).await?;
            events.emit(Event::Rtm(Rtm::MembersChanged(channel)));
            let mut refused: Vec<&str> =
                answer["errors"].as_array().into_iter().flatten().filter_map(|e| e["error"].as_str()).collect();
            if answer["ok"] != true && refused.is_empty() {
                refused.push(answer["error"].as_str().unwrap_or("no answer"));
            }
            if !refused.is_empty() {
                refused.dedup();
                anyhow::bail!("Not everyone could be added: {}", refused.join(", ").replace('_', " "));
            }
        }
        Command::Kick { channel, user } => {
            let params = [("channel", channel.as_str()), ("user", user.as_str())];
            client.call("conversations.kick", &params).await.context("Couldn't remove them")?;
            events.emit(Event::Rtm(Rtm::MembersChanged(channel)));
        }
        Command::Archive { channel, on } => {
            let method = if on { "conversations.archive" } else { "conversations.unarchive" };
            client
                .call(method, &[("channel", channel.as_str())])
                .await
                .context(if on { "Couldn't archive the channel" } else { "Couldn't unarchive the channel" })?;
            events.emit(Event::Rtm(Rtm::Archived { channel, on }));
        }
        Command::SetNotify { channel, notify } => {
            let (name, value) = notify.pref();
            set_notifications(client, events, Some(&channel), name, value).await?;
        }
        Command::SetMuted { channel, muted } => {
            let value = if muted { "true" } else { "false" };
            set_notifications(client, events, Some(&channel), "muted", value).await?;
        }
        Command::SetGlobalNotify { name, value } => {
            set_notifications(client, events, None, name, &value).await?;
        }
        Command::SetPref { name, value } => {
            client
                .call("users.prefs.set", &[("name", name), ("value", value.as_str())])
                .await?;
        }
        Command::Snooze(minutes) => {
            match minutes {
                Some(minutes) => {
                    client
                        .call("dnd.setSnooze", &[("num_minutes", minutes.to_string().as_str())])
                        .await?;
                }
                None => {
                    client.call("dnd.endSnooze", &[]).await?;
                }
            }
            let value = client.call("dnd.info", &[]).await?;
            events.emit(Event::Rtm(Rtm::Dnd(Dnd::from_json(&value))));
        }
        Command::SetAway(away) => {
            client
                .call("users.setPresence", &[("presence", if away { "away" } else { "auto" })])
                .await?;
        }
        Command::Star { channel, on } => {
            client
                .call(if on { "stars.add" } else { "stars.remove" }, &[("channel", channel.as_str())])
                .await?;
        }
        Command::SetChannelInfo { channel, field, value } => {
            let (method, key) = match field {
                ChannelField::Name => ("conversations.rename", "name"),
                ChannelField::Topic => ("conversations.setTopic", "topic"),
                ChannelField::Purpose => ("conversations.setPurpose", "purpose"),
            };
            client
                .call(method, &[("channel", channel.as_str()), (key, value.as_str())])
                .await?;
            // The answers differ by method; the channel's info is the same.
            let info = client.call("conversations.info", &[("channel", channel.as_str())]).await?;
            if let Some(conversation) = Conversation::from_json(&info["channel"]) {
                events.emit(Event::Conversation(conversation));
            }
        }
        Command::CreateChannel {
            name,
            private,
            description,
        } => {
            let created = client
                .call(
                    "conversations.create",
                    &[
                        ("name", name.as_str()),
                        ("is_private", if private { "true" } else { "false" }),
                    ],
                )
                .await;
            let value = match created {
                Ok(value) => value,
                Err(error) => {
                    events.emit(Event::CreateFailed(create_error(&error)));
                    return Ok(());
                }
            };
            let Some(mut conversation) = Conversation::from_json(&value["channel"]) else {
                return Ok(());
            };
            if !description.is_empty() {
                client
                    .call(
                        "conversations.setPurpose",
                        &[("channel", conversation.id.as_str()), ("purpose", description.as_str())],
                    )
                    .await?;
                conversation.purpose = description;
            }
            events.emit(Event::Created(conversation));
        }
        Command::SearchPeople(query) => {
            let value = client
                .edge(
                    "users/search",
                    json!({
                        "query": query,
                        "count": 25,
                        "fuzz": 1,
                        "uax29_tokenizer": false,
                        "include_profile_only_users": true,
                        "enable_workspace_ranking": true,
                        "filter": "NOT deactivated",
                    }),
                )
                .await?;
            let users = value["results"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(User::from_json)
                .collect();
            events.emit(Event::People { query, users });
        }
        Command::SearchMessages { query, page } => {
            let page_text = page.to_string();
            let result = client
                .call(
                    "search.messages",
                    &[
                        ("query", query.as_str()),
                        ("page", page_text.as_str()),
                        ("count", "20"),
                        ("highlight", "true"),
                        ("sort", "score"),
                        ("sort_dir", "desc"),
                    ],
                )
                .await;
            match result {
                Ok(value) => {
                    let messages = &value["messages"];
                    events.emit(Event::SearchResults {
                        query,
                        page,
                        pages: messages["pagination"]["page_count"].as_u64().unwrap_or(0) as u32,
                        total: messages["total"].as_u64().unwrap_or(0) as u32,
                        hits: messages["matches"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(SearchHit::from_json)
                            .collect(),
                    });
                }
                Err(error) => events.emit(Event::SearchFailed {
                    query,
                    error: format!("{error:#}"),
                }),
            }
        }
        Command::ListFiles { query, page, me } => {
            let page_text = page.to_string();
            let count = FILE_PAGE.to_string();
            let result = if query.text.is_empty() {
                let mut params = vec![("page", page_text.as_str()), ("count", count.as_str())];
                match query.category {
                    FileCategory::All => {}
                    FileCategory::Canvases => params.push(("types", "canvas")),
                    FileCategory::Lists => params.push(("types", "list")),
                }
                if query.owner == FileOwner::Me {
                    params.push(("user", me.as_str()));
                }
                client.call("files.list", &params).await
            } else {
                let params = [
                    ("query", query.text.as_str()),
                    ("page", page_text.as_str()),
                    ("count", count.as_str()),
                    ("sort", "timestamp"),
                    ("sort_dir", "desc"),
                ];
                client.call("search.files", &params).await
            };
            match result {
                Ok(value) => {
                    // `files.list` pages under `paging`, `search.files` under
                    // `files.paging`.
                    let paging = if value["paging"].is_object() { &value["paging"] } else { &value["files"]["paging"] };
                    let mut files = FileInfo::list_from_json(&value);
                    // Slack counts files it no longer lists (deleted, past the
                    // plan's limit) in its pages; a short page is the last.
                    let pages = if files.len() < FILE_PAGE {
                        page
                    } else {
                        paging["pages"].as_u64().unwrap_or(0) as u32
                    };
                    // What the method can't filter by itself: `search.files`
                    // takes no types, and neither takes "not mine".
                    let searching = !query.text.is_empty();
                    files.retain(|file| {
                        let category = match query.category {
                            FileCategory::All => true,
                            FileCategory::Canvases => !searching || file.is_canvas(),
                            FileCategory::Lists => !searching || file.is_list(),
                        };
                        let owner = match query.owner {
                            FileOwner::Anyone => true,
                            FileOwner::Me => file.user == me,
                            FileOwner::Others => file.user != me,
                        };
                        category && owner
                    });
                    events.emit(Event::Files { query, page, pages, files });
                }
                Err(error) => events.emit(Event::FilesFailed {
                    query,
                    error: format!("{error:#}"),
                }),
            }
        }
        Command::StarredFiles => match client.call("stars.list", &[("count", "100")]).await {
            Ok(value) => events.emit(Event::StarredFiles(FileInfo::list_from_json(&value))),
            // The Files view then leaves out its Starred section.
            Err(error) => log::warn!("stars.list: {error:#}"),
        },
        Command::LoadActivity { tab, unread_only, known } => {
            let result = client
                .call(
                    "activity.feed",
                    &[
                        ("mode", "chrono_reads_and_unreads"),
                        ("limit", "30"),
                        ("types", tab.types()),
                        ("unread_only", if unread_only { "true" } else { "false" }),
                    ],
                )
                .await;
            match result {
                Ok(value) => {
                    let mut items: Vec<ActivityItem> = value["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(ActivityItem::from_json)
                        .collect();
                    let wanted = items.iter().enumerate().filter(|(_, item)| {
                        !item.ts.is_empty() && !known.iter().any(|(c, ts)| *c == item.channel && *ts == item.ts)
                    });
                    let fetches = wanted.map(|(index, item)| async move {
                        (index, activity_message(client, item).await)
                    });
                    for (index, message) in futures_util::future::join_all(fetches).await {
                        match message {
                            Ok(message) => items[index].message = message,
                            Err(error) => log::warn!("activity message: {error:#}"),
                        }
                    }
                    events.emit(Event::Activity { tab, unread_only, items });
                }
                Err(error) => events.emit(Event::ActivityFailed {
                    tab,
                    unread_only,
                    error: format!("{error:#}"),
                }),
            }
        }
        Command::MarkActivityRead { key, kind, feed_ts } => {
            let entries = json!([{"key": key, "type": kind, "feed_ts": feed_ts}]).to_string();
            client.call("activity.markRead", &[("entries", entries.as_str())]).await?;
        }
        Command::FetchProfile(user) => fetch_profile(client, events, user).await?,
        Command::SetStatus { me, text, emoji, expiration } => {
            let profile = json!({
                "status_text": text,
                "status_emoji": emoji,
                "status_expiration": expiration,
            })
            .to_string();
            client.call("users.profile.set", &[("profile", profile.as_str())]).await?;
            fetch_profile(client, events, me).await?;
        }
        Command::FetchMembers(channel) => {
            let info_params = [("channel", channel.as_str()), ("include_num_members", "true")];
            let members_params = [("channel", channel.as_str()), ("limit", "100")];
            let (info, members) = tokio::join!(
                client.call("conversations.info", &info_params),
                client.call("conversations.members", &members_params),
            );
            let members: Vec<String> = members?["members"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|member| member.as_str().map(str::to_owned))
                .collect();
            let info = info?;
            let count = info["channel"]["num_members"]
                .as_u64()
                .map_or(members.len() as u32, |count| count as u32);
            // The details show the topic and description as they are now.
            if let Some(conversation) = Conversation::from_json(&info["channel"]) {
                events.emit(Event::Conversation(conversation));
            }
            events.emit(Event::Members { channel, count, members });
        }
        Command::PickFiles { key } => {
            let paths = tokio::task::spawn_blocking(|| {
                rfd::FileDialog::new().set_title("Upload files").pick_files()
            })
            .await?;
            if let Some(paths) = paths {
                stage_paths(events, key, paths).await?;
            }
        }
        Command::StagePaths { key, paths } => stage_paths(events, key, paths).await?,
        Command::StageImage { key, image } => {
            let file = tokio::task::spawn_blocking(move || -> Result<StagedFile> {
                let [width, height] = image.resolution();
                let pixels = image.pixels().iter().flat_map(|pixel| pixel.to_srgba_unmultiplied()).collect();
                let picture = image::RgbaImage::from_raw(width as u32, height as u32, pixels)
                    .context("pasted picture has a bad size")?;
                let mut png = std::io::Cursor::new(Vec::new());
                picture.write_to(&mut png, image::ImageFormat::Png)?;
                Ok(StagedFile::new("image.png".to_owned(), png.into_inner().into()))
            })
            .await??;
            events.emit(Event::Staged { key, files: vec![file] });
        }
        Command::Upload(request) => match upload(client, events, &request).await {
            Ok(file_ids) => events.emit(Event::Uploaded {
                client_msg_id: request.client_msg_id,
                file_ids,
            }),
            Err(error) => events.emit(Event::UploadFailed {
                client_msg_id: request.client_msg_id,
                error: format!("{error:#}"),
            }),
        },
        Command::Act { key, request: (method, params) } => {
            let told = client.call(method, &borrowed(&params)).await;
            events.emit(Event::Acted { key });
            told.context("The app didn't take that")?;
        }
        Command::Suggest { key, query, request: (method, params) } => {
            let found = client.call(method, &borrowed(&params)).await;
            events.emit(Event::Suggestions {
                key,
                query,
                options: found.as_ref().map(choices).unwrap_or_default(),
            });
            found.context("The app sent no options")?;
        }
        Command::StartWorkflow { key, url, request: (method, params) } => {
            let started = client.answer(method, &borrowed(&params)).await;
            events.emit(Event::Acted { key });
            let answer = started?;
            // Connecting an account, or agreeing to what it does: only
            // Slack's own page asks for those.
            if answer["ok"] != true {
                log::warn!("{method}: {}", answer["error"]);
                open::that_detached(&url).context("opening the workflow in the browser")?;
            }
        }
        Command::LoadTriggers(asked) => {
            let answer = client.call("workflows.triggers.preview", &[("trigger_ids", asked.join(",").as_str())]).await;
            let found = answer.as_ref().map(posting::triggers).unwrap_or_default();
            events.emit(Event::Triggers { asked, found });
            answer?;
        }
        Command::LoadForm { id, dialog } => {
            let view = if dialog {
                let value = client.call("dialog.get", &[("dialog_id", id.as_str())]).await?;
                View::from_dialog(&id, &value["dialog"])
            } else {
                let value = client.call("views.get", &[("view_id", id.as_str())]).await?;
                View::from_json(&value["view"]).context("views.get: no view")?
            };
            events.emit(Event::Form(Box::new(view)));
        }
        Command::SubmitForm { id, dialog, mut answers, files, token } => {
            let sent = async {
                attach_files(client, &mut answers, files).await?;
                if dialog {
                    let submission = answers.to_string();
                    client.answer("dialog.submit", &[("dialog_id", id.as_str()), ("submission", submission.as_str())]).await
                } else {
                    let state = json!({"values": answers}).to_string();
                    let params =
                        [("client_token", token.as_str()), ("view_id", id.as_str()), ("state", state.as_str())];
                    client.answer("views.submit", &params).await
                }
            };
            let answer = match sent.await {
                Ok(value) => Answer::from_json(&value),
                Err(error) => {
                    log::warn!("{error:#}");
                    Answer::Refused { fields: HashMap::new(), error: Some(format!("{error:#}")) }
                }
            };
            events.emit(Event::Answered { id, answer });
        }
        Command::LoadCommands => {
            let value = client.call("client.appCommands", &[]).await?;
            let (commands, shortcuts) = commands_from_json(&value);
            events.emit(Event::Commands(commands, shortcuts));
        }
        Command::Slash { channel, thread_ts, text, name, blocks, token } => {
            let blocks = blocks.map(|blocks| blocks.to_string());
            let mut params = vec![
                ("command", name.as_str()),
                ("disp", name.as_str()),
                ("channel", channel.as_str()),
                ("client_token", token.as_str()),
            ];
            params.extend(blocks.as_deref().map(|blocks| ("blocks", blocks)));
            params.extend(thread_ts.as_deref().map(|ts| ("thread_ts", ts)));
            let reply = match client.answer("chat.command", &params).await {
                Ok(value) if value["ok"] == true => Ok(Reply {
                    text: value["response"].as_str().filter(|text| !text.is_empty()).map(str::to_owned),
                    keep: value["keep_input"] == true,
                }),
                Ok(value) => Err(command_error(&name, value["error"].as_str().unwrap_or_default())),
                Err(error) => Err(format!("{error:#}")),
            };
            events.emit(Event::CommandRan { channel, thread_ts, text, reply });
        }
        Command::RunShortcut { app, action, team, message, token } => {
            let context = match &message {
                Some((channel, ts)) => json!({"channel_id": channel, "message_ts": ts}),
                None => json!({}),
            };
            client
                .call(
                    "apps.actions.v2.execute",
                    &[
                        ("app_id", app.as_str()),
                        ("action_id", action.as_str()),
                        ("team_id", team.as_str()),
                        ("context", context.to_string().as_str()),
                        ("client_token", token.as_str()),
                    ],
                )
                .await
                .context("The app didn't take that")?;
        }
        Command::BotAction { bot, payload } => {
            client.call("chat.action", &[("bot", bot.as_str()), ("payload", payload.as_str())]).await?;
        }
        Command::CloseForm { id, root, dialog, token } => {
            if dialog {
                client.call("dialog.notifyCancel", &[("dialog_id", id.as_str())]).await?;
            } else {
                let mut params = vec![("client_token", token.as_str()), ("view_id", id.as_str())];
                params.extend(root.as_deref().map(|root| ("root_view_id", root)));
                client.call("views.close", &params).await?;
            }
        }
        Command::Download(id) => {
            let file = file_info(client, &id).await?;
            anyhow::ensure!(
                file.size <= DOWNLOAD_LIMIT,
                "{} is larger than {} MB",
                file.name,
                DOWNLOAD_LIMIT / (1024 * 1024)
            );
            let url = file.url_private.as_deref().context("the file has no contents on Slack")?;
            let bytes = client.download(url).await?;
            events.emit(Event::Downloaded { file, bytes });
        }
        Command::SaveFile { name, url } => events.emit(Event::FileSaved(save_file(client, &name, &url).await?)),
        Command::LoadFile(id) => events.emit(Event::File(Box::new(file_info(client, &id).await?))),
        Command::ShareFile { file, to, note } => {
            let shared = async {
                let target = conversation_of(client, to).await?;
                let note = note.map(|blocks| blocks.to_string());
                let mut params = vec![("files", file.as_str()), ("channel", target.as_str()), ("resharing_aware", "true")];
                params.extend(note.as_deref().map(|note| ("blocks", note)));
                client.call("files.share", &params).await?;
                anyhow::Ok(target)
            };
            match shared.await {
                Ok(target) => events.emit(Event::Forwarded(target)),
                Err(error) => events.emit(Event::ForwardFailed(format!("{error:#}"))),
            }
        }
        Command::StarFile { file, on } => {
            let method = if on { "stars.add" } else { "stars.remove" };
            client.call(method, &[("file", file.as_str())]).await.context("Couldn't change your starred files")?;
            events.emit(Event::File(Box::new(file_info(client, &file).await?)));
        }
        Command::BookmarkFile { channel, file, title, link, folder } => {
            let mut params = vec![
                ("channel", channel.as_str()),
                ("title", title.as_str()),
                ("link", link.as_str()),
                ("type", "file"),
                ("entity_id", file.as_str()),
            ];
            params.extend(folder.as_deref().map(|folder| ("parent_id", folder)));
            client.call("bookmarks.add", &params).await.context("Couldn't add the file")?;
            let bookmarks = bookmarks(client, &channel).await?;
            events.emit(Event::Bookmarks { channel, bookmarks });
        }
        Command::SetThumbnail { file, at } => {
            let at = at.to_string();
            client
                .call("files.generateThumbnails", &[("id", file.as_str()), ("offset_ms", at.as_str())])
                .await
                .context("Couldn't change the thumbnail")?;
            events.emit(Event::File(Box::new(file_info(client, &file).await?)));
        }
        Command::DeleteFile(id) => {
            client.call("files.delete", &[("file", id.as_str())]).await.context("Couldn't delete the file")?;
            events.emit(Event::FileDeleted(id));
        }
        Command::LoadThreads => {
            let value = match client.call("subscriptions.thread.getView", &[("limit", "25")]).await {
                Ok(value) => value,
                Err(error) => {
                    failed(events, Listing::Threads, &error);
                    return Ok(());
                }
            };
            events.emit(Event::Threads {
                threads: value["threads"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(FollowedThread::from_json)
                    .collect(),
                unread: value["total_unread_replies"].as_u64().unwrap_or(0) as u32,
            });
        }
        Command::MarkThread { channel, thread_ts, ts, read } => {
            client
                .call(
                    "subscriptions.thread.mark",
                    &[
                        ("channel", channel.as_str()),
                        ("thread_ts", thread_ts.as_str()),
                        ("ts", ts.as_str()),
                        ("read", if read { "1" } else { "0" }),
                    ],
                )
                .await?;
        }
        Command::LoadDrafts => {
            let value = match client.call("drafts.list", &[("is_active", "true"), ("limit", "100")]).await {
                Ok(value) => value,
                Err(error) => {
                    failed(events, Listing::Drafts, &error);
                    return Ok(());
                }
            };
            events.emit(Event::Drafts(
                value["drafts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(ServerDraft::from_json)
                    .collect(),
            ));
        }
        Command::SaveDraft {
            key,
            id,
            channel,
            thread_ts,
            blocks,
        } => {
            let blocks = blocks.to_string();
            let mut destination = serde_json::json!({ "channel_id": channel });
            if let Some(thread_ts) = &thread_ts {
                destination["thread_ts"] = thread_ts.clone().into();
            }
            let destinations = serde_json::json!([destination]).to_string();
            let client_msg_id = uuid::Uuid::new_v4().to_string();
            // Slack takes a change only when it is newer than the draft's.
            let changed = chrono::Utc::now().timestamp_millis().to_string();
            let mut params = vec![
                ("blocks", blocks.as_str()),
                ("attachments", "[]"),
                ("destinations", destinations.as_str()),
                ("file_ids", "[]"),
                ("is_from_composer", "false"),
            ];
            let method = match &id {
                Some(id) => {
                    params.push(("draft_id", id.as_str()));
                    params.push(("client_last_updated_ts", changed.as_str()));
                    "drafts.update"
                }
                None => {
                    params.push(("client_msg_id", client_msg_id.as_str()));
                    "drafts.create"
                }
            };
            match client.call(method, &params).await {
                Ok(value) => match ServerDraft::from_json(&value["draft"]) {
                    Some(draft) => events.emit(Event::DraftSaved { key, draft }),
                    None => events.emit(Event::DraftNotSaved {
                        key,
                        error: format!("{method}: no draft in the answer"),
                    }),
                },
                Err(error) => events.emit(Event::DraftNotSaved {
                    key,
                    error: format!("{error:#}"),
                }),
            }
        }
        Command::JoinHuddle(channel) => {
            let answer = client.call("rooms.join", &[("channel_id", channel.as_str()), ("regions", "")]).await;
            let room = answer.map_err(|error| format!("{error:#}")).and_then(|value| {
                crate::call::Room::from_json(&value["call"]).ok_or_else(|| "Slack gave no way into it".to_owned())
            });
            events.emit(Event::HuddleOpened { channel, room });
        }
        // Some conversations have neither: nothing to tell.
        Command::LoadPins(channel) => match client.call("pins.list", &[("channel", channel.as_str())]).await {
            Ok(value) => {
                let pins = value["items"].as_array().into_iter().flatten().filter_map(Pin::from_json).collect();
                events.emit(Event::Pins { channel, pins });
            }
            Err(error) => log::warn!("the pins of {channel}: {error:#}"),
        },
        Command::LoadBookmarks(channel) => match bookmarks(client, &channel).await {
            Ok(bookmarks) => events.emit(Event::Bookmarks { channel, bookmarks }),
            Err(error) => log::warn!("the bookmarks of {channel}: {error:#}"),
        },
        Command::Pin { channel, ts, by } => {
            let method = if by.is_some() { "pins.add" } else { "pins.remove" };
            client
                .call(method, &[("channel", channel.as_str()), ("timestamp", ts.as_str())])
                .await
                .context(if by.is_some() { "Couldn't pin the message" } else { "Couldn't un-pin the message" })?;
            events.emit(Event::Pinned { channel, ts, by });
        }
        Command::SaveBookmark { channel, id, title, link, emoji } => {
            let mut params = vec![
                ("channel", channel.as_str()),
                ("title", title.as_str()),
                ("link", link.as_str()),
                ("emoji", emoji.as_deref().unwrap_or_default()),
            ];
            let method = match &id {
                Some(id) => {
                    params.push(("bookmark", id.as_str()));
                    "bookmarks.edit"
                }
                None => {
                    params.push(("type", "link"));
                    "bookmarks.add"
                }
            };
            client.call(method, &params).await.context("Couldn't save the bookmark")?;
            let bookmarks = bookmarks(client, &channel).await?;
            events.emit(Event::Bookmarks { channel, bookmarks });
        }
        Command::RemoveBookmark { channel, id } => {
            client
                .call("bookmarks.remove", &[("channel", channel.as_str()), ("bookmark", id.as_str())])
                .await
                .context("Couldn't remove the bookmark")?;
            let bookmarks = bookmarks(client, &channel).await?;
            events.emit(Event::Bookmarks { channel, bookmarks });
        }
        Command::Schedule(request) => match schedule(client, &request).await {
            Ok(draft) => events.emit(Event::Scheduled(Box::new(draft))),
            Err(error) => events.emit(Event::NotScheduled { request, error: format!("{error:#}") }),
        },
        Command::DeleteDraft(id) => {
            // Slack takes the change only when it is newer than the draft's,
            // which a draft saved this second can fail by the clocks'
            // difference: a moment later it is.
            let mut tries = 0;
            loop {
                let now = chrono::Utc::now();
                let changed = format!("{}.{:06}", now.timestamp(), now.timestamp_subsec_micros());
                let params = [("draft_id", id.as_str()), ("client_last_updated_ts", changed.as_str())];
                match client.call("drafts.delete", &params).await {
                    Err(error) if tries < 3 && format!("{error}").contains("draft_has_conflict") => {
                        tries += 1;
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                    result => break result.map(|_| ())?,
                }
            }
        }
        Command::LoadSent { user } => {
            let query = format!("from:<@{user}>");
            let params = [
                ("query", query.as_str()),
                ("count", "50"),
                ("sort", "timestamp"),
                ("sort_dir", "desc"),
            ];
            let value = match client.call("search.messages", &params).await {
                Ok(value) => value,
                Err(error) => {
                    failed(events, Listing::Sent, &error);
                    return Ok(());
                }
            };
            events.emit(Event::SentMessages(
                value["messages"]["matches"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(SearchHit::from_json)
                    .collect(),
            ));
        }
        Command::LoadSaved => events.emit(Event::Saved(saved_list(client).await?)),
        Command::LoadSavedMessages(keys) => {
            let mut found = Vec::with_capacity(keys.len());
            for (channel, ts) in keys {
                // The replies of the message itself: works for a thread's
                // reply as for any other message.
                let params = [
                    ("channel", channel.as_str()),
                    ("ts", ts.as_str()),
                    ("oldest", ts.as_str()),
                    ("latest", ts.as_str()),
                    ("inclusive", "true"),
                    ("limit", "1"),
                ];
                let message = match client.call("conversations.replies", &params).await {
                    Ok(value) => value["messages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Message::from_json)
                        .find(|message| message.ts == ts),
                    Err(error) => {
                        log::warn!("saved message {channel}/{ts}: {error}");
                        None
                    }
                };
                found.push(((channel, ts), message));
            }
            events.emit(Event::SavedMessages(found));
        }
        Command::Save { channel, ts, on } => {
            let method = if on { "saved.add" } else { "saved.delete" };
            let params = [("item_type", "message"), ("item_id", channel.as_str()), ("ts", ts.as_str())];
            if let Err(error) = client.call(method, &params).await {
                // Undo the interface's early change with what Slack has.
                events.emit(Event::Saved(saved_list(client).await?));
                return Err(error);
            }
        }
        Command::Remind { channel, ts, due } => {
            let due_text = due.to_string();
            let params = [
                ("item_type", "message"),
                ("item_id", channel.as_str()),
                ("ts", ts.as_str()),
                ("date_due", due_text.as_str()),
            ];
            // `saved.add` keeps an already saved item as it is; the
            // reminder then goes on with `saved.update`.
            let result = match client.call("saved.add", &params).await {
                Ok(answer) if answer["item"]["date_due"].as_i64() != Some(due) => {
                    client.call("saved.update", &params).await.map(|_| ())
                }
                Ok(_) => Ok(()),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                events.emit(Event::Saved(saved_list(client).await?));
                return Err(error);
            }
        }
        Command::SubscribeThread { channel, thread_ts, on } => {
            let method = if on { "subscriptions.thread.add" } else { "subscriptions.thread.remove" };
            client
                .call(method, &[("channel", channel.as_str()), ("thread_ts", thread_ts.as_str())])
                .await?;
        }
        Command::Forward { channel, ts, to, text } => {
            let shared = async {
                let target = conversation_of(client, to).await?;
                let mut params = vec![
                    ("channel", channel.as_str()),
                    ("timestamp", ts.as_str()),
                    ("share_channel", target.as_str()),
                ];
                if !text.is_empty() {
                    params.push(("text", text.as_str()));
                }
                client.call("chat.shareMessage", &params).await?;
                anyhow::Ok(target)
            };
            match shared.await {
                Ok(target) => events.emit(Event::Forwarded(target)),
                Err(error) => events.emit(Event::ForwardFailed(format!("{error:#}"))),
            }
        }
        Command::Typing { .. } | Command::SubscribePresence(_) => {}
    }
    Ok(())
}

/// Sets one of a conversation's notification preferences, or with no
/// `channel` one for all of them, and tells the interface what Slack has
/// then.
async fn set_notifications(client: &Client, events: &Events, channel: Option<&str>, name: &str, value: &str) -> Result<()> {
    let mut params = vec![("name", name), ("value", value)];
    match channel {
        Some(channel) => params.extend([("channel_id", channel), ("global", "false")]),
        None => params.extend([("global", "true"), ("sync", "false")]),
    }
    // Makes mobile notifications match; Slack refuses it for `muted`.
    if name == "desktop" {
        params.push(("sync", "true"));
    }
    match client.call("users.prefs.setNotifications", &params).await {
        Ok(answer) => {
            events.emit(Event::Rtm(Rtm::NotifyPrefs(NotifyPrefs::from_json(
                &answer["all_notifications_prefs"],
            ))));
            Ok(())
        }
        Err(error) => {
            // Undo the interface's early change with what Slack has.
            if let Ok(prefs) = client.call("users.prefs.get", &[]).await {
                events.emit(Event::Rtm(Rtm::NotifyPrefs(NotifyPrefs::from_json(
                    &prefs["prefs"]["all_notifications_prefs"],
                ))));
            }
            Err(error)
        }
    }
}

/// Every page of `saved.list`.
async fn saved_list(client: &Client) -> Result<Vec<SavedItem>> {
    let mut items = Vec::new();
    let mut cursor = String::new();
    loop {
        // Slack's largest page.
        let mut params = vec![("limit", "50")];
        if !cursor.is_empty() {
            params.push(("cursor", cursor.as_str()));
        }
        let value = client.call("saved.list", &params).await?;
        items.extend(
            value["saved_items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(SavedItem::from_json),
        );
        cursor = value["response_metadata"]["next_cursor"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if cursor.is_empty() {
            return Ok(items);
        }
    }
}

/// A list a view waits for: the view stops waiting and says why.
fn failed(events: &Events, listing: Listing, error: &anyhow::Error) {
    log::warn!("{error:#}");
    events.emit(Event::ListingFailed {
        listing,
        error: format!("{error:#}"),
    });
}

async fn file_info(client: &Client, id: &str) -> Result<FileInfo> {
    let value = client.call("files.info", &[("file", id)]).await?;
    FileInfo::from_json(&value["file"]).context("files.info: no file")
}

/// The conversation to send to: a person's DM is opened if need be.
async fn conversation_of(client: &Client, to: Recipient) -> Result<String> {
    match to {
        Recipient::Conversation(id) => Ok(id),
        Recipient::Person(user) => {
            let value = client.call("conversations.open", &[("users", user.as_str()), ("return_im", "true")]).await?;
            Ok(value["channel"]["id"].as_str().context("no conversation opened")?.to_owned())
        }
    }
}

/// Fetches a file into the Downloads folder: where it is then.
async fn save_file(client: &Client, name: &str, url: &str) -> Result<PathBuf> {
    let folders = directories::UserDirs::new().context("There is no folder to save files in")?;
    let folder = folders.download_dir().unwrap_or_else(|| folders.home_dir());
    let (path, mut into) = new_file(folder, name).await.with_context(|| format!("Couldn't save {name}"))?;
    if let Err(error) = client.download_to(url, &mut into).await {
        drop(into);
        if let Err(error) = tokio::fs::remove_file(&path).await {
            log::warn!("removing {}: {error}", path.display());
        }
        return Err(error.context(format!("Couldn't save {name}")));
    }
    Ok(path)
}

/// A new file in `folder` called `name`, or `name (1)` and so on when that
/// one is there. The name is somebody else's: it stays in the folder.
async fn new_file(folder: &Path, name: &str) -> std::io::Result<(PathBuf, tokio::fs::File)> {
    let safe = |letter: char| if letter.is_control() || r#"/\:*?"<>|"#.contains(letter) { '_' } else { letter };
    let name: String = name.chars().map(safe).collect();
    let name = match name.trim().trim_end_matches('.') {
        "" => "file",
        name => name,
    };
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name, String::new()),
    };
    let mut copy = 0;
    loop {
        let path = folder.join(if copy == 0 { name.to_owned() } else { format!("{stem} ({copy}){extension}") });
        match tokio::fs::File::create_new(&path).await {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => copy += 1,
            Err(error) => return Err(error),
        }
    }
}

/// Reads files from disk, off the runtime's threads, into a composer.
async fn stage_paths(events: &Events, key: String, paths: Vec<PathBuf>) -> Result<()> {
    let files = tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| {
                let bytes = std::fs::read(&path).with_context(|| format!("Can't read {}", path.display()))?;
                let name = path
                    .file_name()
                    .map_or_else(|| "file".to_owned(), |name| name.to_string_lossy().into_owned());
                Ok(StagedFile::new(name, bytes.into()))
            })
            .collect::<Result<Vec<_>>>()
    })
    .await??;
    events.emit(Event::Staged { key, files });
    Ok(())
}

fn borrowed<'a>(params: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
    params.iter().map(|(key, value)| (*key, value.as_str())).collect()
}

/// Uploads the files of a form's fields, for only its app to see, and
/// writes them into `answers`.
async fn attach_files(client: &Client, answers: &mut Value, fields: Vec<FormFiles>) -> Result<()> {
    for field in fields {
        let ids = upload_unshared(client, &field.files).await?;
        answers[&field.block_id][&field.action_id]["files"] = ids.iter().map(|id| json!({"id": id})).collect();
    }
    Ok(())
}

async fn sections(client: &Client) -> Result<Vec<Section>> {
    Ok(Section::list(&client.call("users.channelSections.list", &[]).await?))
}

async fn change_sections(client: &Client, change: SectionChange) -> Result<()> {
    let hold = |section: &Option<String>, channel: &str| match section {
        Some(section) => json!([{"channel_section_id": section, "channel_ids": [channel]}]).to_string(),
        None => "[]".to_owned(),
    };
    let moved = async |channel: String, from: Option<String>, to: Option<String>| {
        let (insert, remove) = (hold(&to, &channel), hold(&from, &channel));
        let params = [("insert", insert.as_str()), ("remove", remove.as_str())];
        client.call("users.channelSections.channels.bulkUpdate", &params).await
    };
    match change {
        SectionChange::Make { name, emoji, above, channel } => {
            let mut params = vec![("name", name.as_str()), ("emoji", emoji.as_str())];
            params.extend(above.as_deref().map(|above| ("next_channel_section_id", above)));
            let made = client.call("users.channelSections.create", &params).await?;
            if let Some((channel, from)) = channel {
                let id = made["channel_section_id"].as_str().context("no section in the answer")?;
                moved(channel, from, Some(id.to_owned())).await?;
            }
        }
        SectionChange::Rename { id, name, emoji, above } => {
            let mut params =
                vec![("channel_section_id", id.as_str()), ("name", name.as_str()), ("emoji", emoji.as_str())];
            params.extend(above.as_deref().map(|above| ("next_channel_section_id", above)));
            client.call("users.channelSections.set", &params).await?;
        }
        SectionChange::Raise { id, above } => {
            let params = [("channel_section_id", id.as_str()), ("next_channel_section_id", above.as_str())];
            client.call("users.channelSections.set", &params).await?;
        }
        SectionChange::Delete(id) => {
            client.call("users.channelSections.delete", &[("channel_section_id", id.as_str())]).await?;
        }
        SectionChange::Move { channel, from, to } => {
            moved(channel, from, to).await?;
        }
    }
    Ok(())
}

/// A conversation's bookmarks and folders, in their order.
async fn bookmarks(client: &Client, channel: &str) -> Result<Vec<Bookmark>> {
    let value = client.call("bookmarks.list", &[("channel", channel), ("include_folders", "true")]).await?;
    let mut listed: Vec<&Value> = value["bookmarks"].as_array().into_iter().flatten().collect();
    listed.sort_by_key(|bookmark| bookmark["rank"].as_str().unwrap_or_default());
    Ok(listed.into_iter().filter_map(Bookmark::from_json).collect())
}

/// Uploads `files` without sharing them anywhere yet; their ids.
async fn upload_unshared(client: &Client, files: &[StagedFile]) -> Result<Vec<String>> {
    let (ids, titled) = upload_bytes(client, files, |_, _| {}).await?;
    client.call("files.completeUploadExternal", &[("files", titled.as_str())]).await?;
    Ok(ids)
}

/// Keeps a message on Slack to go out at its time: a draft with a date.
async fn schedule(client: &Client, request: &Schedule) -> Result<ServerDraft> {
    let mut file_ids = request.file_ids.clone();
    if !request.files.is_empty() {
        file_ids.extend(upload_unshared(client, &request.files).await?);
    }
    let mut destination = json!({"channel_id": request.channel});
    if let Some(thread_ts) = &request.thread_ts {
        destination["thread_ts"] = thread_ts.clone().into();
        destination["broadcast"] = request.broadcast.into();
    }
    let blocks = request.blocks.to_string();
    let destinations = json!([destination]).to_string();
    let file_ids = json!(file_ids).to_string();
    let at = request.at.to_string();
    let client_msg_id = uuid::Uuid::new_v4().to_string();
    let changed = chrono::Utc::now().timestamp_millis().to_string();
    let mut params = vec![
        ("blocks", blocks.as_str()),
        ("attachments", "[]"),
        ("destinations", destinations.as_str()),
        ("file_ids", file_ids.as_str()),
        // Slack schedules none that belongs to a conversation's composer.
        ("is_from_composer", "true"),
        ("date_scheduled", at.as_str()),
    ];
    let method = match &request.id {
        Some(id) => {
            params.extend([("draft_id", id.as_str()), ("client_last_updated_ts", changed.as_str())]);
            "drafts.update"
        }
        None => {
            params.push(("client_msg_id", client_msg_id.as_str()));
            "drafts.create"
        }
    };
    let value = client.call(method, &params).await?;
    ServerDraft::from_json(&value["draft"]).with_context(|| format!("{method}: no draft in the answer"))
}

/// Shares `files` in one message as the web client does: each file gets an
/// upload URL, its bytes go there, then one `files.completeUploadExternal`
/// posts them all with the text. Returns the new files' ids.
async fn upload(client: &Client, events: &Events, request: &Upload) -> Result<Vec<String>> {
    let progress = |sent, total| {
        events.emit(Event::UploadProgress {
            client_msg_id: request.client_msg_id.clone(),
            sent,
            total,
        });
    };
    let (ids, shared) = upload_bytes(client, &request.files, progress).await?;
    let blocks = request.blocks.as_ref().map(Value::to_string);
    let mut params = vec![("files", shared.as_str()), ("channel_id", request.channel.as_str())];
    if let Some(thread_ts) = request.thread_ts.as_deref() {
        params.push(("thread_ts", thread_ts));
    }
    if let Some(blocks) = blocks.as_deref() {
        params.push(("blocks", blocks));
    }
    client.call("files.completeUploadExternal", &params).await?;
    Ok(ids)
}

/// Sends the bytes of `files` to Slack, telling `progress` how many of how
/// many are up; their ids, and the list `files.completeUploadExternal`
/// takes to make them files.
async fn upload_bytes(client: &Client, files: &[StagedFile], progress: impl Fn(u64, u64)) -> Result<(Vec<String>, String)> {
    const SLICE: usize = 256 * 1024;
    let total: u64 = files.iter().map(|file| file.bytes.len() as u64).sum();
    let mut sent = 0u64;
    let mut ids = Vec::with_capacity(files.len());
    let mut shared = Vec::with_capacity(files.len());
    for file in files {
        let length = file.bytes.len();
        let value = client
            .call(
                "files.getUploadURLExternal",
                &[("filename", file.name.as_str()), ("length", length.to_string().as_str())],
            )
            .await?;
        let url = value["upload_url"].as_str().context("files.getUploadURLExternal: no upload_url")?;
        let id = value["file_id"].as_str().context("files.getUploadURLExternal: no file_id")?;
        // Slices leave as the connection takes them: that is the progress.
        let bytes = bytes::Bytes::from_owner(file.bytes.clone());
        let (left, mut leaving) = mpsc::unbounded_channel();
        let slices = futures_util::stream::iter((0..length).step_by(SLICE).map(move |start| {
            let end = (start + SLICE).min(length);
            let _ = left.send(end as u64);
            Ok::<_, std::io::Error>(bytes.slice(start..end))
        }));
        let sending = client.upload(url, length as u64, reqwest::Body::wrap_stream(slices));
        tokio::pin!(sending);
        loop {
            tokio::select! {
                Some(end) = leaving.recv() => progress(sent + end, total),
                done = &mut sending => {
                    done.with_context(|| format!("Uploading {}", file.name))?;
                    break;
                }
            }
        }
        sent += length as u64;
        shared.push(json!({"id": id, "title": file.name}));
        ids.push(id.to_owned());
    }
    Ok((ids, Value::Array(shared).to_string()))
}

/// Why a slash command didn't run.
fn command_error(name: &str, code: &str) -> String {
    match code {
        "unknown_command" => {
            format!("{name} isn't a command here. To send it as a message, put a space before the slash.")
        }
        "restricted_in_threads" => format!("{name} doesn't work in threads."),
        "restricted_command" | "restricted_action" => format!("You can't use {name} here."),
        "app_not_reachable" | "service_timeout" | "timeout" | "dispatch_failed" => {
            format!("{name} failed: its app didn't answer.")
        }
        _ => format!("{name} failed ({code})."),
    }
}

/// What the Create a channel form says when Slack refuses the name.
fn create_error(error: &anyhow::Error) -> String {
    let code = error
        .downcast_ref::<api::SlackError>()
        .map(|error| error.0.as_str())
        .unwrap_or_default();
    match code {
        "name_taken" => "That name is already taken by a channel, username, or user group.".to_owned(),
        "invalid_name" | "invalid_name_specials" | "invalid_name_punctuation" => {
            "Channel names can only contain lowercase letters, numbers, hyphens, and underscores.".to_owned()
        }
        "invalid_name_maxlength" => "Channel names can't be longer than 80 characters.".to_owned(),
        "invalid_name_required" => "Don't forget to name your channel.".to_owned(),
        "restricted_action" => "You don't have permission to create channels here.".to_owned(),
        _ => format!("{error:#}"),
    }
}

/// A person as `users.info` has them (status, time zone) and their full
/// profile; the workspace's field definitions label its custom fields.
async fn fetch_profile(client: &Client, events: &Events, user: String) -> Result<()> {
    let info_params = [("user", user.as_str())];
    let profile_params = [("user", user.as_str()), ("include_labels", "true")];
    let (info, profile, team) = tokio::join!(
        client.call("users.info", &info_params),
        client.call("users.profile.get", &profile_params),
        client.call("team.profile.get", &[]),
    );
    if let Some(found) = User::from_json(&info?["user"]) {
        events.emit(Event::Users(vec![found]));
    }
    // Without the definitions the fields keep the labels the profile has.
    let team = team.unwrap_or_else(|error| {
        log::warn!("team.profile.get: {error:#}");
        Value::Null
    });
    let profile = Profile::from_json(&profile?["profile"], &team["profile"]);
    events.emit(Event::Profile { user, profile });
    Ok(())
}

async fn fetch_users(client: &Client, ids: &[String]) -> Result<Vec<User>> {
    let mut users = Vec::new();
    for chunk in ids.chunks(100) {
        let updated: serde_json::Map<String, Value> =
            chunk.iter().map(|id| (id.clone(), json!(0))).collect();
        let value = client
            .edge(
                "users/info",
                json!({
                    "check_interaction": true,
                    "include_profile_only_users": true,
                    "updated_ids": updated,
                }),
            )
            .await?;
        for result in value["results"].as_array().into_iter().flatten() {
            // Slack's system users (Slack, Slackbot) have no canonical
            // avatar; their pictures come with the full profile.
            let system = result["profile"]["avatar_hash"]
                .as_str()
                .is_some_and(|hash| hash.starts_with("sv"));
            let full = if system {
                let id = result["id"].as_str().unwrap_or_default();
                client
                    .call("users.info", &[("user", id)])
                    .await
                    .ok()
                    .map(|value| value["user"].clone())
            } else {
                None
            };
            if let Some(user) = User::from_json(full.as_ref().unwrap_or(result)) {
                users.push(user);
            }
        }
    }
    Ok(users)
}

/// What the web client loads before it draws: the user, the team, the
/// conversations, their unread counts, the sidebar's sections and the
/// people the sidebar names.
async fn boot(client: &Client) -> Result<Boot> {
    let boot = client.call("client.userBoot", &[]).await?;
    let self_id = boot["self"]["id"].as_str().unwrap_or_default().to_owned();
    let team = Team {
        id: boot["team"]["id"].as_str().unwrap_or_default().to_owned(),
        name: boot["team"]["name"].as_str().unwrap_or_default().to_owned(),
        domain: boot["team"]["domain"].as_str().unwrap_or_default().to_owned(),
        icon: ["image_88", "image_68", "image_132"]
            .iter()
            .find_map(|key| boot["team"]["icon"][*key].as_str())
            .filter(|_| boot["team"]["icon"]["image_default"].as_bool() != Some(true))
            .map(str::to_owned),
        huddles: boot["team"]["prefs"]["allow_huddles"] != false,
    };
    let open: Vec<String> = boot["is_open"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();
    let mut conversations: Vec<Conversation> = Vec::new();
    for key in ["channels", "ims", "mpims", "groups"] {
        for value in boot[key].as_array().into_iter().flatten() {
            if let Some(mut conversation) = Conversation::from_json(value) {
                if conversation.is_dm() {
                    conversation.is_open = open.contains(&conversation.id)
                        || value["is_open"].as_bool().unwrap_or(false);
                }
                if !conversations.iter().any(|c| c.id == conversation.id) {
                    conversations.push(conversation);
                }
            }
        }
    }
    let starred: Vec<String> = boot["starred"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();

    let (counts, sections) = tokio::join!(
        client.call(
            "client.counts",
            &[
                ("thread_counts_by_channel", "true"),
                ("org_wide_aware", "true"),
                ("include_file_channels", "true"),
                ("include_all_unreads", "true"),
            ],
        ),
        client.call("users.channelSections.list", &[]),
    );
    let mut counts_out = Vec::new();
    if let Ok(counts) = counts {
        for key in ["channels", "mpims", "ims"] {
            for value in counts[key].as_array().into_iter().flatten() {
                counts_out.push(Count {
                    id: value["id"].as_str().unwrap_or_default().to_owned(),
                    last_read: value["last_read"].as_str().unwrap_or_default().to_owned(),
                    latest: value["latest"].as_str().unwrap_or_default().to_owned(),
                    has_unreads: value["has_unreads"].as_bool().unwrap_or(false),
                    mentions: value["mention_count"].as_u64().unwrap_or(0) as u32,
                });
            }
        }
    }
    // Group DMs the boot left out but the counts know about.
    let missing: Vec<String> = counts_out
        .iter()
        .filter(|count| !conversations.iter().any(|c| c.id == count.id))
        .map(|count| count.id.clone())
        .collect();
    for id in missing.iter().take(30) {
        if let Ok(value) = client.call("conversations.info", &[("channel", id)]).await
            && let Some(conversation) = Conversation::from_json(&value["channel"])
        {
            conversations.push(conversation);
        }
    }

    let sections = sections.map(|value| Section::list(&value)).unwrap_or_default();

    // The people the sidebar names: ourselves, DM partners, group members.
    let mut wanted: Vec<String> = vec![self_id.clone()];
    for conversation in &conversations {
        if let Some(user) = conversation.im_user() {
            wanted.push(user.to_owned());
        }
        wanted.extend(conversation.members.iter().cloned());
    }
    wanted.sort();
    wanted.dedup();
    let mut users = fetch_users(client, &wanted).await.unwrap_or_default();
    if let Some(me) = User::from_json(&boot["self"])
        && !users.iter().any(|user| user.id == me.id)
    {
        users.push(me);
    }

    Ok(Boot {
        self_id,
        standing: Standing::from_json(&boot["self"]),
        notify: NotifyPrefs::from_json(&boot["prefs"]["all_notifications_prefs"]),
        mute_sounds: boot["prefs"]["mute_sounds"].as_bool().unwrap_or(false),
        theme: boot["prefs"]["ia_theme"].as_str().unwrap_or_default().to_owned(),
        team,
        conversations,
        users,
        counts: counts_out,
        sections,
        starred,
        my_groups: boot["subteams"]["self"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect(),
    })
}

async fn emoji(client: &Client) -> Result<HashMap<String, CustomEmoji>> {
    let value = client.call("emoji.list", &[("include_categories", "false")]).await?;
    let raw = value["emoji"].as_object().cloned().unwrap_or_default();
    let mut out = HashMap::with_capacity(raw.len());
    for (name, target) in &raw {
        let Some(target) = target.as_str() else { continue };
        let resolved = match target.strip_prefix("alias:") {
            Some(alias) => match raw.get(alias).and_then(Value::as_str) {
                Some(url) if !url.starts_with("alias:") => CustomEmoji::Url(url.to_owned()),
                _ => match crate::richtext::emoji_by_name(alias, None) {
                    Some(unicode) => CustomEmoji::Unicode(unicode),
                    None => continue,
                },
            },
            None => CustomEmoji::Url(target.to_owned()),
        };
        out.insert(name.clone(), resolved);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::new_file;

    /// Whatever a file is called on Slack, it lands in the folder, and
    /// beside those there rather than over them.
    #[tokio::test]
    async fn files_are_saved_in_the_folder_only() {
        let folder = std::env::temp_dir().join(format!("rlack-new-file-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let cases = [
            ("clip.mp4", "clip.mp4"),
            ("clip.mp4", "clip (1).mp4"),
            ("clip.mp4", "clip (2).mp4"),
            ("../../up.exe", ".._.._up.exe"),
            (r"C:\Windows\x.dll", "C__Windows_x.dll"),
            (" notes. ", "notes"),
            ("..", "file"),
            ("", "file (1)"),
            (".env", ".env"),
        ];
        for (name, saved) in cases {
            let (path, _) = new_file(&folder, name).await.unwrap();
            assert_eq!(path, folder.join(saved), "{name:?}");
            assert!(path.is_file(), "{name:?}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
