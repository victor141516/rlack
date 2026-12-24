//! Drafts & sent: messages not sent yet (this app's unsent composers and
//! Slack's saved drafts), scheduled ones, and the user's recent messages.

use egui::{Align2, CursorIcon, Rect, RichText, Sense, Stroke, Ui, UiBuilder, Vec2, pos2, vec2};

use super::message::editable_text;
use super::view::{DraftsTab, ScheduleForm, Scheduling, ViewState};
use super::{Action, widgets};
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

const TABS: [(DraftsTab, &str); 3] = [
    (DraftsTab::Drafts, "Drafts"),
    (DraftsTab::Scheduled, "Scheduled"),
    (DraftsTab::Sent, "Sent"),
];

/// One line of a list: where it goes, what it says, and when.
struct Item {
    id: String,
    place: String,
    preview: String,
    when: String,
    open: Action,
    /// Its buttons, shown on hover, the last at the right edge.
    tools: Vec<Tool>,
}

enum Tool {
    /// Forgets an unsent composer, by draft key.
    Forget(String),
    /// Deletes a Slack draft or scheduled message, by id.
    Delete(String),
    SendNow(String),
    /// Asks for another time, starting on this one.
    Reschedule(String, f64),
    Edit { id: String, channel: String, thread_ts: Option<String> },
}

impl Tool {
    fn look(&self) -> (Icon, &'static str) {
        match self {
            Tool::Forget(_) | Tool::Delete(_) => (Icon::Trash, "Delete"),
            Tool::SendNow(_) => (Icon::Send, "Send now"),
            Tool::Reschedule(..) => (Icon::Clock, "Reschedule"),
            Tool::Edit { .. } => (Icon::Pencil, "Cancel schedule and edit"),
        }
    }
}

pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    widgets::page_title(ui, "Drafts & sent");
    let selected = TABS.iter().position(|(tab, _)| *tab == view.drafts_tab).unwrap_or(0);
    let labels = TABS.map(|(_, label)| label);
    if let Some(index) = widgets::tab_row(ui, &labels, selected) {
        view.drafts_tab = TABS[index].0;
    }
    widgets::hline(ui, theme::DIVIDER);

    let (items, loading) = match view.drafts_tab {
        DraftsTab::Drafts => (drafts(ws, view), ws.outbox.loading),
        DraftsTab::Scheduled => (scheduled(ws), ws.outbox.loading),
        DraftsTab::Sent => (sent(ws), ws.outbox.sent_loading),
    };
    if items.is_empty() {
        let rect = ui.available_rect_before_wrap();
        if loading {
            ui.put(
                Rect::from_center_size(rect.center(), Vec2::splat(24.0)),
                egui::Spinner::new().size(24.0).color(theme::MUTED),
            );
        } else if empty(ui, rect, view.drafts_tab) {
            actions.push(Action::NewMessage);
        }
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt(("drafts-view", selected))
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for item in items {
                let (open, used) = row(ui, &item);
                match used.and_then(|index| item.tools.into_iter().nth(index)) {
                    Some(Tool::Forget(key)) => {
                        view.drafts.remove(&key);
                    }
                    Some(Tool::Delete(id)) => actions.push(Action::DeleteDraft(id)),
                    Some(Tool::SendNow(id)) => actions.push(Action::SendScheduled(id)),
                    Some(Tool::Reschedule(id, at)) => {
                        view.schedule = Some(ScheduleForm::new(Scheduling::Again(id), Some(at)));
                    }
                    Some(Tool::Edit { id, channel, thread_ts }) => {
                        actions.push(Action::Unschedule { id, channel, thread_ts });
                    }
                    None if open => actions.push(item.open),
                    None => {}
                }
            }
        });
}

/// `# general`, a DM's name, or "Thread in # general".
fn place(ws: &Workspace, channel: &str, thread: bool) -> String {
    let name = match ws.conversation(channel) {
        Some(c) if c.is_channel() => format!("# {}", c.name),
        Some(c) => ws.title(c),
        None => format!("# {}", ws.channel_label(channel)),
    };
    if thread { format!("Thread in {name}") } else { name }
}

fn one_line(text: &str) -> String {
    crate::richtext::readable(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// This app's unsent composers first, then Slack's drafts for other
/// conversations, newest first.
fn drafts(ws: &Workspace, view: &ViewState) -> Vec<Item> {
    let mut local: Vec<(&String, &str)> = view
        .drafts
        .iter()
        // The New message pane's draft has no conversation to go back to.
        .filter(|(key, draft)| *key != crate::workspace::NEW_MESSAGE && !draft.text.trim().is_empty())
        .map(|(key, draft)| (key, draft.text.as_str()))
        .collect();
    local.sort();
    let mut items: Vec<Item> = local
        .iter()
        .map(|(key, text)| {
            let (channel, thread_ts) = match key.split_once('/') {
                Some((channel, ts)) => (channel, Some(ts)),
                None => (key.as_str(), None),
            };
            Item {
                id: (*key).clone(),
                place: place(ws, channel, thread_ts.is_some()),
                preview: one_line(text),
                when: String::new(),
                open: Action::OpenDraft {
                    channel: channel.to_owned(),
                    thread_ts: thread_ts.map(str::to_owned),
                    saved: None,
                },
                tools: vec![Tool::Forget((*key).clone())],
            }
        })
        .collect();
    let mut saved: Vec<_> = ws
        .outbox
        .drafts
        .iter()
        .filter(|draft| draft.scheduled.is_none())
        .filter(|draft| {
            let key = match &draft.thread_ts {
                Some(ts) => format!("{}/{ts}", draft.channel),
                None => draft.channel.clone(),
            };
            !local.iter().any(|(local, _)| **local == key)
        })
        .collect();
    saved.sort_by(|a, b| b.message.time().total_cmp(&a.message.time()));
    items.extend(saved.into_iter().map(|draft| {
        Item {
            id: draft.id.clone(),
            place: place(ws, &draft.channel, draft.thread_ts.is_some()),
            preview: one_line(&editable_text(ws, &draft.message)),
            when: widgets::when_label(draft.message.time()),
            open: Action::OpenDraft {
                channel: draft.channel.clone(),
                thread_ts: draft.thread_ts.clone(),
                saved: Some(draft.id.clone()),
            },
            tools: vec![Tool::Delete(draft.id.clone())],
        }
    }));
    items
}

/// Scheduled messages, soonest first.
fn scheduled(ws: &Workspace) -> Vec<Item> {
    let mut drafts: Vec<_> = ws.outbox.drafts.iter().filter(|draft| draft.scheduled.is_some()).collect();
    drafts.sort_by(|a, b| a.scheduled.unwrap_or_default().total_cmp(&b.scheduled.unwrap_or_default()));
    drafts
        .into_iter()
        .map(|draft| Item {
            id: draft.id.clone(),
            place: place(ws, &draft.channel, draft.thread_ts.is_some()),
            preview: one_line(&editable_text(ws, &draft.message)),
            when: format!("Sends {}", widgets::when_label(draft.scheduled.unwrap_or_default())),
            open: Action::OpenDraft {
                channel: draft.channel.clone(),
                thread_ts: draft.thread_ts.clone(),
                saved: None,
            },
            tools: {
                let at = draft.scheduled.unwrap_or_default();
                let mut tools = vec![Tool::Reschedule(draft.id.clone(), at), Tool::Delete(draft.id.clone())];
                // Its files stay with Slack's copy, which only its time sends.
                if draft.files.is_empty() {
                    let edit = Tool::Edit {
                        id: draft.id.clone(),
                        channel: draft.channel.clone(),
                        thread_ts: draft.thread_ts.clone(),
                    };
                    tools.splice(0..0, [Tool::SendNow(draft.id.clone()), edit]);
                }
                tools
            },
        })
        .collect()
}

/// The user's recent messages, newest first; each opens where it was said.
fn sent(ws: &Workspace) -> Vec<Item> {
    ws.outbox
        .sent
        .iter()
        .map(|hit| {
            let reply = hit.message.thread_ts.as_ref().is_some_and(|ts| *ts != hit.message.ts);
            let place = if ws.conversation(&hit.channel).is_some() || hit.channel_name.is_empty() {
                place(ws, &hit.channel, reply)
            } else if reply {
                format!("Thread in # {}", hit.channel_name)
            } else {
                format!("# {}", hit.channel_name)
            };
            Item {
                id: format!("{}/{}", hit.channel, hit.message.ts),
                place,
                preview: one_line(&editable_text(ws, &hit.message)),
                when: widgets::when_label(hit.message.time()),
                open: Action::OpenResult {
                    channel: hit.channel.clone(),
                    ts: hit.message.ts.clone(),
                    thread_ts: hit.message.thread_ts.clone(),
                },
                tools: Vec::new(),
            }
        })
        .collect()
}

/// One list row; whether it was clicked, and which of its buttons was.
fn row(ui: &mut Ui, item: &Item) -> (bool, Option<usize>) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(rect, 0.0, theme::MESSAGE_HOVER);
    }
    let left = rect.left() + 20.0;
    let mut right = rect.right() - 20.0;
    let mut used = None;
    if hovered {
        for (index, tool) in item.tools.iter().enumerate().rev() {
            let (icon, label) = tool.look();
            let button = Rect::from_center_size(pos2(right - 14.0, rect.center().y), Vec2::splat(28.0));
            let response = ui.interact(button, ui.scope_id().with((label, &item.id)), Sense::click());
            widgets::paint_icon_button(ui, button, &response, icon, 16.0, theme::MUTED);
            let response = widgets::named(response, label).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(label);
            if response.clicked() {
                used = Some(index);
            }
            right = button.left() - 4.0;
        }
        right -= 4.0;
    }
    let when = ui.painter().text(
        pos2(right, rect.top() + 21.0),
        Align2::RIGHT_CENTER,
        &item.when,
        theme::regular(13.0),
        theme::MUTED,
    );
    let place_clip = Rect::from_min_max(pos2(left, rect.top()), pos2(when.left() - 12.0, rect.bottom()));
    ui.painter().with_clip_rect(place_clip).text(
        pos2(left, rect.top() + 21.0),
        Align2::LEFT_CENTER,
        &item.place,
        theme::black(15.0),
        theme::TEXT_STRONG,
    );
    let preview_clip = Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom()));
    ui.painter().with_clip_rect(preview_clip).text(
        pos2(left, rect.top() + 43.0),
        Align2::LEFT_CENTER,
        &item.preview,
        theme::regular(15.0),
        theme::TEXT,
    );
    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme::DIVIDER));
    let label = format!("{}: {}", item.place, item.preview);
    let open = widgets::named(response, &label)
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked();
    (open, used)
}

/// The tab's empty state; true when its New Message button was clicked.
fn empty(ui: &mut Ui, rect: Rect, tab: DraftsTab) -> bool {
    let (icon, title, text) = match tab {
        DraftsTab::Drafts => (
            Icon::Pencil,
            "Draft messages to send when you’re ready",
            "Start typing a message anywhere, then find it here. Re-read, revise, and send whenever you’d like.",
        ),
        DraftsTab::Scheduled => (
            Icon::Clock,
            "Schedule messages to send later",
            "Use the arrow beside the send button to pick a time. Messages wait here until then, and you can change or delete them.",
        ),
        DraftsTab::Sent => (
            Icon::Send,
            "Nothing sent yet",
            "Messages you send in channels and direct messages show up here.",
        ),
    };
    let block = Rect::from_center_size(rect.center() + vec2(0.0, 90.0), vec2(420.0, 260.0));
    let mut clicked = false;
    ui.scope_builder(UiBuilder::new().max_rect(block), |ui| {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let (picture, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
            widgets::paint_icon(ui, icon, picture.center(), 60.0, theme::chrome().selected);
            ui.add_space(24.0);
            ui.label(RichText::new(title).font(theme::black(18.0)).color(theme::TEXT_STRONG));
            ui.add_space(10.0);
            ui.label(RichText::new(text).font(theme::regular(15.0)).color(theme::TEXT));
            if tab == DraftsTab::Drafts {
                ui.add_space(22.0);
                clicked = widgets::outline_button(ui, "New Message").clicked();
            }
        });
    });
    clicked
}
