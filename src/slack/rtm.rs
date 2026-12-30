//! The real-time socket the web client keeps open
//! (`wss://wss-primary.slack.com`): new messages, edits, reactions, read
//! marks, typing and presence. Reconnects with backoff, through the
//! `reconnect_url` Slack hands out while connected.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest, http::HeaderValue};

use crate::backend::{ConnState, Event, Events, Rtm};
use crate::blockkit::View;
use crate::model::{Conversation, Dnd, Huddle, Message, NotifyPrefs, ServerDraft, User};
use crate::posting::Posting;
use crate::slack::api::{self, Client};

/// The query the web client opens the socket with.
fn url(client: &Client) -> String {
    let start_args = "%3Fagent%3Dclient%26org_wide_aware%3Dtrue%26agent_version%3D1797613059%26eac_cache_ts%3Dtrue%26cache_ts%3D0%26name_tagging%3Dtrue%26only_self_subteams%3Dtrue%26connect_only%3Dtrue%26ms_latest%3Dtrue";
    format!(
        "wss://wss-primary.slack.com/?token={}&sync_desync=1&slack_client=desktop&start_args={start_args}&no_query_on_subscribe=1&flannel=3&lazy_channels=1&batch_presence_aware=1",
        client.creds.token
    )
}

pub async fn run(client: Client, events: Events, mut outgoing: mpsc::UnboundedReceiver<Value>) {
    let mut reconnect: Option<String> = None;
    let mut backoff = 1u64;
    let mut next_id = 1u64;
    loop {
        events.emit(Event::Connection(ConnState::Connecting));
        let target = reconnect.take().unwrap_or_else(|| url(&client));
        let mut request = match target.as_str().into_client_request() {
            Ok(request) => request,
            Err(error) => {
                log::error!("socket url: {error}");
                return;
            }
        };
        let headers = request.headers_mut();
        if let Ok(cookie) = HeaderValue::from_str(&client.cookie_header()) {
            headers.insert("Cookie", cookie);
        }
        headers.insert("Origin", HeaderValue::from_static("https://app.slack.com"));
        headers.insert("User-Agent", HeaderValue::from_static(api::USER_AGENT));

        let socket = tokio::time::timeout(
            Duration::from_secs(20),
            tokio_tungstenite::connect_async(request),
        )
        .await;
        let mut socket = match socket {
            Ok(Ok((socket, _))) => socket,
            Ok(Err(error)) => {
                log::warn!("socket: {error}");
                events.emit(Event::Connection(ConnState::Offline));
                tokio::time::sleep(Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(30);
                continue;
            }
            Err(_) => {
                log::warn!("socket: connect timed out");
                events.emit(Event::Connection(ConnState::Offline));
                tokio::time::sleep(Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(30);
                continue;
            }
        };

        let mut ping = tokio::time::interval(Duration::from_secs(20));
        ping.tick().await;
        let mut last_seen = tokio::time::Instant::now();
        loop {
            tokio::select! {
                frame = socket.next() => {
                    let Some(Ok(frame)) = frame else { break };
                    last_seen = tokio::time::Instant::now();
                    let tungstenite::Message::Text(text) = frame else { continue };
                    let Ok(value) = serde_json::from_str::<Value>(&text) else { continue };
                    match value["type"].as_str().unwrap_or_default() {
                        "hello" => {
                            backoff = 1;
                            events.emit(Event::Connection(ConnState::Connected));
                        }
                        "reconnect_url" => reconnect = value["url"].as_str().map(str::to_owned),
                        "goodbye" => break,
                        _ => {
                            if let Some(event) = parse(&value) {
                                events.emit(Event::Rtm(event));
                            }
                        }
                    }
                }
                Some(mut message) = outgoing.recv() => {
                    message["id"] = json!(next_id);
                    next_id += 1;
                    if socket.send(tungstenite::Message::text(message.to_string())).await.is_err() {
                        break;
                    }
                }
                _ = ping.tick() => {
                    if last_seen.elapsed() > Duration::from_secs(70) {
                        log::warn!("socket: no answer to pings, reconnecting");
                        break;
                    }
                    let message = json!({"type": "ping", "id": next_id});
                    next_id += 1;
                    if socket.send(tungstenite::Message::text(message.to_string())).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = socket.close(None).await;
        events.emit(Event::Connection(ConnState::Offline));
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(30);
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn parse(value: &Value) -> Option<Rtm> {
    let channel = || {
        value["channel"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| value["channel"]["id"].as_str().map(str::to_owned))
            .or_else(|| value["item"]["channel"].as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    Some(match value["type"].as_str()? {
        "message" => match value["subtype"].as_str() {
            Some("message_changed") => Rtm::Changed {
                channel: channel(),
                message: Message::from_json(&value["message"])?,
            },
            Some("message_deleted") => Rtm::Deleted {
                channel: channel(),
                ts: text(&value["deleted_ts"]),
            },
            Some("message_replied") => Rtm::Replied {
                channel: channel(),
                parent: Message::from_json(&value["message"])?,
            },
            _ if value["hidden"].as_bool() == Some(true) => return None,
            _ => Rtm::Message {
                channel: channel(),
                message: Message::from_json(value)?,
            },
        },
        "reaction_added" | "reaction_removed" => Rtm::Reaction {
            channel: channel(),
            ts: text(&value["item"]["ts"]),
            name: text(&value["reaction"]),
            user: text(&value["user"]),
            added: value["type"] == "reaction_added",
        },
        "channel_marked" | "im_marked" | "group_marked" | "mpim_marked" => Rtm::Marked {
            channel: channel(),
            ts: text(&value["ts"]),
            unread: value["unread_count_display"].as_u64().unwrap_or(0) as u32,
            mentions: value["mention_count_display"]
                .as_u64()
                .or_else(|| value["mention_count"].as_u64())
                .unwrap_or(0) as u32,
        },
        "user_typing" => Rtm::Typing {
            channel: channel(),
            thread_ts: value["thread_ts"].as_str().map(str::to_owned),
            user: text(&value["user"]),
        },
        "presence_change" => {
            let users = match value["users"].as_array() {
                Some(users) => users
                    .iter()
                    .filter_map(|user| user.as_str().map(str::to_owned))
                    .collect(),
                None => vec![text(&value["user"])],
            };
            Rtm::Presence {
                users,
                active: value["presence"] == "active",
            }
        }
        "user_change" | "team_join" => Rtm::UserChange(User::from_json(&value["user"])?),
        "channel_joined" | "group_joined" | "im_created" | "mpim_joined" | "channel_created" => {
            let mut conversation = Conversation::from_json(&value["channel"])?;
            if value["type"] == "channel_created" {
                conversation.is_member = value["channel"]["creator"].is_string()
                    && value["channel"]["is_member"].as_bool().unwrap_or(false);
                if !conversation.is_member {
                    return None;
                }
            }
            Rtm::Joined(conversation)
        }
        "channel_left" | "group_left" | "channel_deleted" | "group_close" => Rtm::Left(channel()),
        "channel_archive" | "group_archive" => Rtm::Archived { channel: channel(), on: true },
        "channel_unarchive" | "group_unarchive" => Rtm::Archived { channel: channel(), on: false },
        "member_joined_channel" | "member_left_channel" => Rtm::MembersChanged(channel()),
        "sh_room_join" | "sh_room_leave" | "sh_room_update" => Rtm::Huddle {
            channel: value["huddle"]["channel_id"].as_str().or(value["room"]["channels"][0].as_str())?.to_owned(),
            huddle: Huddle::from_json(&value["room"])?,
        },
        "huddle_invite" => Rtm::HuddleInvite {
            channel: text(&value["channel_id"]),
            from: text(&value["sender_user_id"]),
        },
        "huddle_invite_cancel" => Rtm::HuddleUninvite(text(&value["channel_id"])),
        "channel_section_upserted"
        | "channel_section_deleted"
        | "channel_section_reset"
        | "channel_sections_channels_upserted"
        | "channel_sections_channels_removed" => Rtm::SectionsChanged,
        "channel_rename" | "group_rename" => Rtm::Renamed {
            channel: text(&value["channel"]["id"]),
            name: text(&value["channel"]["name"]),
        },
        "channel_updated" if value["updates"]["properties"].is_object() => Rtm::Posting {
            channel: channel(),
            posting: Posting::from_json(&value["updates"]),
        },
        "im_open" | "mpim_open" => Rtm::Opened(channel()),
        "im_close" | "mpim_close" => Rtm::Closed(channel()),
        "pref_change" if value["name"] == "all_notifications_prefs" => {
            Rtm::NotifyPrefs(NotifyPrefs::from_json(&value["value"]))
        }
        "pref_change" => Rtm::Pref {
            name: text(&value["name"]),
            value: value["value"].clone(),
        },
        "dnd_updated" => Rtm::Dnd(Dnd::from_json(&value["dnd_status"])),
        "draft_create" | "draft_update" => Rtm::Draft(ServerDraft::from_json(&value["draft"])?),
        "draft_delete" | "draft_send" => Rtm::DraftGone(text(&value["draft_id"])),
        "pin_added" | "pin_removed" => Rtm::Pinned {
            channel: text(&value["channel_id"]),
            ts: text(&value["item"]["message"]["ts"]),
            by: (value["type"] == "pin_added").then(|| text(&value["user"])),
        },
        "bookmark_added" | "bookmark_updated" | "bookmark_removed" => {
            let named = [&value["bookmark"]["channel_id"], &value["channel_id"], &value["channel"]];
            Rtm::Bookmarks(named.into_iter().find_map(|channel| channel.as_str())?.to_owned())
        }
        "view_opened" if value["channel_id"].is_string() || value["view"]["type"] == "home" => Rtm::HomeOpened(channel()),
        "view_opened" => Rtm::ViewOpened {
            id: text(&value["view_id"]),
            token: text(&value["client_token"]),
            view: View::from_json(&value["view"]).map(Box::new),
        },
        "commands_changed" | "app_actions_updated" | "apps_changed" | "apps_installed" | "apps_uninstalled" => {
            Rtm::AppsChanged
        }
        "view_updated" => Rtm::ViewUpdated {
            id: text(&value["view_id"]),
            view: View::from_json(&value["view"]).map(Box::new),
        },
        "dialog_opened" => Rtm::DialogOpened {
            id: text(&value["dialog_id"]),
            token: text(&value["client_token"]),
        },
        "subteam_self_added" | "subteam_self_removed" => Rtm::MyGroup {
            id: text(&value["subteam_id"]),
            member: value["type"] == "subteam_self_added",
        },
        _ => return None,
    })
}
