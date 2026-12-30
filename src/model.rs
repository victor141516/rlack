//! The app's own types. Views never touch Slack's JSON; the backend
//! translates it here.

use std::collections::HashSet;

use serde_json::Value;

use crate::blockkit::Element;
use crate::media::Source;
use crate::posting::{Posting, Standing};
use crate::richtext::{self, Block, Inline};

#[derive(Clone, Debug, Default)]
pub struct Team {
    pub id: String,
    pub name: String,
    pub domain: String,
    pub icon: Option<String>,
    /// The workspace has huddles.
    pub huddles: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConvKind {
    Channel { private: bool },
    Im { user: String },
    Mpim,
}

#[derive(Clone, Debug)]
pub struct Conversation {
    pub id: String,
    pub name: String,
    pub kind: ConvKind,
    pub members: Vec<String>,
    pub is_member: bool,
    pub is_archived: bool,
    pub is_open: bool,
    pub is_general: bool,
    pub topic: String,
    pub purpose: String,
    pub created: i64,
    pub creator: String,
    pub posting: Posting,
    pub last_read: String,
    pub latest: String,
    pub has_unreads: bool,
    pub mentions: u32,
}

impl Conversation {
    pub fn from_json(value: &Value) -> Option<Self> {
        let id = value["id"].as_str()?.to_owned();
        let flag = |key: &str| value[key].as_bool().unwrap_or(false);
        let kind = if flag("is_im") {
            ConvKind::Im {
                user: value["user"].as_str().unwrap_or_default().to_owned(),
            }
        } else if flag("is_mpim") {
            ConvKind::Mpim
        } else {
            ConvKind::Channel {
                private: flag("is_private") || flag("is_group"),
            }
        };
        let members = value["members"]
            .as_array()
            .map(|members| {
                members
                    .iter()
                    .filter_map(|member| member.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            id,
            name: value["name"].as_str().unwrap_or_default().to_owned(),
            kind,
            members,
            is_member: value["is_member"].as_bool().unwrap_or(true),
            is_archived: flag("is_archived"),
            is_open: value["is_open"].as_bool().unwrap_or(true),
            is_general: flag("is_general"),
            topic: value["topic"]["value"].as_str().unwrap_or_default().to_owned(),
            purpose: value["purpose"]["value"].as_str().unwrap_or_default().to_owned(),
            created: value["created"].as_i64().unwrap_or_default(),
            creator: value["creator"].as_str().unwrap_or_default().to_owned(),
            posting: Posting::from_json(value),
            last_read: value["last_read"].as_str().unwrap_or("0000000000.000000").to_owned(),
            latest: String::new(),
            has_unreads: false,
            mentions: 0,
        })
    }

    pub fn is_channel(&self) -> bool {
        matches!(self.kind, ConvKind::Channel { .. })
    }

    pub fn is_dm(&self) -> bool {
        !self.is_channel()
    }

    pub fn im_user(&self) -> Option<&str> {
        match &self.kind {
            ConvKind::Im { user } => Some(user),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct User {
    pub id: String,
    pub name: String,
    pub real_name: String,
    pub display_name: String,
    pub avatar: Option<String>,
    pub avatar_large: Option<String>,
    pub title: String,
    pub is_bot: bool,
    pub is_app_user: bool,
    pub deleted: bool,
    pub always_active: bool,
    pub status_emoji: String,
    pub status_text: String,
    /// When Slack clears the status (Unix seconds), 0 for never.
    pub status_expiration: i64,
    /// `Central European Time`, and its offset from UTC in seconds.
    pub tz_label: String,
    pub tz_offset: Option<i32>,
}

impl User {
    pub fn from_json(value: &Value) -> Option<Self> {
        let profile = &value["profile"];
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let id = value["id"].as_str()?.to_owned();
        // The edge cache answers with "canonical avatars": no image URLs,
        // only the hash the web client builds them from.
        let canonical = |size: u32| {
            let hash = profile["avatar_hash"].as_str()?;
            let team = value["team_id"].as_str().or_else(|| profile["team"].as_str())?;
            Some(format!("https://ca.slack-edge.com/{team}-{id}-{hash}-{size}"))
        };
        let avatar = ["image_72", "image_48", "image_192", "image_32"]
            .iter()
            .find_map(|key| profile[*key].as_str())
            .map(str::to_owned)
            .or_else(|| canonical(72));
        Some(Self {
            id: id.clone(),
            name: text(&value["name"]),
            real_name: profile["real_name"]
                .as_str()
                .or_else(|| value["real_name"].as_str())
                .unwrap_or_default()
                .to_owned(),
            display_name: text(&profile["display_name"]),
            avatar,
            avatar_large: profile["image_192"]
                .as_str()
                .or_else(|| profile["image_512"].as_str())
                .map(str::to_owned)
                .or_else(|| canonical(192)),
            title: text(&profile["title"]),
            is_bot: value["is_bot"].as_bool().unwrap_or(false) || profile["bot_id"].is_string(),
            is_app_user: value["is_app_user"].as_bool().unwrap_or(false),
            deleted: value["deleted"].as_bool().unwrap_or(false),
            always_active: profile["always_active"].as_bool().unwrap_or(false),
            status_emoji: text(&profile["status_emoji"]),
            status_text: text(&profile["status_text"]),
            status_expiration: profile["status_expiration"].as_i64().unwrap_or(0),
            tz_label: text(&value["tz_label"]),
            tz_offset: value["tz_offset"].as_i64().map(|offset| offset as i32),
        })
    }

    /// The name Slack shows: the display name, else the full name.
    pub fn label(&self) -> &str {
        if !self.display_name.is_empty() {
            &self.display_name
        } else if !self.real_name.is_empty() {
            &self.real_name
        } else {
            &self.name
        }
    }

    /// Bots and Slack's own apps live in the sidebar's Apps section.
    pub fn is_app(&self) -> bool {
        self.is_bot || self.is_app_user || self.id == "USLACK" || self.id == "USLACKBOT"
    }
}

/// What only the full profile (`users.profile.get`) tells about a person:
/// how to reach them and the workspace's own fields, for "About me".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub email: String,
    pub phone: String,
    /// The filled-in custom fields, in the workspace's order.
    pub fields: Vec<ProfileField>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileField {
    pub label: String,
    pub value: String,
    pub kind: FieldKind,
}

/// How a custom field's value reads.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Text,
    /// `YYYY-MM-DD`.
    Date,
    /// A URL, shown as its text when it has one.
    Link { text: String },
    /// Comma-separated user ids.
    Users,
}

impl Profile {
    /// `users.profile.get`'s `profile` (asked `include_labels`), its fields
    /// labelled and ordered by `team.profile.get`'s `profile`. Fields the
    /// workspace hides or keeps in the header (name pronunciation, which
    /// the panel leaves out) are skipped.
    pub fn from_json(profile: &Value, team: &Value) -> Self {
        let text = |v: &Value| v.as_str().unwrap_or_default().trim().to_owned();
        let definitions = team["fields"].as_array().map(Vec::as_slice).unwrap_or_default();
        let header_sections: Vec<&str> = team["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|section| section["section_type"] == "header")
            .filter_map(|section| section["id"].as_str())
            .collect();
        let mut fields: Vec<(i64, ProfileField)> = profile["fields"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, field)| {
                let value = text(&field["value"]);
                if value.is_empty() {
                    return None;
                }
                let definition = definitions.iter().find(|definition| definition["id"] == id.as_str());
                if let Some(definition) = definition
                    && (definition["is_hidden"].as_bool() == Some(true)
                        || definition["section_id"]
                            .as_str()
                            .is_some_and(|section| header_sections.contains(&section)))
                {
                    return None;
                }
                let label = definition
                    .and_then(|definition| definition["label"].as_str())
                    .or_else(|| field["label"].as_str())
                    .unwrap_or(id)
                    .to_owned();
                let kind = match definition.and_then(|definition| definition["type"].as_str()) {
                    Some("date") => FieldKind::Date,
                    Some("link") => FieldKind::Link { text: text(&field["alt"]) },
                    Some("user") => FieldKind::Users,
                    _ => FieldKind::Text,
                };
                let order = definition
                    .and_then(|definition| definition["ordering"].as_i64())
                    .unwrap_or(i64::MAX);
                Some((order, ProfileField { label, value, kind }))
            })
            .collect();
        fields.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.label.cmp(&b.1.label)));
        Self {
            email: text(&profile["email"]),
            phone: text(&profile["phone"]),
            fields: fields.into_iter().map(|(_, field)| field).collect(),
        }
    }
}

#[cfg(test)]
mod profile_tests {
    use serde_json::json;

    use super::{FieldKind, Profile, ProfileField};

    /// `team.profile.get` of the test workspace, trimmed to a few fields.
    fn team() -> serde_json::Value {
        json!({
            "fields": [
                {"id": "Xf0CU4RNLW84", "ordering": 0, "field_name": "Start Date", "label": "Start Date",
                 "hint": "", "type": "date", "possible_values": null, "is_hidden": false,
                 "section_id": "Ps0CTJJMAFM5"},
                {"id": "Xf0CTTPC8ZMH", "ordering": 1, "field_name": "managerId", "label": "Manager",
                 "hint": "", "type": "user", "possible_values": null, "is_hidden": false,
                 "section_id": "Ps0CU3M38VRA"},
                {"id": "Xf0CTJJNNB8F", "ordering": 3, "field_name": "department", "label": "Department",
                 "hint": "", "type": "text", "possible_values": null, "is_hidden": true,
                 "section_id": "Ps0CUUBFEXJ4"},
                {"id": "Xf0CTKP6L2FR", "ordering": 3, "field_name": "Name Pronunciation",
                 "label": "Name Pronunciation", "hint": "", "type": "text", "possible_values": null,
                 "is_hidden": false, "section_id": "Ps0CTZQJRNV8"},
                {"id": "Xf0CUUBGQP9N", "ordering": 2, "field_name": "", "label": "Website",
                 "hint": "", "type": "link", "possible_values": null, "is_hidden": false,
                 "section_id": "Ps0CTJJMAFM5"}
            ],
            "sections": [
                {"id": "Ps0CTJJMAFM5", "team_id": "T0CUUBJE9JL", "section_type": "additional_info",
                 "label": "About me", "order": 5, "is_hidden": false},
                {"id": "Ps0CTZQJRNV8", "team_id": "T0CUUBJE9JL", "section_type": "header",
                 "label": "Header", "order": 1, "is_hidden": false}
            ]
        })
    }

    #[test]
    fn profile_with_custom_fields() {
        let profile = json!({
            "title": "", "phone": "+34 600 000 000", "skype": "", "real_name": "Víctor Fernández",
            "display_name": "", "status_text": "", "status_emoji": "", "status_expiration": 0,
            "email": "victor.fernandez.gabriel@gmail.com",
            "fields": {
                "Xf0CUUBGQP9N": {"value": "https://example.com", "alt": "My site", "label": "Website"},
                "Xf0CU4RNLW84": {"value": "2026-12-01", "alt": "", "label": "Start Date"},
                "Xf0CTTPC8ZMH": {"value": "U0CTZQN8VPU", "alt": "", "label": "Manager"},
                "Xf0CTJJNNB8F": {"value": "Engineering", "alt": "", "label": "Department"},
                "Xf0CTKP6L2FR": {"value": "VIC-tor", "alt": "", "label": "Name Pronunciation"},
                "Xf0UNKNOWN01": {"value": "Blue", "alt": "", "label": "Favourite colour"},
                "Xf0CU0EMPTY0": {"value": "", "alt": "", "label": "Empty"}
            }
        });
        let profile = Profile::from_json(&profile, &team());
        assert_eq!(profile.email, "victor.fernandez.gabriel@gmail.com");
        assert_eq!(profile.phone, "+34 600 000 000");
        assert_eq!(
            profile.fields,
            vec![
                ProfileField { label: "Start Date".into(), value: "2026-12-01".into(), kind: FieldKind::Date },
                ProfileField { label: "Manager".into(), value: "U0CTZQN8VPU".into(), kind: FieldKind::Users },
                ProfileField {
                    label: "Website".into(),
                    value: "https://example.com".into(),
                    kind: FieldKind::Link { text: "My site".into() },
                },
                ProfileField { label: "Favourite colour".into(), value: "Blue".into(), kind: FieldKind::Text },
            ]
        );
    }

    #[test]
    fn profile_without_fields() {
        // What the test workspace answers for its only member.
        let profile = json!({
            "title": "", "phone": "", "skype": "", "real_name": "Víctor Fernández",
            "real_name_normalized": "Victor Fernandez", "display_name": "", "display_name_normalized": "",
            "fields": {}, "status_text": "", "status_emoji": "", "status_emoji_display_info": [],
            "status_expiration": 0, "status_clear_on_focus_end": false, "avatar_hash": "b01f9429c1f9",
            "email": "victor.fernandez.gabriel@gmail.com", "first_name": "Víctor", "last_name": "Fernández"
        });
        let profile = Profile::from_json(&profile, &serde_json::Value::Null);
        assert_eq!(profile.email, "victor.fernandez.gabriel@gmail.com");
        assert!(profile.phone.is_empty());
        assert!(profile.fields.is_empty());
    }
}

#[derive(Clone, Debug)]
pub struct Reaction {
    pub name: String,
    pub count: u32,
    pub users: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct FileInfo {
    pub id: String,
    pub name: String,
    pub title: String,
    pub mimetype: String,
    pub filetype: String,
    pub pretty_type: String,
    pub size: u64,
    pub url_private: Option<String>,
    /// Where it is fetched from to be kept.
    pub download: Option<String>,
    pub permalink: Option<String>,
    /// In your starred files.
    pub starred: bool,
    /// Only its place in the message is left.
    pub deleted: bool,
    /// A thumbnail at most 480 wide and its size.
    pub thumb: Option<(String, f32, f32)>,
    /// Who shared it, and when (seconds since the epoch).
    pub user: String,
    pub created: f64,
    /// The channels, private channels and DMs it was shared in.
    pub shared_in: Vec<String>,
    /// The messages it was shared in, the first one first; only
    /// `files.info` tells them.
    pub shares: Vec<FileShare>,
    /// For sound and video rlack can play: where from.
    pub playback: Option<Source>,
    /// How long it lasts in seconds, and how loud along the way (to 100).
    pub duration: f64,
    pub wave: Vec<u8>,
}

/// A message a file was shared in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileShare {
    pub channel: String,
    pub ts: String,
    pub thread_ts: Option<String>,
    pub user: String,
}

impl FileShare {
    /// `value` holds them by who can see the conversation, then by the
    /// conversation.
    fn list(value: &Value) -> Vec<Self> {
        let conversations = ["public", "private"].iter().flat_map(|kind| value[*kind].as_object().into_iter().flatten());
        let mut shares: Vec<Self> = conversations
            .flat_map(|(channel, shares)| shares.as_array().into_iter().flatten().map(move |share| (channel, share)))
            // Those of a channel's folders have no message to go to.
            .filter(|(_, share)| share["is_silent_share"] != true)
            .filter_map(|(channel, share)| {
                Some(Self {
                    channel: channel.clone(),
                    ts: share["ts"].as_str()?.to_owned(),
                    thread_ts: share["thread_ts"].as_str().map(str::to_owned),
                    user: share["share_user_id"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect();
        shares.sort_by(|a, b| a.ts.cmp(&b.ts));
        shares
    }
}

/// Where Slack has a file's sound or video in a form rlack plays: sound as
/// AAC; video as an MP4, or for the larger ones and other formats as a
/// stream. `None` while Slack prepares it, and for what it leaves as is.
fn playback(value: &Value) -> Option<Source> {
    /// The largest MP4 fetched whole.
    const WHOLE: u64 = 32 << 20;
    let address = |key: &str| value[key].as_str().map(str::to_owned);
    let mimetype = value["mimetype"].as_str().unwrap_or_default();
    if mimetype.starts_with("audio/") || value["media_display_type"] == "audio" {
        let own = address("url_private").filter(|_| mimetype == "audio/mp4");
        return address("aac").or(own).map(Source::Whole);
    }
    if !mimetype.starts_with("video/") {
        return None;
    }
    let small = value["size"].as_u64().unwrap_or_default() <= WHOLE;
    let whole = address("mp4").map(Source::Whole);
    let stream = address("hls").map(Source::Stream);
    if small { whole.or(stream) } else { stream.or(whole) }
}

impl FileInfo {
    pub fn from_json(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        let thumb = ["thumb_480", "thumb_360", "thumb_720", "thumb_160", "thumb_video"]
            .iter()
            .find_map(|key| {
                // One chosen among a video's pictures has an address apart.
                let url = value[format!("{key}_ts")].as_str().or_else(|| value[*key].as_str())?;
                let width = value[format!("{key}_w")].as_f64().unwrap_or(360.0) as f32;
                let height = value[format!("{key}_h")].as_f64().unwrap_or(240.0) as f32;
                Some((url.to_owned(), width, height))
            });
        Some(Self {
            id: value["id"].as_str()?.to_owned(),
            name: text("name"),
            title: text("title"),
            mimetype: text("mimetype"),
            filetype: text("filetype"),
            pretty_type: text("pretty_type"),
            size: value["size"].as_u64().unwrap_or(0),
            url_private: value["url_private"].as_str().map(str::to_owned),
            download: value["url_private_download"].as_str().map(str::to_owned),
            permalink: value["permalink"].as_str().map(str::to_owned),
            starred: value["is_starred"] == true,
            deleted: value["mode"] == "tombstone" || value["file_access"] == "file_not_found",
            thumb,
            user: text("user"),
            created: value["created"].as_f64().unwrap_or(0.0),
            shared_in: ["channels", "groups", "ims"]
                .iter()
                .flat_map(|key| value[*key].as_array().into_iter().flatten())
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect(),
            shares: FileShare::list(&value["shares"]),
            playback: playback(value),
            duration: value["duration_ms"].as_f64().unwrap_or_default() / 1000.0,
            wave: value["audio_wave_samples"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|tall| tall.as_f64().unwrap_or_default().clamp(0.0, 100.0) as u8)
                .collect(),
        })
    }

    /// What it goes by: its title, or without one its name.
    pub fn label(&self) -> &str {
        if self.title.is_empty() { &self.name } else { &self.title }
    }

    pub fn is_video(&self) -> bool {
        self.mimetype.starts_with("video/")
    }

    /// The files in a `files.list` response, a `search.files` response or
    /// a `stars.list` response (only its starred files).
    pub fn list_from_json(value: &Value) -> Vec<Self> {
        let files = value["files"]["matches"]
            .as_array()
            .or_else(|| value["files"].as_array());
        match files {
            Some(files) => files.iter().filter_map(Self::from_json).collect(),
            None => value["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|item| item["type"] == "file")
                .filter_map(|item| Self::from_json(&item["file"]))
                .collect(),
        }
    }

    /// A Slack canvas (`quip` is its older name).
    pub fn is_canvas(&self) -> bool {
        matches!(self.filetype.as_str(), "canvas" | "quip")
    }

    pub fn is_list(&self) -> bool {
        self.filetype == "list"
    }

    pub fn is_image(&self) -> bool {
        self.mimetype.starts_with("image/") && self.thumb.is_some()
    }
}

/// A legacy attachment (bots, link unfurls).
#[derive(Clone, Debug)]
pub struct Attachment {
    pub id: String,
    /// What its app calls it.
    pub callback_id: String,
    pub color: Option<String>,
    pub service_name: String,
    pub service_icon: Option<String>,
    pub author: String,
    pub title: String,
    pub title_link: Option<String>,
    pub pretext: Vec<Block>,
    pub body: Vec<Block>,
    pub image: Option<(String, f32, f32)>,
    pub thumb: Option<String>,
    pub footer: String,
    pub footer_icon: Option<String>,
    /// `(title, value, short)`; short fields sit two to a row.
    pub fields: Vec<(String, Vec<Block>, bool)>,
    /// A link preview (Slack's unfurl), drawn as a card rather than with
    /// the coloured bar.
    pub unfurl: bool,
    /// A forwarded message or a message link's preview, drawn as Slack's
    /// shared-message card.
    pub shared: Option<SharedMessage>,
}

/// The message inside a forward (an `is_msg_unfurl` attachment): who wrote
/// it, where and when; its text is the attachment's body.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedMessage {
    pub author: String,
    pub author_name: String,
    pub author_icon: Option<String>,
    pub channel: String,
    pub ts: String,
    /// The thread it belongs to (its own ts for a thread's parent).
    pub thread_ts: Option<String>,
}

impl Section {
    /// The sections of `users.channelSections.list`, in their order.
    pub fn list(value: &Value) -> Vec<Self> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let sections = value["channel_sections"].as_array().into_iter().flatten();
        sections
            .map(|section| Self {
                id: text(&section["channel_section_id"]),
                name: richtext::decode_entities(&text(&section["name"])),
                kind: text(&section["type"]),
                emoji: text(&section["emoji"]),
                channel_ids: section["channel_ids_page"]["channel_ids"].as_array().into_iter().flatten().map(text).collect(),
            })
            .collect()
    }

    /// One the person made, rather than Slack's.
    pub fn is_own(&self) -> bool {
        self.kind == "standard"
    }
}

impl SharedMessage {
    fn from_json(value: &Value) -> Option<Self> {
        if value["is_msg_unfurl"].as_bool() != Some(true) {
            return None;
        }
        let ts = value["ts"].as_str()?.to_owned();
        // A reply's link names its thread; a parent's is flagged instead.
        let thread_ts = value["from_url"]
            .as_str()
            .and_then(|url| url.split_once("thread_ts="))
            .map(|(_, rest)| rest.split('&').next().unwrap_or_default().to_owned())
            .filter(|thread| !thread.is_empty())
            .or_else(|| (value["is_thread_root_unfurl"].as_bool() == Some(true)).then(|| ts.clone()));
        Some(Self {
            author: value["author_id"].as_str().unwrap_or_default().to_owned(),
            author_name: richtext::decode_entities(value["author_name"].as_str().unwrap_or_default()),
            author_icon: value["author_icon"].as_str().map(str::to_owned),
            channel: value["channel_id"].as_str()?.to_owned(),
            ts,
            thread_ts,
        })
    }
}

/// A huddle: a call in a conversation, going on or over.
#[derive(Clone, Debug, PartialEq)]
pub struct Huddle {
    pub id: String,
    /// Who is in it, and who was at some moment.
    pub participants: Vec<String>,
    pub came: Vec<String>,
    /// Unix seconds; `ended` is 0 while it goes on.
    pub started: i64,
    pub ended: i64,
    pub over: bool,
}

impl Huddle {
    /// Slack's `room`.
    pub fn from_json(room: &Value) -> Option<Self> {
        let people = |key: &str| {
            let list = room[key].as_array().into_iter().flatten();
            list.filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>()
        };
        let ended = room["date_end"].as_i64().unwrap_or_default();
        Some(Self {
            id: room["id"].as_str()?.to_owned(),
            participants: people("participants"),
            came: people("participant_history"),
            started: room["date_start"].as_i64().unwrap_or_default(),
            ended,
            over: room["has_ended"] == true || ended > 0,
        })
    }

    /// `A huddle is happening`, `A huddle happened · 12 min`.
    pub fn says(&self) -> String {
        if !self.over {
            return "A huddle is happening".to_owned();
        }
        if self.came.is_empty() && self.participants.is_empty() {
            return "A huddle happened, but no one joined".to_owned();
        }
        let minutes = (self.ended - self.started).max(0) / 60;
        match (minutes / 60, minutes % 60) {
            (0, 0) => "A huddle happened · less than a minute".to_owned(),
            (0, minutes) => format!("A huddle happened · {minutes} min"),
            (hours, minutes) => format!("A huddle happened · {hours} h {minutes} min"),
        }
    }
}

/// A message pinned in a conversation (`pins.list`), and by whom.
#[derive(Clone, Debug)]
pub struct Pin {
    pub message: Message,
    pub by: String,
}

impl Pin {
    /// `None` for the files Slack once let people pin on their own.
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            message: Message::from_json(&value["message"])?,
            by: value["created_by"].as_str().unwrap_or_default().to_owned(),
        })
    }
}

/// A link at the top of a conversation (`bookmarks.list`), or a folder of
/// them.
#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub id: String,
    pub title: String,
    pub link: String,
    /// `:name:`
    pub emoji: Option<String>,
    /// The site's icon.
    pub icon: Option<String>,
    pub folder: bool,
    /// The folder it is in.
    pub parent: Option<String>,
}

impl Bookmark {
    pub fn from_json(value: &Value) -> Option<Self> {
        let given = |key: &str| value[key].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
        let folder = value["type"] == "folder";
        let link = given("link");
        // Apps' shortcuts among them have nowhere to go from here.
        if link.is_none() && !folder {
            return None;
        }
        Some(Self {
            id: given("id")?,
            title: richtext::decode_entities(&given("title").unwrap_or_default()),
            link: richtext::decode_entities(&link.unwrap_or_default()),
            emoji: given("emoji"),
            icon: given("icon_url"),
            folder,
            parent: given("parent_id"),
        })
    }
}

/// A message in your Saved list (`saved.list`): where it is, and when
/// Slack reminds you of it (Unix seconds; 0 for no reminder).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedItem {
    pub channel: String,
    pub ts: String,
    pub due: i64,
    /// When it was saved (Unix seconds): the Saved view lists the newest
    /// first.
    pub created: i64,
    /// A to-do (one given a reminder) rather than only saved: Slack lists
    /// it under To-dos, not Saved.
    pub todo: bool,
}

impl SavedItem {
    /// Saved messages still in progress; completed and archived ones are
    /// out of the list the message menu toggles.
    pub fn from_json(value: &Value) -> Option<Self> {
        if value["item_type"].as_str() != Some("message")
            || value["is_archived"].as_bool() == Some(true)
            || value["state"].as_str().is_some_and(|state| state != "in_progress")
        {
            return None;
        }
        Some(Self {
            channel: value["item_id"].as_str()?.to_owned(),
            ts: value["ts"].as_str()?.to_owned(),
            due: value["date_due"].as_i64().unwrap_or(0),
            created: value["date_created"].as_i64().unwrap_or(0),
            todo: value["todo_state"].as_str().is_some_and(|state| state != "saved"),
        })
    }
}

impl Attachment {
    fn from_json(value: &Value) -> Self {
        let text = |key: &str| richtext::decode_entities(value[key].as_str().unwrap_or_default());
        let mrkdwn = |key: &str| {
            value[key]
                .as_str()
                .map(richtext::from_mrkdwn)
                .unwrap_or_default()
        };
        let mut body = if let Some(blocks) = value["blocks"].as_array() {
            richtext::from_blocks(blocks)
        } else {
            mrkdwn("text")
        };
        let elements: Vec<Element> = value["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Element::from_attachment)
            .collect();
        if !elements.is_empty() {
            body.push(Block::Actions(elements));
        }
        if body.is_empty() && value["title"].is_null() {
            body = mrkdwn("fallback");
        }
        Self {
            id: match &value["id"] {
                Value::String(id) => id.clone(),
                id => id.as_i64().unwrap_or(1).to_string(),
            },
            callback_id: value["callback_id"].as_str().unwrap_or_default().to_owned(),
            color: value["color"].as_str().map(str::to_owned),
            service_name: text("service_name"),
            service_icon: value["service_icon"].as_str().map(str::to_owned),
            author: text("author_name"),
            title: text("title"),
            title_link: value["title_link"].as_str().map(str::to_owned),
            pretext: mrkdwn("pretext"),
            body,
            image: value["image_url"].as_str().map(|url| {
                (
                    url.to_owned(),
                    value["image_width"].as_f64().unwrap_or(360.0) as f32,
                    value["image_height"].as_f64().unwrap_or(200.0) as f32,
                )
            }),
            thumb: value["thumb_url"].as_str().map(str::to_owned),
            footer: text("footer"),
            footer_icon: value["footer_icon"].as_str().map(str::to_owned),
            fields: value["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|field| {
                    (
                        richtext::decode_entities(field["title"].as_str().unwrap_or_default()),
                        richtext::from_mrkdwn(field["value"].as_str().unwrap_or_default()),
                        field["short"].as_bool().unwrap_or(false),
                    )
                })
                .collect(),
            unfurl: value["from_url"].is_string() || value["original_url"].is_string(),
            shared: SharedMessage::from_json(value),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BotIdentity {
    pub name: String,
    pub icon: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Message {
    pub ts: String,
    pub user: Option<String>,
    pub bot_id: Option<String>,
    pub bot: Option<BotIdentity>,
    pub subtype: Option<String>,
    pub text: String,
    pub blocks: Vec<Block>,
    pub files: Vec<FileInfo>,
    pub attachments: Vec<Attachment>,
    pub reactions: Vec<Reaction>,
    pub thread_ts: Option<String>,
    pub reply_count: u32,
    pub reply_users: Vec<String>,
    pub latest_reply: Option<String>,
    /// On a thread's parent: whether you get notified of its replies
    /// (unknown when Slack didn't say).
    pub subscribed: Option<bool>,
    pub edited: bool,
    pub client_msg_id: Option<String>,
    /// The app that sent it: its id and the workspace it is from.
    pub app_id: Option<String>,
    pub app_team: Option<String>,
    /// The workflow step that sent it.
    pub function: Option<String>,
    /// Only you see it.
    pub ephemeral: bool,
    /// Who pinned it where it is, if it is pinned.
    pub pinned_by: Option<String>,
    /// The huddle it tells of.
    pub huddle: Option<Box<Huddle>>,
    /// Sent from here and not yet confirmed.
    pub pending: bool,
    /// Sending failed; the text stays so it can be retried.
    pub failed: bool,
    /// Bumped on every change, so cached layout heights know to refresh.
    pub version: u32,
}

impl Message {
    pub fn from_json(value: &Value) -> Option<Self> {
        let ts = value["ts"].as_str()?.to_owned();
        let text = value["text"].as_str().unwrap_or_default().to_owned();
        let mut blocks = match value["blocks"].as_array() {
            Some(blocks) if !blocks.is_empty() => {
                let parsed = richtext::from_blocks(blocks);
                if parsed.is_empty() && !text.is_empty() {
                    richtext::from_mrkdwn(&text)
                } else {
                    parsed
                }
            }
            _ if text.is_empty() => Vec::new(),
            _ => richtext::from_mrkdwn(&text),
        };
        // `/me` messages are what someone does, all in italics.
        if value["subtype"] == "me_message" {
            richtext::italicize(&mut blocks);
        }
        let bot = value["bot_profile"]
            .as_object()
            .map(|profile| BotIdentity {
                name: profile
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                icon: profile
                    .get("icons")
                    .and_then(|icons| icons["image_72"].as_str().or_else(|| icons["image_48"].as_str()))
                    .map(str::to_owned),
            })
            .or_else(|| {
                value["username"].as_str().map(|name| BotIdentity {
                    name: name.to_owned(),
                    icon: value["icons"]["image_72"]
                        .as_str()
                        .or_else(|| value["icons"]["image_48"].as_str())
                        .map(str::to_owned),
                })
            });
        let strings = |key: &str| -> Vec<String> {
            value[key]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        Some(Self {
            ts,
            user: value["user"].as_str().map(str::to_owned),
            bot_id: value["bot_id"].as_str().map(str::to_owned),
            bot,
            subtype: value["subtype"].as_str().map(str::to_owned),
            text,
            blocks,
            files: value["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(FileInfo::from_json)
                .collect(),
            attachments: value["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .map(Attachment::from_json)
                .collect(),
            reactions: value["reactions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|reaction| Reaction {
                    name: reaction["name"].as_str().unwrap_or_default().to_owned(),
                    count: reaction["count"].as_u64().unwrap_or(1) as u32,
                    users: reaction["users"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|user| user.as_str().map(str::to_owned))
                        .collect(),
                })
                .collect(),
            thread_ts: value["thread_ts"].as_str().map(str::to_owned),
            reply_count: value["reply_count"].as_u64().unwrap_or(0) as u32,
            reply_users: strings("reply_users"),
            latest_reply: value["latest_reply"].as_str().map(str::to_owned),
            subscribed: value["subscribed"].as_bool(),
            edited: value["edited"].is_object(),
            client_msg_id: value["client_msg_id"].as_str().map(str::to_owned),
            app_id: value["app_id"].as_str().map(str::to_owned),
            app_team: value["bot_profile"]["team_id"].as_str().or_else(|| value["team"].as_str()).map(str::to_owned),
            function: value["function_execution_id"].as_str().map(str::to_owned),
            ephemeral: value["is_ephemeral"] == true,
            pinned_by: value["pinned_to"]
                .as_array()
                .filter(|places| !places.is_empty())
                .map(|_| value["pinned_info"]["pinned_by"].as_str().unwrap_or_default().to_owned()),
            huddle: Huddle::from_json(&value["room"]).filter(|_| value["subtype"] == "huddle_thread").map(Box::new),
            pending: false,
            failed: false,
            version: 0,
        })
    }

    pub fn time(&self) -> f64 {
        ts_seconds(&self.ts)
    }

    /// Whether the message mentions `me`: by name, in one of `my_groups`, or
    /// everybody.
    pub fn mentions(&self, me: &str, my_groups: &HashSet<String>) -> bool {
        let named = |inlines: &[Inline]| {
            inlines.iter().any(|inline| match inline {
                Inline::User { id } => id == me,
                Inline::UserGroup { id, .. } => my_groups.contains(id),
                Inline::Broadcast(_) => true,
                _ => false,
            })
        };
        richtext::text_blocks(&self.blocks).any(|block| match block {
            Block::Paragraph(inlines) | Block::Quote(inlines) | Block::Context(inlines) | Block::Header(inlines) => {
                named(inlines)
            }
            Block::List { items, .. } => items.iter().any(|item| named(item)),
            _ => false,
        })
    }

    /// A reply inside a thread (not its parent).
    pub fn is_reply(&self) -> bool {
        self.thread_ts.as_deref().is_some_and(|thread| thread != self.ts)
    }

    /// The `ts` of the thread it is in or, with no replies yet, would start.
    /// `None` when Slack has no message there to reply to: one not sent, or
    /// one only you see.
    pub fn thread_root(&self) -> Option<&str> {
        let there = !self.pending && !self.failed && !self.ephemeral;
        there.then(|| self.thread_ts.as_deref().unwrap_or(&self.ts))
    }

    /// The author's id, or the bot's.
    pub fn author_key(&self) -> &str {
        self.user
            .as_deref()
            .or(self.bot_id.as_deref())
            .unwrap_or_default()
    }

    /// Messages Slack shows as a muted system line (joins, leaves, topic).
    pub fn is_system(&self) -> bool {
        matches!(
            self.subtype.as_deref(),
            Some(
                "channel_join"
                    | "channel_leave"
                    | "channel_topic"
                    | "channel_purpose"
                    | "channel_name"
                    | "channel_posting_permissions"
                    | "group_join"
                    | "group_leave"
                    | "channel_archive"
                    | "channel_unarchive"
            )
        ) || self.huddle.is_some()
    }

    /// Changes merged from an edit or a newer copy, keeping local state.
    pub fn replace_with(&mut self, mut newer: Message) {
        newer.version = self.version.wrapping_add(1);
        if newer.reply_count == 0 && self.reply_count > 0 && newer.reply_users.is_empty() {
            newer.reply_count = self.reply_count;
            newer.reply_users = std::mem::take(&mut self.reply_users);
            newer.latest_reply = self.latest_reply.take();
        }
        if newer.subscribed.is_none() {
            newer.subscribed = self.subscribed;
        }
        *self = newer;
    }

    pub fn touch(&mut self) {
        self.version = self.version.wrapping_add(1);
    }
}

pub fn ts_seconds(ts: &str) -> f64 {
    ts.parse().unwrap_or_default()
}

/// The timestamp one microsecond before `ts`: marking a conversation read
/// up to it leaves the message at `ts` unread.
pub fn ts_before(ts: &str) -> String {
    let (seconds, micros) = ts.split_once('.').unwrap_or((ts, "0"));
    let seconds: i64 = seconds.parse().unwrap_or_default();
    let micros: i64 = micros.parse().unwrap_or_default();
    let total = (seconds * 1_000_000 + micros - 1).max(0);
    format!("{}.{:06}", total / 1_000_000, total % 1_000_000)
}

/// What `client.counts` reports for one conversation.
#[derive(Clone, Debug, Default)]
pub struct Count {
    pub id: String,
    pub last_read: String,
    pub latest: String,
    pub has_unreads: bool,
    pub mentions: u32,
}

/// A custom section of the sidebar.
#[derive(Clone, Debug)]
pub struct Section {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub emoji: String,
    pub channel_ids: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Boot {
    pub self_id: String,
    pub standing: Standing,
    pub notify: NotifyPrefs,
    /// "Mute all messaging sounds from Slack".
    pub mute_sounds: bool,
    /// The `ia_theme` preference: the workspace's colours.
    pub theme: String,
    pub team: Team,
    pub conversations: Vec<Conversation>,
    pub users: Vec<User>,
    pub counts: Vec<Count>,
    pub sections: Vec<Section>,
    pub starred: Vec<String>,
    /// The user groups you are in, by id.
    pub my_groups: Vec<String>,
}

/// Do Not Disturb: the daily schedule and any snooze, as `dnd.info` and the
/// `dnd_updated` event give them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dnd {
    pub scheduled: bool,
    pub start: i64,
    pub end: i64,
    pub snooze_end: Option<i64>,
}

impl Dnd {
    pub fn from_json(value: &Value) -> Self {
        Self {
            scheduled: value["dnd_enabled"].as_bool().unwrap_or(false),
            start: value["next_dnd_start_ts"].as_i64().unwrap_or(0),
            end: value["next_dnd_end_ts"].as_i64().unwrap_or(0),
            snooze_end: value["snooze_enabled"]
                .as_bool()
                .unwrap_or(false)
                .then(|| value["snooze_endtime"].as_i64())
                .flatten(),
        }
    }

    /// Until when notifications are paused at `now` (Unix seconds): a
    /// snooze, or the schedule's window.
    pub fn paused_until(&self, now: i64) -> Option<i64> {
        let snooze = self.snooze_end.filter(|end| *end > now);
        let window = (self.scheduled && self.start <= now && now < self.end).then_some(self.end);
        snooze.max(window)
    }
}

/// The emoji picker's preferences kept by Slack: the most used emoji, most
/// used first, and the preferred skin tone (2 to 6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmojiPrefs {
    pub frequent: Vec<String>,
    pub skin_tone: Option<u8>,
}

impl EmojiPrefs {
    /// From `users.prefs.get`'s `prefs`: `emoji_use` is a JSON object of
    /// counts held in a string.
    pub fn from_prefs(prefs: &Value) -> Self {
        let mut counts: Vec<(String, u64)> = prefs["emoji_use"]
            .as_str()
            .and_then(|text| serde_json::from_str::<serde_json::Map<String, Value>>(text).ok())
            .map(|map| map.into_iter().map(|(name, count)| (name, count.as_u64().unwrap_or(0))).collect())
            .unwrap_or_default();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Self {
            frequent: counts.into_iter().map(|(name, _)| name).collect(),
            skin_tone: prefs["preferred_skin_tone"]
                .as_str()
                .and_then(|tone| tone.parse().ok())
                .filter(|tone| (2..=6).contains(tone)),
        }
    }

    /// Counts a use of `name`: it moves to the front.
    pub fn used(&mut self, name: &str) {
        self.frequent.retain(|known| known != name);
        self.frequent.insert(0, name.to_owned());
    }
}

/// A channel as the Directories page lists it.
#[derive(Clone, Debug)]
pub struct ChannelInfo {
    pub id: String,
    pub name: String,
    pub private: bool,
    pub archived: bool,
    pub members: u32,
    pub purpose: String,
    pub is_member: bool,
}

impl ChannelInfo {
    /// An item of `search.modules.channels`.
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: value["id"].as_str()?.to_owned(),
            name: value["name"].as_str().unwrap_or_default().to_owned(),
            private: value["is_private"].as_bool().unwrap_or(false),
            archived: value["is_archived"].as_bool().unwrap_or(false),
            members: value["member_count"].as_u64().unwrap_or(0) as u32,
            purpose: value["purpose"]["value"].as_str().unwrap_or_default().to_owned(),
            is_member: value["is_member"].as_bool().unwrap_or(false),
        })
    }
}

/// An app as its commands and shortcuts name it.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
}

impl App {
    fn from_json(value: &Value, id: &str) -> Option<Self> {
        Some(Self {
            id: value[id].as_str()?.to_owned(),
            name: value["app_name"].as_str().unwrap_or_default().to_owned(),
            icon: value["icons"]["image_48"].as_str().map(str::to_owned),
        })
    }
}

/// A slash command: Slack's own, or an app's.
#[derive(Clone, Debug, PartialEq)]
pub struct AppCommand {
    /// With its slash.
    pub name: String,
    pub about: String,
    /// What it takes: `[new topic]`.
    pub usage: String,
    pub app: Option<App>,
}

/// Something an app does when asked, from a message's menu or from the
/// message box.
#[derive(Clone, Debug, PartialEq)]
pub struct Shortcut {
    pub id: String,
    pub name: String,
    pub about: String,
    pub app: App,
    /// It acts on a message.
    pub on_message: bool,
}

/// `client.appCommands`' commands and shortcuts, by name.
pub fn commands_from_json(value: &Value) -> (Vec<AppCommand>, Vec<Shortcut>) {
    let string = |value: &Value| richtext::decode_entities(value.as_str().unwrap_or_default());
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut commands: Vec<AppCommand> = list(&value["commands"])
        .iter()
        .filter_map(|command| {
            Some(AppCommand {
                name: command["name"].as_str()?.to_owned(),
                about: string(&command["desc"]),
                usage: string(&command["usage"]),
                app: App::from_json(command, "app"),
            })
        })
        .collect();
    commands.sort_by(|a, b| a.name.cmp(&b.name));
    let mut shortcuts: Vec<Shortcut> = list(&value["app_actions"])
        .iter()
        .filter_map(|app| Some((App::from_json(app, "app_id")?, list(&app["actions"]))))
        .flat_map(|(app, actions)| {
            actions.into_iter().filter_map(move |action| {
                let on_message = match action["type"].as_str()? {
                    "message_action" => true,
                    "global_action" => false,
                    _ => return None,
                };
                Some(Shortcut {
                    id: action["action_id"].as_str()?.to_owned(),
                    name: string(&action["name"]),
                    about: string(&action["desc"]),
                    app: app.clone(),
                    on_message,
                })
            })
        })
        .collect();
    shortcuts.sort_by_cached_key(|shortcut| shortcut.name.to_lowercase());
    (commands, shortcuts)
}

/// A user group (`@design`), for its mentions and the Directories page.
#[derive(Clone, Debug, PartialEq)]
pub struct UserGroup {
    pub id: String,
    pub name: String,
    pub handle: String,
    pub description: String,
    pub members: u32,
    /// Out of use: only old messages still mention it.
    pub disabled: bool,
}

impl UserGroup {
    /// An item of `usergroups.list`.
    pub fn from_json(value: &Value) -> Option<Self> {
        let listed = value["users"].as_array().map_or(0, Vec::len);
        // `user_count` comes as a number or a string of one; without it,
        // the members listed (`include_users`) count.
        let count = &value["user_count"];
        let members = count
            .as_u64()
            .or_else(|| count.as_str().and_then(|text| text.parse().ok()))
            .map_or(listed, |count| count as usize) as u32;
        Some(Self {
            id: value["id"].as_str()?.to_owned(),
            name: value["name"].as_str().unwrap_or_default().to_owned(),
            handle: value["handle"].as_str().unwrap_or_default().to_owned(),
            description: value["description"].as_str().unwrap_or_default().to_owned(),
            members,
            disabled: value["date_delete"].as_i64().is_some_and(|deleted| deleted > 0),
        })
    }
}

#[cfg(test)]
mod directory_tests {
    use serde_json::json;

    use super::{ChannelInfo, User, UserGroup};

    #[test]
    fn user_groups_from_usergroups_list() {
        let answer = json!({"ok": true, "usergroups": [
            {
                "id": "S0614TZR7", "team_id": "T060RNRCH", "is_usergroup": true,
                "name": "Team Admins", "description": "A group of all Administrators on your team.",
                "handle": "admins", "is_external": false, "date_create": 1446598059,
                "date_update": 1446670362, "date_delete": 0, "auto_type": "admin",
                "created_by": "USLACKBOT", "updated_by": "U060RNRCZ", "deleted_by": null,
                "prefs": {"channels": [], "groups": []},
                "users": ["U060RNRCZ", "U060ULRC0", "U06129G2V"],
                "user_count": "3"
            },
            {
                "id": "S06158AV7", "name": "Marketing Team", "handle": "marketing-team",
                "description": "", "date_delete": 0, "users": ["U060RNRCZ"], "user_count": 1
            },
            {
                "id": "S0615G0KT", "name": "Old team", "handle": "old", "date_delete": 1446670362,
                "users": [], "user_count": 0
            }
        ]});
        let groups: Vec<UserGroup> = answer["usergroups"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(UserGroup::from_json)
            .collect();
        assert_eq!(groups.iter().map(|group| group.disabled).collect::<Vec<_>>(), [false, false, true]);
        assert_eq!(groups[0].handle, "admins");
        assert_eq!(groups[0].members, 3);
        assert_eq!(groups[1].members, 1);
        assert!(groups[1].description.is_empty());
    }

    #[test]
    fn archived_channel_from_the_browser() {
        let item = ChannelInfo::from_json(&json!({
            "id": "C0D0E2ETEST", "name": "sf-e2e-test", "is_archived": true, "member_count": 0,
            "is_member": false, "context_team_id": "T0CUUBJE9JL", "is_private": false,
            "purpose": {"value": "", "creator": "", "last_set": 0}, "timestamp": 1797615805
        }))
        .unwrap();
        assert!(item.archived);
        assert!(!item.is_member);
        assert_eq!(item.members, 0);
    }

    /// A `users.list` member: the People directory's card picture and title.
    #[test]
    fn person_from_users_list() {
        let user = User::from_json(&json!({
            "id": "U0CTZQN8VPU", "team_id": "T0CUUBJE9JL", "name": "victor.fernandez.gabr",
            "deleted": false, "real_name": "Víctor Fernández", "tz_label": "Central European Time",
            "tz_offset": 3600, "is_bot": false, "is_app_user": false,
            "profile": {
                "title": "Engineer", "real_name": "Víctor Fernández", "display_name": "",
                "image_72": "https://avatars.slack-edge.com/2026-12-18/1295_b01f_72.webp",
                "image_192": "https://avatars.slack-edge.com/2026-12-18/1295_b01f_192.webp",
                "status_emoji": "", "status_text": ""
            }
        }))
        .unwrap();
        assert_eq!(user.label(), "Víctor Fernández");
        assert_eq!(user.title, "Engineer");
        assert_eq!(
            user.avatar_large.as_deref(),
            Some("https://avatars.slack-edge.com/2026-12-18/1295_b01f_192.webp")
        );
        assert!(!user.is_app());
    }
}

/// One message `search.messages` found, with where it lives.
#[derive(Clone, Debug)]
pub struct SearchHit {
    pub channel: String,
    pub channel_name: String,
    pub private: bool,
    /// The message, its matched words styled as highlighted.
    pub message: Message,
}

/// What Slack marks matched words with in a search result's `text`.
const HIGHLIGHT_MARKS: [char; 2] = ['\u{e000}', '\u{e001}'];

impl SearchHit {
    pub fn from_json(value: &Value) -> Option<Self> {
        let mut message = Message::from_json(value)?;
        // Without blocks the body came from the marked text; drop the marks.
        if value["blocks"].as_array().is_none_or(Vec::is_empty) {
            let text = message.text.replace(HIGHLIGHT_MARKS, "");
            message.blocks = richtext::from_mrkdwn(&text);
        }
        message.text = message.text.replace(HIGHLIGHT_MARKS, "");
        // A reply's permalink names its thread.
        message.thread_ts = value["permalink"]
            .as_str()
            .and_then(|link| link.split_once("thread_ts="))
            .map(|(_, ts)| ts.split('&').next().unwrap_or(ts).to_owned());
        let channel = &value["channel"];
        Some(Self {
            channel: channel["id"].as_str()?.to_owned(),
            channel_name: channel["name"].as_str().unwrap_or_default().to_owned(),
            private: channel["is_private"].as_bool().unwrap_or(false) || channel["is_mpim"].as_bool().unwrap_or(false),
            message,
        })
    }
}

/// A thread the user follows, as `subscriptions.thread.getView` lists it.
#[derive(Clone, Debug)]
pub struct FollowedThread {
    pub channel: String,
    pub root: Message,
    /// Its newest replies, oldest first.
    pub replies: Vec<Message>,
    /// Replies not read yet.
    pub unread: u32,
}

impl FollowedThread {
    pub fn from_json(value: &Value) -> Option<Self> {
        let root = &value["root_msg"];
        let messages = |key: &str| -> Vec<Message> {
            value[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Message::from_json)
                .collect()
        };
        Some(Self {
            channel: root["channel"].as_str()?.to_owned(),
            root: Message::from_json(root)?,
            replies: messages("latest_replies"),
            unread: value["unread_replies"].as_array().map_or(0, |unread| unread.len() as u32),
        })
    }
}

/// A message saved on Slack to send later (`drafts.list`): a draft, or
/// one scheduled for a time.
#[derive(Clone, Debug)]
pub struct ServerDraft {
    pub id: String,
    pub channel: String,
    pub thread_ts: Option<String>,
    /// The text as a message whose `ts` is the draft's last change.
    pub message: Message,
    /// When it goes out, for a scheduled message.
    pub scheduled: Option<f64>,
    /// The text as Slack holds it, and its files' ids.
    pub blocks: Value,
    pub files: Vec<String>,
    /// From a thread, also sent to the channel.
    pub broadcast: bool,
}

impl ServerDraft {
    /// One of `drafts.list`'s drafts; `None` for sent or deleted ones.
    pub fn from_json(value: &Value) -> Option<Self> {
        if value["is_sent"].as_bool() == Some(true) || value["is_deleted"].as_bool() == Some(true) {
            return None;
        }
        let destination = &value["destinations"][0];
        let message = Message::from_json(&serde_json::json!({
            "ts": value["last_updated_ts"],
            "user": value["user_id"],
            "text": "",
            "blocks": value["blocks"],
        }))?;
        Some(Self {
            id: value["id"].as_str()?.to_owned(),
            channel: destination["channel_id"].as_str()?.to_owned(),
            thread_ts: destination["thread_ts"].as_str().map(str::to_owned),
            message,
            scheduled: value["date_scheduled"].as_f64().filter(|at| *at > 0.0),
            blocks: value["blocks"].clone(),
            files: value["file_ids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            broadcast: destination["broadcast"].as_bool().unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod outgoing_tests {
    use serde_json::json;

    use super::{FollowedThread, Message, ServerDraft};

    #[test]
    fn a_message_has_a_thread_before_any_reply() {
        let message = |value| Message::from_json(&value).expect("message");
        let alone = message(json!({"user": "U1", "ts": "10.1", "text": "sola"}));
        assert_eq!(alone.thread_root(), Some("10.1"));
        let reply = message(json!({"user": "U1", "ts": "11.1", "thread_ts": "10.1", "text": "respuesta"}));
        assert_eq!(reply.thread_root(), Some("10.1"));
        let yours = message(json!({"user": "U1", "ts": "12.1", "text": "solo tú", "is_ephemeral": true}));
        assert_eq!(yours.thread_root(), None);
        let unsent = Message { failed: true, ..alone };
        assert_eq!(unsent.thread_root(), None);
    }

    #[test]
    fn followed_thread_from_get_view() {
        let thread = json!({
            "root_msg": {
                "user": "U0CTZQN8VPU", "type": "message", "ts": "1797621794.848049",
                "text": "Mensaje con hilo y reacciones", "thread_ts": "1797621794.848049",
                "reply_count": 2, "reply_users": ["U0CTZQN8VPU"], "latest_reply": "1797621795.792879",
                "subscribed": true, "last_read": "1797621795.610849", "channel": "C0CTUMR2PSP",
                "reactions": [{"name": "+1", "users": ["U0CTZQN8VPU"], "count": 1}]
            },
            "latest_replies": [
                {"user": "U0CTZQN8VPU", "type": "message", "ts": "1797621795.610849", "text": "Primera respuesta",
                 "thread_ts": "1797621794.848049", "parent_user_id": "U0CTZQN8VPU", "channel": "C0CTUMR2PSP"},
                {"user": "U0CTZQN8VPU", "type": "message", "ts": "1797621795.792879", "text": "Segunda respuesta",
                 "thread_ts": "1797621794.848049", "parent_user_id": "U0CTZQN8VPU", "channel": "C0CTUMR2PSP"}
            ],
            "unread_replies": [
                {"user": "U0CTZQN8VPU", "type": "message", "ts": "1797621795.792879", "text": "Segunda respuesta",
                 "thread_ts": "1797621794.848049", "channel": "C0CTUMR2PSP"}
            ]
        });
        let thread = FollowedThread::from_json(&thread).expect("thread");
        assert_eq!(thread.channel, "C0CTUMR2PSP");
        assert_eq!(thread.root.reply_count, 2);
        assert_eq!(thread.root.reactions.len(), 1);
        assert_eq!(thread.replies.len(), 2);
        assert!(thread.replies.iter().all(|reply| reply.is_reply()));
        assert_eq!(thread.unread, 1);
    }

    #[test]
    fn drafts_list_items() {
        let draft = json!({
            "id": "Dr0CTUSCRLEP", "date_created": 1797622861, "user_id": "U0CTZQN8VPU",
            "team_id": "T0CUUBJE9JL", "last_updated_ts": "1797622861.501290", "last_updated_client": "",
            "blocks": [{"type": "rich_text", "block_id": "ekuzw", "elements": [
                {"type": "rich_text_section", "elements": [{"type": "text", "text": "Borrador de prueba"}]}
            ]}],
            "file_ids": [], "is_from_composer": false, "is_deleted": false, "is_sent": false,
            "client_msg_id": "3f1c7a52-2b1e-4c55-9a77-1a2b3c4d5e6f", "date_scheduled": 0,
            "destinations": [{"channel_id": "C0CUUBJP5CY"}]
        });
        let parsed = ServerDraft::from_json(&draft).expect("draft");
        assert_eq!(parsed.id, "Dr0CTUSCRLEP");
        assert_eq!(parsed.channel, "C0CUUBJP5CY");
        assert_eq!(parsed.thread_ts, None);
        assert_eq!(parsed.scheduled, None);
        assert_eq!(parsed.message.ts, "1797622861.501290");
        assert!(!parsed.message.blocks.is_empty());

        let mut scheduled = draft.clone();
        scheduled["date_scheduled"] = json!(1797800000);
        scheduled["destinations"] = json!([{"channel_id": "C0CTUMR2PSP", "thread_ts": "1797621794.848049"}]);
        let parsed = ServerDraft::from_json(&scheduled).expect("scheduled");
        assert_eq!(parsed.scheduled, Some(1797800000.0));
        assert_eq!(parsed.thread_ts.as_deref(), Some("1797621794.848049"));

        let mut sent = draft;
        sent["is_sent"] = json!(true);
        assert!(ServerDraft::from_json(&sent).is_none());
    }
}

/// A conversation's choice under its header's bell ("Notify you about…").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notify {
    /// All new posts.
    Everything,
    /// Just mentions.
    Mentions,
    /// Mute and hide.
    Muted,
}

impl Notify {
    /// The `users.prefs.setNotifications` name and value that choose it.
    pub fn pref(self) -> (&'static str, &'static str) {
        match self {
            Notify::Everything => ("desktop", "everything"),
            Notify::Mentions => ("desktop", "mentions_dms"),
            Notify::Muted => ("muted", "true"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct ChannelNotify {
    desktop: Option<String>,
    muted: bool,
}

/// The `all_notifications_prefs` preference: each conversation's
/// overrides, what the others follow, and how notifications read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotifyPrefs {
    /// `everything`, `mentions_dms` or `nothing`, for channels and DMs.
    global_desktop: String,
    /// The same, for group DMs.
    global_mpdm_desktop: String,
    /// Replies in the threads you follow notify you.
    pub threads_everything: bool,
    /// Words that notify you as a mention does, comma separated.
    pub keywords: String,
    /// Notifications leave the message's words out.
    pub no_text: bool,
    channels: std::collections::HashMap<String, ChannelNotify>,
}

/// Where a new message arrived, for whether it notifies you.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Venue {
    Dm,
    GroupDm,
    Channel,
}

/// A new message from someone else, as notifications weigh it.
#[derive(Clone, Copy, Debug)]
pub struct Arrival<'a> {
    pub channel: &'a str,
    pub venue: Venue,
    /// It mentions you (or everyone) or holds one of your keywords.
    pub mentioned: bool,
    /// A thread reply not also sent to the conversation.
    pub reply: bool,
    /// The reply's thread is one you follow.
    pub followed: bool,
}

impl NotifyPrefs {
    /// The preference as the boot, `users.prefs.get` and `pref_change`
    /// carry it (JSON in a string), or as `users.prefs.setNotifications`
    /// answers it (an object).
    pub fn from_json(value: &Value) -> Self {
        let parsed;
        let value = match value.as_str() {
            Some(text) => {
                parsed = serde_json::from_str(text).unwrap_or(Value::Null);
                &parsed
            }
            None => value,
        };
        let global = &value["global"];
        Self {
            global_desktop: global["global_desktop"].as_str().unwrap_or("everything").to_owned(),
            global_mpdm_desktop: global["global_mpdm_desktop"].as_str().unwrap_or("everything").to_owned(),
            threads_everything: global["threads_everything"].as_bool().unwrap_or(true),
            keywords: global["global_keywords"].as_str().unwrap_or_default().to_owned(),
            no_text: global["no_text_in_notifications"].as_bool().unwrap_or(false),
            channels: value["channels"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(id, channel)| {
                    let notify = ChannelNotify {
                        desktop: channel["desktop"].as_str().map(str::to_owned),
                        muted: channel["muted"].as_bool().unwrap_or(false),
                    };
                    (id.clone(), notify)
                })
                .collect(),
        }
    }

    pub fn muted(&self, channel: &str) -> bool {
        self.channels.get(channel).is_some_and(|c| c.muted)
    }

    /// The bell's choice for `channel`; none when it notifies about
    /// nothing (set from Slack's "More options").
    pub fn get(&self, channel: &str) -> Option<Notify> {
        let channel = self.channels.get(channel);
        if channel.is_some_and(|c| c.muted) {
            return Some(Notify::Muted);
        }
        match channel
            .and_then(|c| c.desktop.as_deref())
            .unwrap_or(&self.global_desktop)
        {
            "everything" => Some(Notify::Everything),
            // `mention` is the older clients' name for it.
            "mentions_dms" | "mention" => Some(Notify::Mentions),
            _ => None,
        }
    }

    /// Chooses `notify` for `channel` as Slack does: choosing a level also
    /// unmutes.
    pub fn set(&mut self, channel: &str, notify: Notify) {
        let entry = self.channels.entry(channel.to_owned()).or_default();
        match notify {
            Notify::Muted => entry.muted = true,
            Notify::Everything | Notify::Mentions => {
                entry.desktop = Some(notify.pref().1.to_owned());
                entry.muted = false;
            }
        }
    }

    /// Mutes `channel` or unmutes it, keeping what it notifies about.
    pub fn set_muted(&mut self, channel: &str, muted: bool) {
        self.channels.entry(channel.to_owned()).or_default().muted = muted;
    }

    /// What channels and DMs notify about unless they choose:
    /// `everything`, `mentions_dms` or `nothing`.
    pub fn global_desktop(&self) -> &str {
        &self.global_desktop
    }

    /// Changes a global preference as `users.prefs.setNotifications`
    /// names it, ahead of Slack's answer.
    pub fn set_global(&mut self, name: &str, value: &str) {
        match name {
            "global_desktop" => value.clone_into(&mut self.global_desktop),
            "threads_everything" => self.threads_everything = value == "true",
            "global_keywords" => value.clone_into(&mut self.keywords),
            "no_text_in_notifications" => self.no_text = value == "true",
            _ => {}
        }
    }

    /// Whether `text` holds one of your keywords, as a word of its own and
    /// whatever its case.
    pub fn has_keyword(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.keywords
            .split(',')
            .map(|keyword| keyword.trim().to_lowercase())
            .filter(|keyword| !keyword.is_empty())
            .any(|keyword| {
                text.match_indices(&keyword).any(|(at, _)| {
                    let before = text[..at].chars().next_back();
                    let after = text[at + keyword.len()..].chars().next();
                    !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
                })
            })
    }

    /// Whether `arrival` notifies you on the desktop, as Slack decides it:
    /// a muted conversation never does, nor anything with "Nothing"; a
    /// mention or keyword always does otherwise; a thread reply only in a
    /// thread you follow, with "Thread replies" on; DMs with "Direct
    /// messages, mentions & keywords" too; everything else with
    /// "All new messages".
    pub fn notifies(&self, arrival: &Arrival<'_>) -> bool {
        let channel = self.channels.get(arrival.channel);
        if channel.is_some_and(|c| c.muted) {
            return false;
        }
        let global = match arrival.venue {
            Venue::GroupDm => &self.global_mpdm_desktop,
            Venue::Dm | Venue::Channel => &self.global_desktop,
        };
        let level = channel
            .and_then(|c| c.desktop.as_deref())
            .filter(|level| *level != "default")
            .unwrap_or(global);
        if level == "nothing" {
            return false;
        }
        if arrival.mentioned {
            return true;
        }
        if arrival.reply {
            return arrival.followed && self.threads_everything;
        }
        arrival.venue == Venue::Dm || level == "everything"
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_file_tells_where_it_was_shared() {
        let value = serde_json::json!({
            "id": "F1", "is_starred": true,
            "thumb_video": "https://a/old.jpeg", "thumb_video_w": 960, "thumb_video_h": 540,
            "thumb_video_ts": "https://a/chosen.jpeg?1",
            "shares": {
                "public": {"C1": [
                    {"ts": "30.0", "share_user_id": "U1", "is_silent_share": true},
                    {"ts": "20.0", "share_user_id": "U1", "is_silent_share": false},
                ]},
                "private": {"D1": [{"ts": "10.0", "thread_ts": "5.0", "share_user_id": "U2"}]},
            },
        });
        let file = FileInfo::from_json(&value).unwrap();
        let shares: Vec<_> = file.shares.iter().map(|share| (share.channel.as_str(), share.ts.as_str(), share.thread_ts.as_deref())).collect();
        assert_eq!(shares, [("D1", "10.0", Some("5.0")), ("C1", "20.0", None)]);
        assert_eq!(file.thumb, Some(("https://a/chosen.jpeg?1".to_owned(), 960.0, 540.0)));
        assert!(file.starred && !file.deleted);
        for gone in [json!({"id": "F1", "mode": "tombstone"}), json!({"id": "F1", "filetype": "mp4", "file_access": "file_not_found"})] {
            assert!(FileInfo::from_json(&gone).unwrap().deleted, "{gone}");
        }
    }

    /// A huddle's message as Slack sends it, while on and once over.
    #[test]
    fn huddles() {
        let mut room = serde_json::json!({
            "id": "R1", "created_by": "U1", "date_start": 1798024322, "date_end": 0, "participants": ["U1", "U2"],
            "participant_history": ["U1", "U2", "U3"], "has_ended": false, "channels": ["C1"],
        });
        let huddle = super::Huddle::from_json(&room).unwrap();
        assert_eq!((huddle.participants.len(), huddle.says().as_str()), (2, "A huddle is happening"));
        room["has_ended"] = true.into();
        room["participants"] = serde_json::json!([]);
        for (seconds, says) in [(30, "less than a minute"), (12 * 60 + 5, "12 min"), (3700, "1 h 1 min")] {
            room["date_end"] = (1798024322 + seconds).into();
            assert_eq!(super::Huddle::from_json(&room).unwrap().says(), format!("A huddle happened · {says}"));
        }
        room["participant_history"] = serde_json::json!([]);
        assert_eq!(super::Huddle::from_json(&room).unwrap().says(), "A huddle happened, but no one joined");
        let message = |subtype: &str| {
            let message = serde_json::json!({"ts": "1.2", "subtype": subtype, "room": room, "text": ""});
            super::Message::from_json(&message).unwrap()
        };
        assert!(message("huddle_thread").is_system() && message("huddle_thread").huddle.is_some());
        assert!(message("bot_message").huddle.is_none());
    }
    use serde_json::json;

    use super::{EmojiPrefs, FileInfo, Message, SavedItem, SharedMessage};

    /// A forwarded thread parent as `conversations.history` returns it.
    #[test]
    fn a_forward_carries_the_shared_message() {
        let message = Message::from_json(&json!({
            "user": "U0CTZQN8VPU",
            "type": "message",
            "ts": "1797624686.987569",
            "text": "Mensaje reenviado",
            "attachments": [{
                "fallback": "[December 18th, 2026 8:23 PM] victor.fernandez.gabr: Mensaje con hilo y reacciones",
                "blocks": [{"type": "rich_text", "block_id": "jvZEZ", "elements": [{
                    "type": "rich_text_section",
                    "elements": [{"type": "text", "text": "Mensaje con hilo y reacciones"}]
                }]}],
                "author_id": "U0CTZQN8VPU",
                "author_subname": "Víctor Fernández",
                "is_msg_unfurl": true,
                "is_thread_root_unfurl": true,
                "ts": "1797621794.848049",
                "channel_id": "C0CTUMR2PSP",
                "channel_team": "T0CUUBJE9JL",
                "text": "Mensaje con hilo y reacciones",
                "author_name": "Víctor Fernández",
                "author_icon": "https://avatars.slack-edge.com/2026-12-18/12951833634386_b01f9429c1f901a10f54_48.webp",
                "color": "D0D0D0",
                "is_share": true,
                "from_url": "https://asdsad-tzl5941.slack.com/archives/C0CTUMR2PSP/p1797621794848049?thread_ts=1797621794.848049&cid=C0CTUMR2PSP",
                "id": 1,
                "footer": "Thread in Slack Conversation"
            }]
        }))
        .unwrap();
        let attachment = &message.attachments[0];
        assert_eq!(
            attachment.shared,
            Some(SharedMessage {
                author: "U0CTZQN8VPU".into(),
                author_name: "Víctor Fernández".into(),
                author_icon: Some(
                    "https://avatars.slack-edge.com/2026-12-18/12951833634386_b01f9429c1f901a10f54_48.webp".into()
                ),
                channel: "C0CTUMR2PSP".into(),
                ts: "1797621794.848049".into(),
                thread_ts: Some("1797621794.848049".into()),
            })
        );
        assert!(!attachment.body.is_empty());
    }

    /// A reply forwarded without a link: no thread unless Slack flags one;
    /// with a link, the thread is the link's.
    #[test]
    fn a_shared_reply_names_its_thread() {
        let mut value = json!({
            "is_msg_unfurl": true,
            "ts": "1797621795.610849",
            "channel_id": "C0CTUMR2PSP",
            "author_id": "U0CTZQN8VPU",
            "text": "Primera respuesta"
        });
        assert_eq!(SharedMessage::from_json(&value).unwrap().thread_ts, None);
        value["from_url"] = json!(
            "https://x.slack.com/archives/C0CTUMR2PSP/p1797621795610849?thread_ts=1797621794.848049&cid=C0CTUMR2PSP"
        );
        assert_eq!(
            SharedMessage::from_json(&value).unwrap().thread_ts.as_deref(),
            Some("1797621794.848049")
        );
        // A link preview isn't a shared message.
        assert_eq!(SharedMessage::from_json(&json!({"ts": "1.0", "channel_id": "C1"})), None);
    }

    /// `saved.list` items: messages in progress count, with their reminder.
    #[test]
    fn saved_items_keep_messages_in_progress() {
        let items = json!([
            {"item_id": "C0CTUMR2PSP", "item_type": "message", "date_created": 1797624907, "date_due": 1797628506,
             "date_completed": 0, "date_updated": 1797624907, "is_archived": false, "date_snoozed_until": 0,
             "ts": "1797621795.610849", "state": "in_progress", "todo_state": "to_do"},
            {"item_id": "C0CTUMR2PSP", "item_type": "message", "date_created": 1797624906, "date_due": 0,
             "date_completed": 0, "date_updated": 1797624906, "is_archived": false, "date_snoozed_until": 0,
             "ts": "1797621794.848049", "state": "in_progress", "todo_state": "saved"},
            {"item_id": "C0CTUMR2PSP", "item_type": "message", "date_due": 0, "is_archived": false,
             "ts": "1797621000.000100", "state": "completed", "todo_state": "saved"},
            {"item_id": "F0CTKB1NKGF", "item_type": "file", "date_due": 0, "is_archived": false,
             "state": "in_progress"}
        ]);
        let parsed: Vec<SavedItem> = items.as_array().unwrap().iter().filter_map(SavedItem::from_json).collect();
        assert_eq!(
            parsed,
            [
                SavedItem {
                    channel: "C0CTUMR2PSP".into(),
                    ts: "1797621795.610849".into(),
                    due: 1797628506,
                    created: 1797624907,
                    todo: true,
                },
                SavedItem {
                    channel: "C0CTUMR2PSP".into(),
                    ts: "1797621794.848049".into(),
                    due: 0,
                    created: 1797624906,
                    todo: false,
                },
            ]
        );
    }

    #[test]
    fn the_ts_before_borrows_from_the_seconds() {
        assert_eq!(super::ts_before("1797621794.848049"), "1797621794.848048");
        assert_eq!(super::ts_before("1797621794.000000"), "1797621793.999999");
    }

    /// An edit's copy of a thread parent leaves out `subscribed`.
    #[test]
    fn a_newer_copy_keeps_the_reply_subscription() {
        let mut parent = Message::from_json(&json!({"ts": "1.000001", "text": "a", "subscribed": false})).unwrap();
        parent.replace_with(Message::from_json(&json!({"ts": "1.000001", "text": "b"})).unwrap());
        assert_eq!(parent.subscribed, Some(false));
    }

    #[test]
    fn emoji_prefs_rank_by_use_and_read_the_skin_tone() {
        let prefs = json!({
            "emoji_use": "{\"wave\":1,\"eyes\":3,\"rocket\":3,\"+1\":2}",
            "preferred_skin_tone": "4"
        });
        let parsed = EmojiPrefs::from_prefs(&prefs);
        assert_eq!(parsed.frequent, ["eyes", "rocket", "+1", "wave"]);
        assert_eq!(parsed.skin_tone, Some(4));
        // The default tone is an empty string; a broken count map is none.
        let parsed = EmojiPrefs::from_prefs(&json!({"emoji_use": "nope", "preferred_skin_tone": ""}));
        assert_eq!(parsed, EmojiPrefs::default());
    }

    fn sunset() -> serde_json::Value {
        json!({
            "id": "F0CTKB1NKGF",
            "created": 1797620461,
            "timestamp": 1797620461,
            "name": "sunset.png",
            "title": "sunset.png",
            "mimetype": "image/png",
            "filetype": "png",
            "pretty_type": "PNG",
            "user": "U0CTZQN8VPU",
            "size": 28062,
            "url_private": "https://files.slack.com/files-pri/T0CUUBJE9JL-F0CTKB1NKGF/sunset.png",
            "thumb_360": "https://files.slack.com/files-tmb/T0CUUBJE9JL-F0CTKB1NKGF-59827938f9/sunset_360.png",
            "thumb_360_w": 240,
            "thumb_360_h": 160,
            "permalink": "https://asdsad-tzl5941.slack.com/files/U0CTZQN8VPU/F0CTKB1NKGF/sunset.png",
            "channels": ["C0CUUBJP5CY"],
            "groups": [],
            "ims": ["D0CU1SP4QF3"],
            "comments_count": 0
        })
    }

    #[test]
    fn files_list_response() {
        let response = json!({
            "ok": true,
            "files": [sunset(), {"id": "F0CTKB2", "name": "notes.txt", "filetype": "text", "user": "U1", "created": 1797620462}],
            "paging": {"count": 100, "total": 2, "page": 1, "pages": 1}
        });
        let files = FileInfo::list_from_json(&response);
        assert_eq!(files.len(), 2);
        let file = &files[0];
        assert_eq!(file.user, "U0CTZQN8VPU");
        assert_eq!(file.created, 1797620461.0);
        assert_eq!(file.shared_in, ["C0CUUBJP5CY", "D0CU1SP4QF3"]);
        assert!(file.is_image());
        assert_eq!(file.thumb.as_ref().map(|t| (t.1, t.2)), Some((240.0, 160.0)));
        assert!(files[1].shared_in.is_empty());
    }

    #[test]
    fn search_files_response() {
        let response = json!({
            "ok": true,
            "query": "png",
            "files": {
                "total": 1,
                "pagination": {"total_count": 1, "page": 1, "page_count": 1},
                "paging": {"count": 20, "total": 1, "page": 1, "pages": 1},
                "matches": [sunset()]
            }
        });
        let files = FileInfo::list_from_json(&response);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "sunset.png");
    }

    #[test]
    fn stars_list_keeps_only_files() {
        let response = json!({
            "ok": true,
            "items": [
                {"type": "message", "channel": "C0CUUBJP5CY", "message": {"ts": "1797620462.614049", "text": "hi"}},
                {"type": "file", "file": sunset(), "date_create": 1797620500},
                {"type": "channel", "channel": "C0CUUBJP5CY"}
            ],
            "paging": {"per_page": 100, "spill": 0, "page": 1, "total": 3, "pages": 1}
        });
        let files = FileInfo::list_from_json(&response);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].id, "F0CTKB1NKGF");
    }
}

#[cfg(test)]
mod notify_tests {
    use serde_json::json;

    use super::{Arrival, Notify, NotifyPrefs, Venue};

    #[test]
    fn a_user_group_mentions_only_its_members() {
        let message = |element: serde_json::Value| {
            crate::model::Message::from_json(&serde_json::json!({"ts": "1.0", "user": "U2", "blocks": [
                {"type": "rich_text", "elements": [{"type": "rich_text_section", "elements": [element]}]}
            ]}))
            .unwrap()
        };
        let mine = std::collections::HashSet::from(["S1".to_owned()]);
        let mentions = |element| message(element).mentions("U1", &mine);
        assert!(mentions(serde_json::json!({"type": "usergroup", "usergroup_id": "S1"})));
        assert!(!mentions(serde_json::json!({"type": "usergroup", "usergroup_id": "S2"})));
        assert!(mentions(serde_json::json!({"type": "user", "user_id": "U1"})));
        assert!(!mentions(serde_json::json!({"type": "user", "user_id": "U2"})));
    }

    #[test]
    fn boot_pref_string_gives_each_channel_its_choice() {
        // As `client.userBoot` and `users.prefs.get` carry it: JSON in a string.
        let pref = json!(
            "{\"channels\":{\"C0CTUMR2PSP\":{\"desktop\":\"mentions_dms\",\"mobile\":\"mentions_dms\",\"muted\":false,\"temp_mute_expiration_ts\":0},\
             \"C0CUUBJP5CY\":{\"desktop\":\"everything\",\"muted\":true,\"temp_mute_expiration_ts\":0},\
             \"D0CU1SP4QF3\":{\"desktop\":\"nothing\"}},\
             \"global\":{\"desktop_sound\":\"knock_brush.mp3\",\"global_desktop\":\"everything\",\"global_keywords\":\"\",\"global_mobile\":\"everything\",\"threads_everything\":true}}"
        );
        let prefs = NotifyPrefs::from_json(&pref);
        assert_eq!(prefs.get("C0CTUMR2PSP"), Some(Notify::Mentions));
        assert_eq!(prefs.get("C0CUUBJP5CY"), Some(Notify::Muted));
        assert!(prefs.muted("C0CUUBJP5CY"));
        assert_eq!(prefs.get("D0CU1SP4QF3"), None);
        assert_eq!(prefs.get("C0OTHER"), Some(Notify::Everything));
        assert!(!prefs.muted("C0OTHER"));
    }

    #[test]
    fn set_notifications_answer_object_and_global_default() {
        // `users.prefs.setNotifications` answers with the object itself.
        let response = json!({
            "ok": true,
            "all_notifications_prefs": {
                "channels": {"C0CTUMR2PSP": {"desktop": "everything", "mobile": "everything", "muted": false, "temp_mute_expiration_ts": 0}},
                "global": {"global_desktop": "mentions_dms", "global_mobile": "everything", "push_idle_wait": 0}
            }
        });
        let mut prefs = NotifyPrefs::from_json(&response["all_notifications_prefs"]);
        assert_eq!(prefs.get("C0CTUMR2PSP"), Some(Notify::Everything));
        assert_eq!(prefs.get("C0OTHER"), Some(Notify::Mentions));
        prefs.set("C0OTHER", Notify::Muted);
        assert_eq!(prefs.get("C0OTHER"), Some(Notify::Muted));
        prefs.set("C0OTHER", Notify::Everything);
        assert_eq!(prefs.get("C0OTHER"), Some(Notify::Everything));
    }

    #[test]
    fn desktop_notifications_follow_the_settings() {
        let prefs = |global: &str, threads: bool| {
            NotifyPrefs::from_json(&json!({
                "channels": {
                    "CMUTED": {"desktop": "everything", "muted": true},
                    "CLOUD": {"desktop": "everything"},
                    "CQUIET": {"desktop": "mentions_dms"},
                    "COFF": {"desktop": "nothing"}
                },
                "global": {"global_desktop": global, "global_mpdm_desktop": "everything",
                           "threads_everything": threads, "global_keywords": "deploy, Rust "}
            }))
        };
        let arrival = |channel, venue, mentioned, reply, followed| Arrival { channel, venue, mentioned, reply, followed };
        let all = prefs("everything", true);
        assert!(all.notifies(&arrival("CANY", Venue::Channel, false, false, false)));
        assert!(!all.notifies(&arrival("CMUTED", Venue::Channel, true, false, false)), "muted wins over a mention");
        assert!(!all.notifies(&arrival("COFF", Venue::Channel, true, false, false)), "a channel set to nothing");
        assert!(!all.notifies(&arrival("CQUIET", Venue::Channel, false, false, false)));
        assert!(all.notifies(&arrival("CQUIET", Venue::Channel, true, false, false)));
        // Replies: only in followed threads, and only with Thread replies on.
        assert!(!all.notifies(&arrival("CANY", Venue::Channel, false, true, false)));
        assert!(all.notifies(&arrival("CANY", Venue::Channel, false, true, true)));
        assert!(!prefs("everything", false).notifies(&arrival("CANY", Venue::Channel, false, true, true)));
        assert!(prefs("everything", false).notifies(&arrival("CANY", Venue::Channel, true, true, false)));
        // Direct messages, mentions & keywords.
        let some = prefs("mentions_dms", true);
        assert!(!some.notifies(&arrival("CANY", Venue::Channel, false, false, false)));
        assert!(some.notifies(&arrival("DANY", Venue::Dm, false, false, false)));
        assert!(some.notifies(&arrival("CLOUD", Venue::Channel, false, false, false)), "a channel's own choice wins");
        assert!(some.notifies(&arrival("GANY", Venue::GroupDm, false, false, false)), "group DMs follow their own default");
        // Nothing.
        let none = prefs("nothing", true);
        assert!(!none.notifies(&arrival("DANY", Venue::Dm, true, false, false)));
        assert!(none.notifies(&arrival("CLOUD", Venue::Channel, false, false, false)));
        // Keywords: whole words, any case.
        assert!(all.has_keyword("Time to DEPLOY now"));
        assert!(all.has_keyword("rust."));
        assert!(!all.has_keyword("redeployment and trust"));
    }
}

/// A tab of the Activity view, and the `activity.feed` entry types it
/// shows (as `activity.views` defines them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityTab {
    #[default]
    All,
    Dms,
    Mentions,
    Threads,
}

impl ActivityTab {
    pub const ALL: [ActivityTab; 4] = [Self::All, Self::Dms, Self::Mentions, Self::Threads];

    /// The `types` parameter of `activity.feed`: the entries this client
    /// can show.
    pub fn types(self) -> &'static str {
        match self {
            Self::All => {
                "thread_v2,dm,message_reaction,at_user,at_user_group,at_channel,at_everyone,keyword,internal_channel_invite"
            }
            Self::Dms => "dm",
            Self::Mentions => "at_user,at_user_group,at_channel,at_everyone,keyword",
            Self::Threads => "thread_v2",
        }
    }
}

/// One entry of the Activity feed (`activity.feed`): a mention, reaction,
/// thread reply, DM or invitation, and where it happened.
#[derive(Clone, Debug)]
pub struct ActivityItem {
    /// Slack's id for the entry, which `activity.markRead` takes.
    pub key: String,
    /// The raw entry type (`at_user`, `thread_v2`, `message_reaction`…).
    pub kind: String,
    pub feed_ts: String,
    pub unread: bool,
    pub channel: String,
    /// The message it is about; empty for invitations.
    pub ts: String,
    /// The thread the message is in, when it is a reply.
    pub thread_ts: Option<String>,
    /// Who did it: the author, replier, reactor or inviter.
    pub actor: Option<String>,
    /// The emoji name of a reaction.
    pub reaction: Option<String>,
    /// The message itself, fetched separately (the feed only points at it).
    pub message: Option<Message>,
}

impl ActivityItem {
    /// An item of `activity.feed`'s `items`; `None` for entry types this
    /// client doesn't show or entries that point nowhere.
    pub fn from_json(value: &Value) -> Option<Self> {
        let item = &value["item"];
        let kind = item["type"].as_str()?.to_owned();
        let text = |value: &Value| value.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let (channel, ts, thread_ts, actor, reaction) = match kind.as_str() {
            "thread_v2" => {
                let entry = &item["bundle_info"]["payload"]["thread_entry"];
                let thread_ts = text(&entry["thread_ts"])?;
                let ts = text(&entry["latest_ts"]).unwrap_or_else(|| thread_ts.clone());
                (
                    text(&entry["channel_id"])?,
                    ts,
                    Some(thread_ts),
                    text(&entry["latest_reply_actor_user_id"]),
                    None,
                )
            }
            "internal_channel_invite" => {
                let invite = &item["invite_info"];
                (text(&invite["channel_id"])?, String::new(), None, text(&invite["inviter_user_id"]), None)
            }
            "dm" | "message_reaction" | "at_user" | "at_user_group" | "at_channel" | "at_everyone" | "keyword" => {
                let message = &item["message"];
                let reaction = &item["reaction"];
                let actor = if kind == "message_reaction" {
                    text(&reaction["user"])
                } else {
                    text(&message["user"]).or_else(|| text(&message["author_user_id"]))
                };
                (
                    text(&message["channel"])?,
                    text(&message["ts"])?,
                    text(&message["thread_ts"]),
                    actor,
                    text(&reaction["name"]),
                )
            }
            _ => return None,
        };
        let feed_ts = text(&value["feed_ts"])?;
        Some(Self {
            key: text(&value["key"])?,
            kind,
            feed_ts,
            unread: value["is_unread"].as_bool().unwrap_or(false),
            channel,
            ts,
            thread_ts: thread_ts.filter(|thread| !thread.is_empty()),
            actor,
            reaction,
            message: None,
        })
    }

    /// When it happened.
    pub fn time(&self) -> f64 {
        ts_seconds(&self.feed_ts)
    }

    /// The thread to open with it: a reply's own thread.
    pub fn reply_thread(&self) -> Option<&str> {
        self.thread_ts.as_deref().filter(|thread| *thread != self.ts)
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;

    fn items(response: &str) -> Vec<ActivityItem> {
        let value: Value = serde_json::from_str(response).unwrap();
        value["items"].as_array().unwrap().iter().filter_map(ActivityItem::from_json).collect()
    }

    #[test]
    fn parses_feed_entries() {
        let parsed = items(
            r#"{
            "ok": true,
            "items": [
                {
                    "is_unread": true,
                    "feed_ts": "1797621900.000100",
                    "key": "at_user.1797621900000100",
                    "item": {
                        "type": "at_user",
                        "message": {
                            "ts": "1797621899.123400",
                            "channel": "C0CUUBJP5CY",
                            "author_user_id": "U0CTZQN8VPU",
                            "user": "U0BOB000001",
                            "is_broadcast": false
                        }
                    }
                },
                {
                    "is_unread": false,
                    "feed_ts": "1797621800.000200",
                    "key": "message_reaction.1797621800000200",
                    "item": {
                        "type": "message_reaction",
                        "message": {
                            "ts": "1797621794.848049",
                            "channel": "C0CTUMR2PSP",
                            "author_user_id": "U0CTZQN8VPU",
                            "user": "U0CTZQN8VPU"
                        },
                        "reaction": {"user": "U0ALICE0001", "name": "+1"}
                    }
                },
                {
                    "is_unread": true,
                    "feed_ts": "1797621700.000300",
                    "key": "thread_v2.C0CTUMR2PSP.1797621794.848049",
                    "item": {
                        "type": "thread_v2",
                        "bundle_info": {
                            "payload": {
                                "thread_entry": {
                                    "channel_id": "C0CTUMR2PSP",
                                    "thread_ts": "1797621794.848049",
                                    "latest_ts": "1797621795.792879",
                                    "latest_reply_actor_user_id": "U0ALICE0001",
                                    "unread_msg_count": 1
                                }
                            }
                        }
                    }
                },
                {
                    "is_unread": false,
                    "feed_ts": "1797621600.000400",
                    "key": "dm.1797621600000400",
                    "item": {
                        "type": "dm",
                        "message": {"ts": "1797621600.000400", "channel": "D0CU1SP4QF3", "user": "U0BOB000001"}
                    }
                },
                {
                    "is_unread": true,
                    "feed_ts": "1797621500.000500",
                    "key": "internal_channel_invite.1797621500000500",
                    "item": {
                        "type": "internal_channel_invite",
                        "invite_info": {"channel_id": "C0NEWCHAN01", "inviter_user_id": "U0BOB000001"}
                    }
                },
                {
                    "is_unread": true,
                    "feed_ts": "1797621400.000600",
                    "key": "bot_dm_bundle.1797621400000600",
                    "item": {"type": "bot_dm_bundle", "bundle_info": {"unread_count": 2}}
                },
                {
                    "is_unread": true,
                    "feed_ts": "1797621300.000700",
                    "key": "at_user.broken",
                    "item": {"type": "at_user"}
                }
            ],
            "response_metadata": {"next_cursor": ""}
        }"#,
        );
        assert_eq!(parsed.len(), 5, "unknown types and entries without a message are skipped");

        let mention = &parsed[0];
        assert_eq!(mention.kind, "at_user");
        assert_eq!(mention.key, "at_user.1797621900000100");
        assert!(mention.unread);
        assert_eq!(mention.channel, "C0CUUBJP5CY");
        assert_eq!(mention.ts, "1797621899.123400");
        assert_eq!(mention.actor.as_deref(), Some("U0BOB000001"));
        assert_eq!(mention.reply_thread(), None);

        let reaction = &parsed[1];
        assert!(!reaction.unread);
        assert_eq!(reaction.actor.as_deref(), Some("U0ALICE0001"), "the reactor, not the author");
        assert_eq!(reaction.reaction.as_deref(), Some("+1"));

        let thread = &parsed[2];
        assert_eq!(thread.channel, "C0CTUMR2PSP");
        assert_eq!(thread.ts, "1797621795.792879");
        assert_eq!(thread.reply_thread(), Some("1797621794.848049"));
        assert_eq!(thread.actor.as_deref(), Some("U0ALICE0001"));

        assert_eq!(parsed[3].channel, "D0CU1SP4QF3");
        assert_eq!(parsed[3].actor.as_deref(), Some("U0BOB000001"));

        let invite = &parsed[4];
        assert_eq!(invite.channel, "C0NEWCHAN01");
        assert!(invite.ts.is_empty());
        assert_eq!(invite.actor.as_deref(), Some("U0BOB000001"));
    }

    #[test]
    fn mention_in_thread_opens_its_thread() {
        let parsed = items(
            r#"{"ok": true, "items": [{
                "is_unread": true,
                "feed_ts": "1797622000.000100",
                "key": "at_channel.1797622000000100",
                "item": {
                    "type": "at_channel",
                    "message": {
                        "ts": "1797622000.000100",
                        "channel": "C0CUUBJP5CY",
                        "thread_ts": "1797621794.848049",
                        "author_user_id": "U0BOB000001"
                    }
                }
            }]}"#,
        );
        assert_eq!(parsed[0].reply_thread(), Some("1797621794.848049"));
        assert_eq!(parsed[0].actor.as_deref(), Some("U0BOB000001"), "falls back to the author");
    }
}
