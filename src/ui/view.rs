//! What the window remembers per workspace between frames: drafts,
//! measured message heights, the message being edited, open pickers.

use std::collections::{HashMap, HashSet};

use crate::model::FileInfo;

#[derive(Default, Clone)]
pub struct Draft {
    pub text: String,
    /// `(label, user id)` for each `@label` picked from the suggestions.
    pub mentions: Vec<(String, String)>,
    pub broadcast: bool,
    pub suggestion: usize,
    /// The text when Esc closed the suggestions; they stay closed until it
    /// changes.
    pub dismissed: Option<String>,
}

/// A sent message being edited: its text as typed, and the `(label, id)`
/// of whom it mentions.
#[derive(Clone, Debug)]
pub struct Editing {
    pub channel: String,
    pub ts: String,
    pub text: String,
    pub mentions: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PickerTarget {
    Reaction { channel: String, ts: String },
    Composer { key: String },
    /// The emoji of the Set a status dialog.
    Status,
    /// The emoji of a sidebar section.
    Section,
}

/// The compact profile card that shows while the pointer rests on a name
/// or picture in a message.
#[derive(Clone, Debug)]
pub struct HoverCard {
    pub user: String,
    /// Where the name or picture is.
    pub anchor: egui::Rect,
    /// When the pointer came onto it.
    pub since: f64,
    /// The card, once shown.
    pub card: Option<egui::Rect>,
}

/// The Set a status dialog.
#[derive(Clone, Debug, Default)]
pub struct StatusForm {
    /// `:name:`, empty for none yet.
    pub emoji: String,
    pub text: String,
    pub clear_after: ClearAfter,
}

/// When Slack clears a status, as the dialog offers it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClearAfter {
    Never,
    HalfHour,
    Hour,
    FourHours,
    #[default]
    Today,
    Week,
}

/// The form of Create a channel.
#[derive(Clone, Debug, Default)]
pub struct NewChannel {
    pub name: String,
    pub private: bool,
    pub description: String,
}

/// The form of a conversation's bookmark: `id` names the one that changes.
#[derive(Clone, Debug, Default)]
pub struct BookmarkForm {
    pub channel: String,
    pub id: Option<String>,
    pub link: String,
    pub title: String,
    pub emoji: Option<String>,
}

/// The form of a sidebar section: `id` names the one that changes, and
/// `channel` a conversation to move into a new one.
#[derive(Clone, Debug, Default)]
pub struct SectionForm {
    pub id: Option<String>,
    pub name: String,
    /// `:name:`, empty for none.
    pub emoji: String,
    pub channel: Option<String>,
}

/// The Add people dialog: the channel, who is chosen and the search.
#[derive(Clone, Debug, Default)]
pub struct AddPeople {
    pub channel: String,
    pub people: Vec<String>,
    pub query: String,
    pub suggestion: usize,
}

/// A change to a channel everyone there sees, asked about first.
#[derive(Clone, Debug)]
pub enum ChannelChange {
    /// Takes this person out.
    Remove(String),
    Archive,
}

/// The dialog over the window, if any.
#[derive(Clone, Debug)]
pub enum Modal {
    CreateChannel(NewChannel),
    /// Adding a bookmark, or changing one.
    Bookmark(BookmarkForm),
    AddPeople(AddPeople),
    /// Making a sidebar section, or changing one.
    Section(SectionForm),
    /// "Delete this section?", by id.
    DeleteSection(String),
    Change { channel: String, change: ChannelChange },
    /// Preferences, on one of its sections.
    Preferences(Preferences),
    /// A channel's details: its about tab, or its members; and the name,
    /// topic or description being edited, with its text.
    ChannelDetails {
        channel: String,
        members: bool,
        editing: Option<(crate::backend::ChannelField, String)>,
    },
}

/// A section of Preferences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PrefsSection {
    #[default]
    Notifications,
    Appearance,
    Agents,
}

/// The Preferences dialog: its section, and the keywords being typed
/// (saved once the field lets go of the keyboard).
#[derive(Clone, Debug, Default)]
pub struct Preferences {
    pub section: PrefsSection,
    pub keywords: Option<String>,
}

/// The New message view: who it goes to and the recipient search; the
/// first message is the draft under [`crate::workspace::NEW_MESSAGE`].
#[derive(Clone, Debug, Default)]
pub struct NewMessage {
    pub recipients: Vec<String>,
    pub query: String,
    pub suggestion: usize,
}

/// The tab the Directories page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DirectoryTab {
    People,
    #[default]
    Channels,
    Groups,
}

/// Which channels the Directories page shows of those Slack found: its
/// "All channels" filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Membership {
    #[default]
    All,
    Mine,
    Others,
}

/// The Directories page: its tab and each tab's search.
#[derive(Clone, Debug, Default)]
pub struct Directory {
    pub tab: DirectoryTab,
    pub channels: String,
    pub membership: Membership,
    pub people: String,
    pub groups: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SidebarMode {
    #[default]
    Home,
    Dms,
    /// The Activity page, over the sidebar and the main pane.
    Activity,
    Files,
}

/// The tab Drafts & sent shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DraftsTab {
    #[default]
    Drafts,
    Scheduled,
    Sent,
}

/// A conversation's tabs beside its messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    /// An app's Home.
    Home,
    Pins,
}

/// The dialog that asks when a message goes out: which, and the date and
/// time picked.
pub struct ScheduleForm {
    pub what: Scheduling,
    pub when: crate::blockkit::Field,
}

/// What is being scheduled.
#[derive(Clone, Debug)]
pub enum Scheduling {
    /// What a composer holds.
    Composer { channel: String, thread_ts: Option<String> },
    /// A message already scheduled, by id: another time.
    Again(String),
}

/// A form an app opened, over the window: what is filled in is kept by
/// [`super::controls`].
pub struct Form {
    pub view: crate::blockkit::View,
    /// On its way to the app.
    pub busy: bool,
    /// What is wrong with its fields, by block, and with it in general.
    pub errors: HashMap<String, String>,
    pub error: Option<String>,
    /// Scroll to the first field with an error.
    pub reveal: bool,
}

impl Form {
    pub fn new(view: crate::blockkit::View) -> Self {
        Self {
            view,
            busy: false,
            errors: HashMap::new(),
            error: None,
            reveal: false,
        }
    }
}

#[derive(Default)]
pub struct ViewState {
    /// The forms apps opened, each over the one before.
    pub forms: Vec<Form>,
    /// An app's element used, waiting for "Are you sure?".
    pub confirm_use: Option<crate::blockkit::Interaction>,
    pub drafts: HashMap<String, Draft>,
    /// `pane:ts` → (message version, width, height).
    pub heights: HashMap<String, (u32, f32, f32)>,
    /// Channels whose history just grew at the top.
    pub prepended: HashSet<String>,
    /// Each channel's read mark as it was when opened, for the "New" line.
    pub unread_from: HashMap<String, String>,
    pub last_content_height: HashMap<String, f32>,
    pub last_offset: HashMap<String, f32>,
    pub forced_offset: HashMap<String, f32>,
    /// A conversation scrolling to its first message at or after a time
    /// (Unix seconds), loading older pages until it gets there.
    pub jump: HashMap<String, f64>,
    /// The "Jump to a specific date" dialog: its conversation and date.
    pub jump_picker: Option<(String, jiff::civil::Date)>,
    pub editing: Option<Editing>,
    pub confirm_delete: Option<(String, String)>,
    /// "Remove all saved items?" is asked.
    pub confirm_clear_saved: bool,
    /// The thread window the open dialogs and popovers belong to (its
    /// `(channel, thread ts)`); `None` for the main window.
    pub overlay_owner: Option<(String, String)>,
    pub picker: Option<(PickerTarget, egui::Pos2)>,
    pub picker_query: String,
    /// The picker's skin tone choices are showing in its footer.
    pub picker_tones: bool,
    pub collapsed: HashSet<String>,
    pub sidebar: SidebarMode,
    /// The sidebar row Alt+↑ or Alt+↓ just moved to, for the sidebar to
    /// scroll to.
    pub reveal: Option<super::sidebar::Row>,
    pub search: String,
    pub search_index: usize,
    pub last_typing: f64,
    /// The draft key whose composer takes the keyboard next frame.
    pub focus: Option<String>,
    /// Whether the composers show the formatting bar ("Aa").
    pub format_bar: bool,
    /// The picture, sound or video open in the full-window viewer.
    pub viewer: Option<Viewer>,
    pub file_dialog: Option<FileDialog>,
    /// Files opened this session, newest first, for the Files view.
    pub recent_files: Vec<FileInfo>,
    /// The Files view's search field.
    pub file_search: String,
    pub modal: Option<Modal>,
    pub new_message: NewMessage,
    pub directory: Directory,
    /// The person whose profile is open in the right-hand panel.
    pub profile: Option<String>,
    pub hover_card: Option<HoverCard>,
    pub status: Option<StatusForm>,
    pub drafts_tab: DraftsTab,
    /// The Forward this message dialog.
    pub forward: Option<ForwardForm>,
    pub schedule: Option<ScheduleForm>,
    /// The conversation showing another tab than its messages.
    pub tab: Option<(String, Tab)>,
    /// A message drawn as if the pointer were on it, toolbar and all (the
    /// snapshot mode's `RLACK_HOVER`).
    pub hover: Option<String>,
}

/// What the Forward dialog passes on.
#[derive(Clone, Debug)]
pub enum Forwarding {
    Message { channel: String, ts: String },
    File(Box<FileInfo>),
}

/// The file open in the full-window viewer.
#[derive(Clone, Debug)]
pub struct Viewer {
    pub file: FileInfo,
    /// The conversation and thread of the message it was opened from.
    pub from: Option<(String, String)>,
}

/// A dialog about a file.
#[derive(Clone, Debug)]
pub struct FileDialog {
    pub file: FileInfo,
    pub kind: FileDialogKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDialogKind {
    Details,
    /// Choosing which of a video's pictures stands for it.
    Thumbnail,
    /// "Are you sure you want to delete this file?"
    Delete,
}

/// The Forward dialog: what is passed on, where it goes, and the note above
/// it.
#[derive(Clone, Debug)]
pub struct ForwardForm {
    pub what: Forwarding,
    pub query: String,
    pub suggestion: usize,
    pub to: Option<crate::backend::Recipient>,
    pub text: String,
    /// Waiting for Slack to share it.
    pub sending: bool,
}

impl ForwardForm {
    pub fn new(what: Forwarding) -> Self {
        Self { what, query: String::new(), suggestion: 0, to: None, text: String::new(), sending: false }
    }
}

impl ViewState {
    pub fn draft(&mut self, key: &str) -> &mut Draft {
        self.drafts.entry(key.to_owned()).or_default()
    }

    /// Which of the dialogs and popovers drawn over a window are open.
    pub fn overlays(&self) -> [bool; 8] {
        [
            self.picker.is_some(),
            self.confirm_delete.is_some(),
            self.forward.is_some(),
            self.schedule.is_some(),
            self.hover_card.is_some(),
            self.viewer.is_some(),
            self.file_dialog.is_some(),
            self.status.is_some(),
        ]
    }

    /// After drawing a window: one that opened an overlay owns them, so
    /// they are drawn over it (`owner` names a thread window; `None` is the
    /// main one).
    pub fn claim_overlays(&mut self, before: [bool; 8], owner: Option<&(String, String)>) {
        if self.overlays().iter().zip(before).any(|(now, was)| *now && !was) {
            self.overlay_owner = owner.cloned();
        }
    }
}
