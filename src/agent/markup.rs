//! What agents read and write: messages as JSON whose text is written as
//! in a message box, except that mentions carry ids (`<@U123|Ana>`), so
//! the text can be sent back as it was read.

use chrono::{Local, SecondsFormat, TimeZone};
use serde_json::{Map, Value, json};

use crate::model::{ConvKind, Conversation, FileInfo, Message, User, ts_seconds};
use crate::richtext::{self, Block, Inline};
use crate::workspace::Workspace;

/// Where a text mentions somebody or a channel: `<@U123>`, `<@U123|Ana>`,
/// `<#C123>`. The range, the `@` or `#`, and the id.
fn references(text: &str) -> Vec<(std::ops::Range<usize>, char, &str)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(start) = text[from..].find('<').map(|at| from + at) {
        from = start + 1;
        let Some(sigil @ ('@' | '#')) = text[from..].chars().next() else { continue };
        let Some(end) = text[from..].find('>').map(|at| from + at) else { break };
        let inner = &text[from + 1..end];
        let id = inner.split_once('|').map_or(inner, |(id, _)| id);
        if id.len() > 1 && id.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
            found.push((start..end + 1, sigil, id));
            from = end + 1;
        }
    }
    found
}

/// The ids a text mentions.
pub fn mentioned(text: &str) -> Vec<String> {
    references(text).into_iter().map(|(_, _, id)| id.to_owned()).collect()
}

/// `text` as a message box holds it: `@name` and `#name`, with the
/// `(name, id)` pairs that make them mentions. Two ids of the same name
/// can't be told apart by it, so the second goes by its id.
pub fn composed(text: &str, name: &dyn Fn(&str) -> String) -> (String, Vec<(String, String)>) {
    let mut out = String::with_capacity(text.len());
    let mut mentions: Vec<(String, String)> = Vec::new();
    let mut copied = 0;
    for (range, sigil, id) in references(text) {
        out.push_str(&text[copied..range.start]);
        copied = range.end;
        // A mention only starts at a word's edge.
        if out.chars().next_back().is_some_and(char::is_alphanumeric) {
            out.push(' ');
        }
        let mut label = name(id);
        if mentions.iter().any(|(known, other)| *known == label && other != id) {
            id.clone_into(&mut label);
        }
        out.push(sigil);
        out.push_str(&label);
        mentions.push((label, id.to_owned()));
    }
    out.push_str(&text[copied..]);
    (out, mentions)
}

fn text_of(ws: &Workspace, blocks: &[Block]) -> String {
    let marked = crate::richtext::composer_text(blocks, &|inline| match inline {
        Inline::User { id } => format!("<@{id}|{}>", ws.user_label(id)),
        Inline::Channel { id, name } => {
            format!("<#{id}|{}>", name.clone().unwrap_or_else(|| ws.channel_label(id)))
        }
        Inline::UserGroup { id, name } => {
            format!("<@{id}|{}>", ws.group_label(id, name.as_deref()).trim_start_matches('@'))
        }
        _ => String::new(),
    });
    crate::richtext::readable(&marked)
}

/// A message's text, its mentions with their ids.
pub fn message_text(ws: &Workspace, message: &Message) -> String {
    if let Some(huddle) = &message.huddle {
        return huddle.says();
    }
    let text = text_of(ws, &message.blocks);
    if text.is_empty() { message.text.clone() } else { text }
}

/// The people a message shows: its author, repliers, those who reacted and
/// those it mentions.
pub fn people(message: &Message) -> Vec<String> {
    let mut ids: Vec<String> = message.user.iter().chain(&message.reply_users).cloned().collect();
    ids.extend(message.reactions.iter().flat_map(|reaction| reaction.users.iter().cloned()));
    ids.extend(named_in(message, |inline| match inline {
        Inline::User { id } => Some(id.clone()),
        _ => None,
    }));
    ids
}

/// The user groups a message mentions.
pub fn groups(message: &Message) -> Vec<String> {
    named_in(message, |inline| match inline {
        Inline::UserGroup { id, .. } => Some(id.clone()),
        _ => None,
    })
}

/// What `pick` takes from a message's text and its attachments'.
fn named_in(message: &Message, pick: impl Fn(&Inline) -> Option<String>) -> Vec<String> {
    let mut ids = Vec::new();
    let mut take = |inlines: &[Inline]| ids.extend(inlines.iter().filter_map(&pick));
    let attached = message
        .attachments
        .iter()
        .flat_map(|attachment| attachment.pretext.iter().chain(richtext::text_blocks(&attachment.body)));
    for block in richtext::text_blocks(&message.blocks).chain(attached) {
        match block {
            Block::Paragraph(inlines) | Block::Quote(inlines) | Block::Header(inlines) | Block::Context(inlines) => {
                take(inlines);
            }
            Block::List { items, .. } => items.iter().for_each(|item| take(item)),
            _ => {}
        }
    }
    ids
}

/// Seconds since the epoch as local time, `2026-12-22T15:04:05+01:00`.
pub fn time(seconds: f64) -> Value {
    match Local.timestamp_opt(seconds as i64, 0).single() {
        Some(time) => time.to_rfc3339_opts(SecondsFormat::Secs, false).into(),
        None => Value::Null,
    }
}

/// An object without its empty fields.
fn object(fields: Value) -> Value {
    let Value::Object(fields) = fields else { return fields };
    let kept: Map<String, Value> = fields
        .into_iter()
        .filter(|(_, value)| match value {
            Value::Null | Value::Bool(false) => false,
            Value::String(text) => !text.is_empty(),
            Value::Array(items) => !items.is_empty(),
            _ => true,
        })
        .collect();
    Value::Object(kept)
}

pub fn message(ws: &Workspace, message: &Message) -> Value {
    let (author, _, bot) = ws.author(message);
    let reactions: Vec<Value> = message
        .reactions
        .iter()
        .map(|reaction| {
            json!({
                "name": reaction.name,
                "count": reaction.count,
                "by": reaction.users.iter().map(|user| ws.user_label(user)).collect::<Vec<_>>(),
                "mine": reaction.users.contains(&ws.self_id),
            })
        })
        .collect();
    let attachments: Vec<Value> = message
        .attachments
        .iter()
        .map(|attachment| {
            let body = [text_of(ws, &attachment.pretext), text_of(ws, &attachment.body)];
            object(json!({
                "from": attachment.service_name,
                "author": attachment.author,
                "title": attachment.title,
                "link": attachment.title_link,
                "text": body.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n"),
                "forwarded_from": attachment.shared.as_ref().map(|shared| json!({
                    "author": shared.author_name,
                    "channel": shared.channel,
                    "ts": shared.ts,
                })),
            }))
        })
        .collect();
    object(json!({
        "ts": message.ts,
        "time": time(message.time()),
        "author": author,
        "author_id": message.user,
        "is_you": message.user.as_deref() == Some(ws.self_id.as_str()),
        "is_app": bot,
        "event": message.is_system().then_some(message.subtype.as_deref()).flatten(),
        "text": message_text(ws, message),
        "edited": message.edited,
        "thread_ts": message.thread_ts,
        "replies": (message.reply_count > 0).then_some(message.reply_count),
        "latest_reply": message.latest_reply,
        "following_thread": message.subscribed,
        "pinned": message.pinned_by.is_some(),
        "reactions": reactions,
        "files": message.files.iter().map(file).collect::<Vec<_>>(),
        "attachments": attachments,
    }))
}

pub fn file(file: &FileInfo) -> Value {
    object(json!({
        "id": file.id,
        "name": file.name,
        "title": if file.title == file.name { "" } else { file.title.as_str() },
        "type": file.mimetype,
        "size": file.size,
        "link": file.permalink,
    }))
}

pub fn conversation(ws: &Workspace, conversation: &Conversation) -> Value {
    let kind = match conversation.kind {
        ConvKind::Channel { private: false } => "channel",
        ConvKind::Channel { private: true } => "private_channel",
        ConvKind::Im { .. } => "dm",
        ConvKind::Mpim => "group_dm",
    };
    let huddle = ws.huddle(&conversation.id).map(|huddle| &huddle.participants);
    object(json!({
        "id": conversation.id,
        "kind": kind,
        "in_huddle": huddle.into_iter().flatten().map(|user| ws.user_label(user)).collect::<Vec<_>>(),
        "section": ws.own_section(&conversation.id),
        "name": ws.title(conversation),
        "person_id": conversation.im_user(),
        "not_a_member": conversation.is_channel() && !conversation.is_member,
        "archived": conversation.is_archived,
        "topic": conversation.topic,
        "description": conversation.purpose,
        "starred": ws.starred.contains(&conversation.id),
        "unread": conversation.has_unreads,
        "unread_mentions": (conversation.mentions > 0).then_some(conversation.mentions),
        "last_read": conversation.last_read,
        "latest": (ts_seconds(&conversation.latest) > 0.0).then_some(conversation.latest.as_str()),
    }))
}

pub fn user(user: &User) -> Value {
    let status = format!("{} {}", user.status_emoji, user.status_text);
    object(json!({
        "id": user.id,
        "name": user.label(),
        "real_name": if user.real_name == user.label() { "" } else { user.real_name.as_str() },
        "username": user.name,
        "title": user.title,
        "status": status.trim(),
        "timezone": user.tz_label,
        "is_app": user.is_bot || user.is_app_user,
        "deactivated": user.deleted,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::richtext::to_blocks;

    fn elements(text: &str, name: &dyn Fn(&str) -> String) -> Value {
        let (text, mentions) = composed(text, name);
        to_blocks(&text, &mentions, &|_| false)[0]["elements"][0]["elements"].clone()
    }

    #[test]
    fn mentions_with_ids_become_mentions() {
        let name = |id: &str| if id == "C7" { "general".to_owned() } else { "Ana".to_owned() };
        assert_eq!(
            elements("hi<@U1|Whoever>, see *<#C7>*", &name),
            json!([
                {"type": "text", "text": "hi "},
                {"type": "user", "user_id": "U1"},
                {"type": "text", "text": ", see "},
                {"type": "channel", "channel_id": "C7"},
            ])
        );
    }

    #[test]
    fn namesakes_stay_two_people() {
        let name = |_: &str| "Ana".to_owned();
        let found = elements("<@U1> and <@U2> and <@U1>", &name);
        let ids: Vec<&str> = found.as_array().unwrap().iter().filter_map(|e| e["user_id"].as_str()).collect();
        assert_eq!(ids, ["U1", "U2", "U1"]);
    }

    #[test]
    fn user_groups_are_mentioned_like_people() {
        assert_eq!(
            elements("<@S1|design>, look", &|_| "design".to_owned()),
            json!([{"type": "usergroup", "usergroup_id": "S1"}, {"type": "text", "text": ", look"}])
        );
    }

    #[test]
    fn a_written_name_alerts_nobody() {
        let (text, mentions) = composed("thanks @Ana, 1 < 2 <b> <@nobody>", &|id| id.to_owned());
        assert_eq!(text, "thanks @Ana, 1 < 2 <b> <@nobody>");
        assert!(mentions.is_empty());
    }
}
