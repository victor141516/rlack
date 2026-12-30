//! The message box: Enter sends, Shift+Enter breaks the line, `@`, `#` and
//! `:` suggest people, channels and emoji, and the toolbar opens the emoji
//! picker.

use std::ops::Range;

use egui::text::CCursor;
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, Frame, Id, Key, Layout, Modifiers, Rect, Sense, Stroke, Ui,
    Vec2, pos2, vec2,
};

use super::view::{PickerTarget, ScheduleForm, Scheduling, ViewState};
use super::{Action, attachments, format, schedule, textbox, widgets};
use crate::backend::CustomEmoji;
use crate::fold::{self, fold};
use crate::model::{ConvKind, Conversation, Shortcut, User, UserGroup};
use crate::richtext::doc::Look;
use crate::theme::{self, Icon};
use crate::workspace::{NEW_MESSAGE, Workspace, commands};

pub struct Spec {
    /// The draft's key: the channel, or `channel/thread_ts`.
    pub key: String,
    pub channel: String,
    pub thread_ts: Option<String>,
    pub placeholder: String,
    /// In a thread: the conversation "Also send to" names.
    pub broadcast_to: Option<String>,
    pub margin: f32,
}

struct Suggestion {
    label: String,
    /// The part of `label` the typed query matched, highlighted.
    matched: Option<Range<usize>>,
    detail: String,
    insert: String,
    /// `(label, id)` of the person or channel the suggestion mentions.
    mention: Option<(String, String)>,
    picture: Picture,
    /// A person who is active: a green dot after the name.
    active: bool,
    /// An app's shortcut, run at once instead of written.
    shortcut: Option<Shortcut>,
}

enum Picture {
    /// A person's picture: its URL and the key its placeholder is drawn from.
    Avatar(Option<String>, String),
    Emoji(String),
    Url(String),
    Icon(Icon),
}

pub fn show(ui: &mut Ui, ws: &Workspace, view: &mut ViewState, spec: Spec, actions: &mut Vec<Action>) {
    let edit_id = Id::unique(("composer", &spec.key));
    let focused = ui.memory(|memory| memory.has_focus(edit_id));
    let now = ui.input(|input| input.time);
    attachments::intake(ui, ws, &spec.channel, &spec.key, spec.thread_ts.is_some(), focused, actions);
    let staged = ws.staged.get(&spec.key).map_or(&[][..], Vec::as_slice);

    // The suggestions are for the word just before the caret.
    let suggestions = {
        let draft = view.draft(&spec.key);
        if draft.dismissed.as_ref().is_some_and(|text| *text == draft.text) {
            Vec::new()
        } else {
            let before = textbox::read(ui.ctx(), edit_id, &draft.text, |doc, at| doc.slice_str(0..at.end).to_owned());
            if focused && let Some(query) = before[token_start(&before)..].strip_prefix('@') {
                ws.want_groups();
                // Those rlack hasn't met yet.
                if !query.is_empty() && ws.people.0 != query {
                    actions.push(Action::SearchPeople(query.to_owned()));
                }
            }
            suggest(ws, &spec.channel, &before)
        }
    };
    let mut accept: Option<usize> = None;
    let mut send = false;
    if focused {
        let draft = view.draft(&spec.key);
        if !suggestions.is_empty() {
            draft.suggestion = draft.suggestion.min(suggestions.len() - 1);
            ui.input_mut(|input| {
                if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    draft.suggestion = (draft.suggestion + 1) % suggestions.len();
                }
                if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    draft.suggestion = (draft.suggestion + suggestions.len() - 1) % suggestions.len();
                }
                if input.consume_key(Modifiers::NONE, Key::Tab) {
                    accept = Some(draft.suggestion);
                }
                if take_enter(input) {
                    // A command typed whole runs.
                    let chosen = &suggestions[draft.suggestion];
                    if draft.text.starts_with('/') && chosen.shortcut.is_none() && chosen.insert.trim_end() == draft.text {
                        send = true;
                    } else {
                        accept = Some(draft.suggestion);
                    }
                }
                if input.consume_key(Modifiers::NONE, Key::Escape) {
                    draft.dismissed = Some(draft.text.clone());
                }
            });
        } else {
            send = ui.input_mut(take_enter);
        }
    }

    let mut format_request = if focused { format::shortcut(ui) } else { None };
    let format_bar = view.format_bar;
    let mut toggle_bar = false;

    let margin = spec.margin;
    let mut frame_rect = Rect::NOTHING;
    let mut toolbar_send = false;
    let mut later = None;
    let mut open_picker: Option<egui::Pos2> = None;
    let mut changed = false;
    let mut refocus = false;
    // Where the word being typed starts on screen, for the suggestions.
    let mut token_at: Option<egui::Pos2> = None;
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: margin as i8,
            right: margin as i8,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            let response = Frame::new()
                .fill(theme::COMPOSER_BG)
                .stroke(Stroke::new(1.0, if focused { theme::MUTED } else { theme::BORDER }))
                .corner_radius(CornerRadius::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let draft = view.draft(&spec.key);
                    if !staged.is_empty() {
                        Frame::NONE
                            .inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 2 })
                            .show(ui, |ui| attachments::staged_strip(ui, staged, &spec.key, actions));
                    }
                    if format_bar {
                        let active = textbox::marks(ui.ctx(), edit_id, &draft.text);
                        Frame::NONE
                            .inner_margin(egui::Margin { left: 6, right: 8, top: 4, bottom: 0 })
                            .show(ui, |ui| {
                                if let Some(mark) = format::bar(ui, &active) {
                                    format_request = Some(mark);
                                }
                            });
                    }
                    Frame::NONE
                        .inner_margin(egui::Margin { left: 12, right: 12, top: 10, bottom: 4 })
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt(("composer-scroll", &spec.key))
                                .max_height(240.0)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    let output = textbox::show(
                                        ui,
                                        ws,
                                        edit_id,
                                        &spec.placeholder,
                                        &mut draft.text,
                                        &mut draft.mentions,
                                        format_request,
                                    );
                                    changed = output.changed;
                                    let start = textbox::read(ui.ctx(), edit_id, &draft.text, |doc, at| {
                                        let before = doc.slice_str(0..at.end);
                                        before[..token_start(before)].chars().count()
                                    });
                                    let at = output.galley.pos_from_cursor(CCursor::new(start));
                                    token_at = Some(output.galley_pos + at.min.to_vec2());
                                });
                        });
                    // Files can't go to the channel from a thread.
                    if let Some(target) = spec.broadcast_to.as_ref().filter(|_| staged.is_empty()) {
                        Frame::NONE
                            .inner_margin(egui::Margin { left: 10, right: 12, top: 2, bottom: 0 })
                            .show(ui, |ui| {
                                ui.checkbox(
                                    &mut draft.broadcast,
                                    egui::RichText::new(format!("Also send to {target}"))
                                        .font(theme::regular(13.0))
                                        .color(theme::MUTED),
                                );
                            });
                    }
                    let can_send = !draft.text.trim().is_empty() || !staged.is_empty();
                    Frame::NONE
                        .inner_margin(egui::Margin { left: 6, right: 8, top: 2, bottom: 6 })
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let (plus, plus_response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                                let hovered = plus_response.hovered();
                                ui.painter().circle_filled(
                                    plus.center(),
                                    14.0,
                                    Color32::from_white_alpha(if hovered { 30 } else { 15 }),
                                );
                                widgets::paint_icon(
                                    ui,
                                    Icon::Plus,
                                    plus.center(),
                                    18.0,
                                    if hovered { theme::TEXT_STRONG } else { theme::TEXT_SECONDARY },
                                );
                                if widgets::named(plus_response, "Attach")
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text("Attach")
                                    .clicked()
                                {
                                    actions.push(Action::Files(attachments::FileAction::Pick { key: spec.key.clone() }));
                                }
                                let emoji = widgets::icon_button(ui, Icon::Smile, 18.0, 30.0, theme::MUTED, "Emoji");
                                if emoji.clicked() {
                                    open_picker = Some(emoji.rect.left_top());
                                }
                                let at =
                                    widgets::icon_button(ui, Icon::At, 18.0, 30.0, theme::MUTED, "Mention someone");
                                if at.clicked() {
                                    if !draft.text.is_empty() && !draft.text.ends_with(char::is_whitespace) {
                                        draft.text.push(' ');
                                    }
                                    draft.text.push('@');
                                    refocus = true;
                                }
                                let (sep, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
                                ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1.0, theme::BORDER_SOFT));
                                let (aa, aa_response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                                if format_bar || aa_response.hovered() {
                                    ui.painter().rect_filled(aa, CornerRadius::same(6), Color32::from_white_alpha(18));
                                }
                                ui.painter().text(
                                    aa.center(),
                                    Align2::CENTER_CENTER,
                                    "Aa",
                                    theme::regular(15.0),
                                    if format_bar || aa_response.hovered() { theme::TEXT_STRONG } else { theme::MUTED },
                                );
                                let label = if format_bar { "Hide formatting" } else { "Show formatting" };
                                if widgets::named(aa_response, label)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(label)
                                    .clicked()
                                {
                                    toggle_bar = true;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    // A message to nobody yet has no place to wait.
                                    if can_send && spec.key != NEW_MESSAGE {
                                        let label = "Schedule for later";
                                        let more =
                                            widgets::icon_button(ui, Icon::ChevronDown, 14.0, 22.0, theme::MUTED, label);
                                        egui::Popup::menu(&more).show(|ui| later = schedule::menu(ui));
                                    }
                                    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                                    if can_send {
                                        ui.painter().rect_filled(
                                            rect,
                                            CornerRadius::same(8),
                                            if response.hovered() {
                                                Color32::from_rgb(0x14, 0x8f, 0x6c)
                                            } else {
                                                theme::SEND
                                            },
                                        );
                                    }
                                    widgets::paint_icon(
                                        ui,
                                        Icon::ArrowUp,
                                        rect.center(),
                                        16.0,
                                        if can_send { Color32::WHITE } else { theme::BORDER },
                                    );
                                    let response = widgets::named(response, "Send now");
                                    if can_send && response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                        toolbar_send = true;
                                    }
                                });
                            });
                        });
                });
            frame_rect = response.response.rect;
        });

    if toggle_bar {
        view.format_bar = !view.format_bar;
    }

    // Typing indicator, in the strip under the box.
    let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let typists = ws.typists(&spec.channel, spec.thread_ts.as_deref(), now);
    if !typists.is_empty() {
        let text = match typists.as_slice() {
            [one] => format!("{one} is typing…"),
            [one, two] => format!("{one} and {two} are typing…"),
            _ => "Several people are typing…".to_owned(),
        };
        ui.painter().text(
            pos2(strip.left() + margin + 4.0, strip.center().y),
            Align2::LEFT_CENTER,
            text,
            theme::bold(12.0),
            theme::MUTED,
        );
    } else {
        let waiting = ws.scheduled_for(&spec.channel, spec.thread_ts.as_deref());
        if waiting > 0 {
            let plural = if waiting == 1 { "message" } else { "messages" };
            let text = format!("{waiting} scheduled {plural} · ");
            let at = pos2(strip.left() + margin + 4.0, strip.center().y);
            let said = ui.painter().text(at, Align2::LEFT_CENTER, text, theme::regular(12.0), theme::MUTED);
            let at = pos2(said.right(), at.y);
            let galley = ui.painter().layout_no_wrap("See all".to_owned(), theme::regular(12.0), theme::LINK);
            let link = Align2::LEFT_CENTER.anchor_size(at, galley.size());
            ui.painter().galley(link.min, galley, theme::LINK);
            let response = ui.interact(link, edit_id.with("scheduled"), Sense::click());
            if widgets::named(response, "See all scheduled messages")
                .on_hover_cursor(CursorIcon::PointingHand)
                .clicked()
            {
                actions.push(Action::ShowScheduled);
            }
        }
    }

    match later {
        Some(schedule::Pick::At(at)) => actions.push(Action::Schedule {
            channel: spec.channel.clone(),
            thread_ts: spec.thread_ts.clone(),
            at,
        }),
        Some(schedule::Pick::Custom) => {
            let what = Scheduling::Composer { channel: spec.channel.clone(), thread_ts: spec.thread_ts.clone() };
            view.schedule = Some(ScheduleForm::new(what, None));
        }
        None => {}
    }

    if refocus {
        view.focus = Some(spec.key.clone());
    }
    if view.focus.as_deref() == Some(spec.key.as_str()) {
        view.focus = None;
        ui.memory_mut(|memory| memory.request_focus(edit_id));
        textbox::caret_to_end(ui.ctx(), edit_id, &view.draft(&spec.key).text);
    }

    if let Some(pos) = open_picker {
        actions.push(Action::Picker(PickerTarget::Composer { key: spec.key.clone() }, pos));
    }

    // Suggestions float above the box.
    if !suggestions.is_empty() && focused {
        let selected = view.draft(&spec.key).suggestion.min(suggestions.len() - 1);
        let at = token_at.unwrap_or(frame_rect.left_top());
        if let Some(clicked) = suggestion_list(ui, at, frame_rect, &suggestions, selected) {
            accept = Some(clicked);
        }
    }
    if let Some(index) = accept
        && let Some(suggestion) = suggestions.get(index)
    {
        // The word before the caret becomes the suggestion; what follows
        // the caret stays.
        let draft = view.draft(&spec.key);
        textbox::edit(ui.ctx(), edit_id, &mut draft.text, |doc, at| {
            let before = doc.slice_str(0..at.end);
            let start = before[..token_start(before)].chars().count();
            let style = doc.style_at(at.end);
            doc.delete(start..at.end);
            doc.insert(start, &suggestion.insert, Look::of(style));
            let after = start + suggestion.insert.chars().count();
            after..after
        });
        if let Some(shortcut) = &suggestion.shortcut {
            actions.push(Action::RunShortcut(Box::new(shortcut.clone()), None));
        }
        if let Some(mention) = &suggestion.mention
            && !draft.mentions.contains(mention)
        {
            draft.mentions.push(mention.clone());
        }
        draft.suggestion = 0;
        ui.memory_mut(|memory| memory.request_focus(edit_id));
    }

    if changed && now - view.last_typing > 3.0 && !view.draft(&spec.key).text.is_empty() {
        view.last_typing = now;
        actions.push(Action::Typing {
            channel: spec.channel.clone(),
            thread_ts: spec.thread_ts.clone(),
        });
    }

    if send || toolbar_send {
        let draft = view.draft(&spec.key);
        let text = draft.text.trim().to_owned();
        // A command, unless files go with it.
        let command = staged.is_empty() && commands::split(&draft.text).is_some() && spec.key != NEW_MESSAGE;
        if command {
            actions.push(Action::RunCommand {
                channel: spec.channel.clone(),
                thread_ts: spec.thread_ts.clone(),
                text,
                mentions: std::mem::take(&mut draft.mentions),
            });
            draft.text.clear();
            ui.memory_mut(|memory| memory.request_focus(edit_id));
        } else if !text.is_empty() || !staged.is_empty() {
            actions.push(Action::Send {
                channel: spec.channel.clone(),
                thread_ts: spec.thread_ts.clone(),
                text,
                broadcast: spec.thread_ts.is_some() && draft.broadcast,
                mentions: std::mem::take(&mut draft.mentions),
            });
            draft.text.clear();
            draft.broadcast = false;
            ui.memory_mut(|memory| memory.request_focus(edit_id));
        }
    }
}

/// Puts `text` (an emoji from the picker) at the composer's caret, a space
/// apart from the words around it, the caret after it and the keyboard
/// back in the composer.
pub fn insert(ctx: &egui::Context, view: &mut ViewState, key: &str, text: &str) {
    let edit_id = Id::unique(("composer", key));
    textbox::edit(ctx, edit_id, &mut view.draft(key).text, |doc, at| {
        let at = at.end;
        let apart = doc.slice_str(0..at).ends_with(|c: char| !c.is_whitespace());
        let piece = format!("{}{text} ", if apart { " " } else { "" });
        doc.insert(at, &piece, Look::of(doc.style_at(at)));
        let after = at + piece.chars().count();
        after..after
    });
    ctx.memory_mut(|memory| memory.request_focus(edit_id));
}

/// Takes a press of Enter alone. `consume_key` would take Shift+Enter for
/// it, which breaks the line.
fn take_enter(input: &mut egui::InputState) -> bool {
    let alone = |event: &egui::Event| {
        matches!(event, egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none())
    };
    let at = input.events.iter().position(alone);
    at.map(|at| input.events.remove(at)).is_some()
}

/// Where the word being typed starts.
fn token_start(text: &str) -> usize {
    text.rfind(char::is_whitespace).map_or(0, |index| {
        index + text[index..].chars().next().map_or(1, char::len_utf8)
    })
}

/// Where `query` sits in `label`, past `skip` bytes of sigil (`@`, `#`,
/// `:`).
fn found(label: &str, query: &str, skip: usize) -> Option<Range<usize>> {
    let at = fold::find(&label[skip..], query)?;
    Some(skip + at.start..skip + at.end)
}

/// The people and user groups `query` could mention, those whose name
/// starts with it first and those only Slack's own search found last.
fn mentions(ws: &Workspace, query: &str) -> Vec<Suggestion> {
    const MOST: usize = 8;
    enum Who<'a> {
        Person(&'a User),
        Group(&'a UserGroup),
    }
    let folded = fold(query);
    let known = if ws.people.0 == query { ws.people.1.as_slice() } else { &[] };
    let mut found: Vec<((u8, String), Who<'_>)> = Vec::new();
    for user in ws.users.values().filter(|user| !user.deleted && user.id != "USLACKBOT") {
        let name = fold(user.label());
        let rank = if query.is_empty() {
            // Apps only when asked for by name, as Slack lists them.
            if user.is_app() {
                continue;
            }
            0
        } else if name.starts_with(&folded) {
            0
        } else if name.contains(&folded)
            || fold(&user.name).starts_with(&folded)
            || fold(&user.real_name).contains(&folded)
        {
            1
        } else if known.contains(&user.id) {
            2
        } else {
            continue;
        };
        found.push(((rank, name), Who::Person(user)));
    }
    // Before a name is typed the people alone are enough.
    for group in ws.groups.items.iter().filter(|group| !query.is_empty() && !group.disabled && !group.handle.is_empty()) {
        let handle = fold(&group.handle);
        if handle.contains(&folded) || fold(&group.name).contains(&folded) {
            found.push(((u8::from(!handle.starts_with(&folded)), handle), Who::Group(group)));
        }
    }
    found.sort_by(|(a, _), (b, _)| a.cmp(b));
    let shown = found.into_iter().take(MOST);
    shown
        .map(|(_, who)| match who {
            Who::Person(user) => person(ws, user, query),
            Who::Group(group) => user_group(group, query),
        })
        .collect()
}

fn person(ws: &Workspace, user: &User, query: &str) -> Suggestion {
    let label = user.label().to_owned();
    let detail = if user.id == ws.self_id {
        "(you)".to_owned()
    } else if user.real_name != label {
        user.real_name.clone()
    } else {
        String::new()
    };
    Suggestion {
        matched: found(&label, query, 0),
        insert: format!("@{label} "),
        detail,
        mention: Some((label.clone(), user.id.clone())),
        picture: Picture::Avatar(user.avatar.clone(), user.id.clone()),
        active: !user.is_app() && ws.is_active(&user.id),
        shortcut: None,
        label,
    }
}

fn user_group(group: &UserGroup, query: &str) -> Suggestion {
    let label = format!("@{}", group.handle);
    let people = if group.members == 1 { "1 member".to_owned() } else { format!("{} members", group.members) };
    Suggestion {
        matched: found(&label, query, 1),
        insert: format!("{label} "),
        detail: format!("{} · {people}", group.name),
        mention: Some((group.handle.clone(), group.id.clone())),
        picture: Picture::Icon(Icon::Users),
        active: false,
        shortcut: None,
        label,
    }
}

/// What the word being typed in `channel`'s composer could become: people
/// and user groups (and, in a channel, `@channel` and `@here` first),
/// channels, or emoji (the most used first), as Slack lists them.
fn suggest(ws: &Workspace, channel: &str, text: &str) -> Vec<Suggestion> {
    let start = token_start(text);
    let token = &text[start..];
    let mut out = Vec::new();
    if start == 0
        && channel != NEW_MESSAGE
        && let Some(query) = token.strip_prefix('/')
    {
        return commands_for(ws, &fold(query));
    }
    if let Some(query) = token.strip_prefix('@') {
        if ws.conversation(channel).is_some_and(Conversation::is_channel) {
            for (range, detail) in [
                ("channel", "Notify everyone in this channel."),
                ("here", "Notify every online member in this channel."),
            ] {
                if range.starts_with(&query.to_lowercase()) {
                    let label = format!("@{range}");
                    out.push(Suggestion {
                        matched: found(&label, query, 1),
                        label,
                        detail: detail.to_owned(),
                        insert: format!("@{range} "),
                        mention: None,
                        picture: Picture::Icon(Icon::Megaphone),
                        active: false,
                        shortcut: None,
                    });
                }
            }
        }
        out.extend(mentions(ws, query));
    } else if let Some(query) = token.strip_prefix('#') {
        let query = fold(query);
        let mut channels: Vec<_> = ws
            .conversations
            .iter()
            .filter(|c| c.is_channel() && !c.is_archived)
            .filter_map(|c| {
                let name = fold(&c.name);
                Some(((!c.is_member, name.find(&query)?, name), c))
            })
            .collect();
        // Yours first, then by how early the name matches, then by name.
        channels.sort_by(|(a, _), (b, _)| a.cmp(b));
        for (_, conversation) in channels.into_iter().take(8) {
            let private = matches!(conversation.kind, ConvKind::Channel { private: true });
            out.push(Suggestion {
                matched: found(&conversation.name, &query, 0),
                label: conversation.name.clone(),
                detail: String::new(),
                insert: format!("#{} ", conversation.name),
                mention: Some((conversation.name.clone(), conversation.id.clone())),
                picture: Picture::Icon(if private { Icon::Lock } else { Icon::Hash }),
                active: false,
                shortcut: None,
            });
        }
    } else if let Some(query) = token.strip_prefix(':')
        && query.len() >= 2
        && !query.contains(':')
    {
        let query = query.to_lowercase();
        let rank = |name: &str| ws.emoji_prefs.frequent.iter().position(|used| used == name).unwrap_or(usize::MAX);
        let mut standard: Vec<(&'static emojis::Emoji, &'static str)> = emojis::iter()
            .filter_map(|emoji| emoji.shortcodes().find(|code| code.starts_with(&query)).map(|code| (emoji, code)))
            .collect();
        standard.sort_by_key(|(_, code)| rank(code));
        for (emoji, code) in standard.into_iter().take(8) {
            let label = format!(":{code}:");
            out.push(Suggestion {
                matched: found(&label, &query, 1),
                label,
                detail: String::new(),
                insert: format!("{} ", emoji.as_str()),
                mention: None,
                picture: Picture::Emoji(emoji.as_str().to_owned()),
                active: false,
                shortcut: None,
            });
        }
        let mut custom: Vec<(&String, &CustomEmoji)> = ws
            .emoji
            .iter()
            .filter(|(name, _)| name.starts_with(&query))
            .collect();
        custom.sort_by(|a, b| a.0.cmp(b.0));
        for (name, target) in custom.into_iter().take(10usize.saturating_sub(out.len())) {
            let label = format!(":{name}:");
            out.push(Suggestion {
                matched: found(&label, &query, 1),
                label,
                detail: String::new(),
                // An alias of a standard emoji goes in as that emoji.
                insert: match target {
                    CustomEmoji::Url(_) => format!(":{name}: "),
                    CustomEmoji::Unicode(text) => format!("{text} "),
                },
                mention: None,
                picture: match target {
                    CustomEmoji::Url(url) => Picture::Url(url.clone()),
                    CustomEmoji::Unicode(text) => Picture::Emoji(text.clone()),
                },
                active: false,
                shortcut: None,
            });
        }
    }
    out
}

/// The commands whose name starts with `query`, and the shortcuts with a
/// word of theirs that does, for a `/` at the start of a message.
fn commands_for(ws: &Workspace, query: &str) -> Vec<Suggestion> {
    const MOST: usize = 10;
    let starts = |name: &str| fold(name).split_whitespace().any(|word| word.starts_with(query));
    let picture = |icon: &Option<String>| match icon {
        Some(icon) => Picture::Url(icon.clone()),
        None => Picture::Icon(Icon::AppsSection),
    };
    let shortcuts = ws.shortcuts.iter().filter(|shortcut| !shortcut.on_message && starts(&shortcut.name));
    let shortcuts = shortcuts.map(|shortcut| Suggestion {
        matched: found(&shortcut.name, query, 0),
        label: shortcut.name.clone(),
        detail: shortcut.app.name.clone(),
        insert: String::new(),
        mention: None,
        picture: picture(&shortcut.app.icon),
        active: false,
        shortcut: Some(shortcut.clone()),
    });
    let commands = ws.commands.iter().filter(|command| fold(&command.name[1..]).starts_with(query));
    let commands = commands.map(|command| Suggestion {
        matched: found(&command.name, query, 1),
        label: command.name.clone(),
        detail: match command.usage.as_str() {
            "" => command.about.clone(),
            usage => format!("{usage}  {}", command.about),
        },
        insert: format!("{} ", command.name),
        mention: None,
        picture: command.app.as_ref().map_or(Picture::Icon(Icon::AppsSection), |app| picture(&app.icon)),
        active: false,
        shortcut: None,
    });
    // Commands first when a name is being typed; with just the slash, the
    // shortcuts, which are fewer.
    if query.is_empty() {
        shortcuts.chain(commands).take(MOST).collect()
    } else {
        commands.chain(shortcuts).take(MOST).collect()
    }
}

/// The suggestions above the word being typed (`at`, its top left), as
/// Slack lists them: the selected row lighter with an "Enter" key cap,
/// the typed part highlighted, and the keys to use at the foot. Near the
/// right of the window they grow to the left of the word instead.
fn suggestion_list(ui: &Ui, at: egui::Pos2, composer: Rect, suggestions: &[Suggestion], selected: usize) -> Option<usize> {
    const WIDTH: f32 = 440.0;
    let width = WIDTH.min(composer.width());
    let window = ui.ctx().content_rect();
    let left = if at.x - 16.0 + width <= window.right() - 8.0 {
        at.x - 16.0
    } else {
        (at.x + 16.0 - width).max(window.left() + 8.0)
    };
    let mut clicked = None;
    egui::Area::new(Id::unique("composer-suggestions"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(left, at.y - 6.0))
        .pivot(Align2::LEFT_BOTTOM)
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(theme::POPUP_BG)
                .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(8))
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(6.0);
                    for (index, suggestion) in suggestions.iter().enumerate() {
                        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                        let chosen = index == selected;
                        if chosen || response.hovered() {
                            ui.painter().rect_filled(rect, 0.0, theme::SUGGESTION_SELECTED);
                        }
                        let mut x = rect.left() + 16.0;
                        let cell = Rect::from_center_size(pos2(x + 10.0, rect.center().y), Vec2::splat(20.0));
                        match &suggestion.picture {
                            Picture::Avatar(url, key) => {
                                widgets::paint_avatar(ui, cell, url.as_deref(), key, &suggestion.label, 4.0);
                            }
                            Picture::Emoji(text) => fastframe_emoji::paint_cluster(ui, text, cell),
                            Picture::Url(url) => {
                                egui::Image::new(url.as_str()).show_loading_spinner(false).paint_at(ui, cell);
                            }
                            Picture::Icon(icon) => widgets::paint_icon(ui, *icon, cell.center(), 16.0, theme::TEXT),
                        }
                        x += 28.0;
                        let label = highlighted(ui, &suggestion.label, suggestion.matched.clone());
                        let mut after = x + label.size().x + 8.0;
                        ui.painter()
                            .galley(pos2(x, rect.center().y - label.size().y / 2.0), label, theme::TEXT_STRONG);
                        if !suggestion.detail.is_empty() {
                            let mut job = egui::text::LayoutJob::simple_singleline(
                                suggestion.detail.clone(),
                                theme::regular(15.0),
                                theme::TEXT_SECONDARY,
                            );
                            // Clear of the key cap.
                            job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - 80.0 - after).max(0.0));
                            let detail = ui.painter().layout_job(job);
                            let at = pos2(after, rect.center().y - detail.size().y / 2.0);
                            after += detail.size().x + 8.0;
                            ui.painter().galley(at, detail, theme::TEXT_SECONDARY);
                        }
                        if suggestion.active {
                            widgets::presence_dot(ui, pos2(after + 3.0, rect.center().y), 4.0, true, theme::POPUP_BG);
                        }
                        if chosen {
                            let cap = ui.painter().layout_no_wrap("Enter".to_owned(), theme::bold(13.0), theme::TEXT_STRONG);
                            let chip = Rect::from_min_size(
                                pos2(rect.right() - 16.0 - cap.size().x - 12.0, rect.center().y - 11.0),
                                vec2(cap.size().x + 12.0, 22.0),
                            );
                            ui.painter().rect_filled(chip, CornerRadius::same(4), theme::MAIN_BG);
                            ui.painter()
                                .galley(chip.center() - cap.size() / 2.0, cap, theme::TEXT_STRONG);
                        }
                        if response.clicked() {
                            clicked = Some(index);
                        }
                    }
                    ui.add_space(6.0);
                    let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
                    ui.painter().rect_filled(
                        foot,
                        CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 },
                        theme::MAIN_BG,
                    );
                    let mut x = foot.left() + 16.0;
                    for (keys, what) in [("↑ ↓", "to navigate"), ("↵", "to select"), ("esc", "to dismiss")] {
                        x = ui
                            .painter()
                            .text(pos2(x, foot.center().y), Align2::LEFT_CENTER, keys, theme::bold(13.0), theme::TEXT)
                            .right()
                            + 5.0;
                        x = ui
                            .painter()
                            .text(pos2(x, foot.center().y), Align2::LEFT_CENTER, what, theme::regular(13.0), theme::TEXT_SECONDARY)
                            .right()
                            + 16.0;
                    }
                });
        });
    clicked
}

/// A suggestion's bold label with the typed part marked, as Slack marks it.
fn highlighted(ui: &Ui, label: &str, matched: Option<Range<usize>>) -> std::sync::Arc<egui::Galley> {
    let plain = egui::text::TextFormat::simple(theme::bold(15.0), theme::TEXT_STRONG);
    let mut job = egui::text::LayoutJob::default();
    match matched.filter(|range| label.is_char_boundary(range.start) && label.is_char_boundary(range.end)) {
        Some(range) => {
            job.append(&label[..range.start], 0.0, plain.clone());
            let mut mark = egui::text::TextFormat::simple(theme::bold(15.0), theme::MENTION_SELF);
            mark.background = theme::MENTION_SELF_BG;
            job.append(&label[range.clone()], 0.0, mark);
            job.append(&label[range.end..], 0.0, plain);
        }
        None => job.append(label, 0.0, plain),
    }
    ui.painter().layout_job(job)
}
