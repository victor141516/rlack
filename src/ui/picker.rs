//! The emoji picker, as Slack's: category tabs, a search box, the most used
//! emoji and then every emoji by category (the workspace's own last), and a
//! footer naming the emoji under the pointer or choosing the skin tone.

use egui::{Align2, CornerRadius, Frame, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use super::Action;
use super::view::{PickerTarget, ViewState};
use super::widgets;
use crate::backend::CustomEmoji;
use crate::richtext;
use crate::theme::{self, Icon};
use crate::workspace::Workspace;

const COLUMNS: usize = 9;
const CELL: f32 = 36.0;
const PAD: f32 = 16.0;
const WIDTH: f32 = COLUMNS as f32 * CELL + 2.0 * PAD;
const HEIGHT: f32 = 518.0;
const TABS: f32 = 44.0;
const SEARCH: f32 = 64.0;
const FOOTER: f32 = 56.0;
/// The raised hand in each skin tone, for the footer's choice.
const TONES: [Option<u8>; 6] = [None, Some(2), Some(3), Some(4), Some(5), Some(6)];

struct Category {
    title: &'static str,
    icon: Icon,
    groups: &'static [emojis::Group],
}

/// Slack's categories: Unicode's groups, smileys and people together.
const CATEGORIES: [Category; 8] = [
    Category {
        title: "Smileys & People",
        icon: Icon::Smile,
        groups: &[emojis::Group::SmileysAndEmotion, emojis::Group::PeopleAndBody],
    },
    Category {
        title: "Animals & Nature",
        icon: Icon::Leaf,
        groups: &[emojis::Group::AnimalsAndNature],
    },
    Category {
        title: "Food & Drink",
        icon: Icon::Hamburger,
        groups: &[emojis::Group::FoodAndDrink],
    },
    Category {
        title: "Travel & Places",
        icon: Icon::Plane,
        groups: &[emojis::Group::TravelAndPlaces],
    },
    Category {
        title: "Activities",
        icon: Icon::Volleyball,
        groups: &[emojis::Group::Activities],
    },
    Category {
        title: "Objects",
        icon: Icon::Lightbulb,
        groups: &[emojis::Group::Objects],
    },
    Category {
        title: "Symbols",
        icon: Icon::Heart,
        groups: &[emojis::Group::Symbols],
    },
    Category {
        title: "Flags",
        icon: Icon::Flag,
        groups: &[emojis::Group::Flags],
    },
];

#[derive(Clone, Copy)]
enum Item<'a> {
    Standard(&'static emojis::Emoji),
    /// A workspace emoji: its name and picture.
    Custom(&'a str, &'a str),
}

impl<'a> Item<'a> {
    /// The Slack name, without a skin tone.
    fn code(self) -> &'a str {
        match self {
            Item::Standard(emoji) => emoji.shortcode().unwrap_or_else(|| emoji.name()),
            Item::Custom(name, _) => name,
        }
    }

    /// What to send: the Slack name, with the skin tone when the emoji has
    /// them.
    fn name(self, tone: Option<u8>) -> String {
        match (self, tone) {
            (Item::Standard(emoji), Some(tone)) if emoji.skin_tones().is_some() => {
                format!("{}::skin-tone-{tone}", self.code())
            }
            _ => self.code().to_owned(),
        }
    }

    fn paint(self, ui: &Ui, center: egui::Pos2, size: f32, tone: Option<u8>) {
        match self {
            Item::Standard(emoji) => {
                let shown = match tone.and_then(richtext::skin_tone_of) {
                    Some(tone) => emoji.with_skin_tone(tone).unwrap_or(emoji),
                    None => emoji,
                };
                // As a picture in a fixed cell: as text, an emoji newer than
                // egui's monochrome fonts would be laid out narrow and small.
                fastframe_emoji::paint_cluster(ui, shown.as_str(), Rect::from_center_size(center, Vec2::splat(size)));
            }
            Item::Custom(_, url) => {
                egui::Image::new(url)
                    .show_loading_spinner(false)
                    .paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
            }
        }
    }
}

struct Section<'a> {
    /// Empty for search results, which have no heading.
    title: &'static str,
    icon: Icon,
    items: Vec<Item<'a>>,
}

/// One line of the grid: a section's heading, or a row of its emoji
/// starting at an index.
enum Line {
    Heading(usize),
    Row(usize, usize),
}

fn sections<'a>(ws: &'a Workspace, query: &str) -> Vec<Section<'a>> {
    let custom = || {
        let mut custom: Vec<Item<'a>> = ws
            .emoji
            .iter()
            .filter_map(|(name, target)| match target {
                CustomEmoji::Url(url) if query.is_empty() || name.contains(query) => {
                    Some(Item::Custom(name.as_str(), url.as_str()))
                }
                _ => None,
            })
            .collect();
        custom.sort_unstable_by(|a, b| a.code().cmp(b.code()));
        custom
    };
    if !query.is_empty() {
        let mut items: Vec<Item<'a>> = emojis::iter()
            .filter(|emoji| emoji.shortcodes().any(|code| code.contains(query)))
            .map(Item::Standard)
            .collect();
        items.extend(custom());
        return vec![Section {
            title: "",
            icon: Icon::Search,
            items,
        }];
    }
    let mut out = Vec::with_capacity(CATEGORIES.len() + 2);
    let frequent: Vec<Item<'a>> = ws
        .emoji_prefs
        .frequent
        .iter()
        .filter_map(|name| match richtext::standard_emoji(name) {
            Some(emoji) => Some(Item::Standard(emoji)),
            None => match ws.emoji.get_key_value(name) {
                Some((name, CustomEmoji::Url(url))) => Some(Item::Custom(name.as_str(), url.as_str())),
                _ => None,
            },
        })
        .take(2 * COLUMNS)
        .collect();
    out.push(Section {
        title: "Frequently Used",
        icon: Icon::Clock,
        items: frequent,
    });
    for category in &CATEGORIES {
        out.push(Section {
            title: category.title,
            icon: category.icon,
            items: category
                .groups
                .iter()
                .flat_map(|group| group.emojis())
                .filter(|emoji| emoji.shortcode().is_some())
                .map(Item::Standard)
                .collect(),
        });
    }
    out.push(Section {
        title: "Custom",
        icon: Icon::Sparkles,
        items: custom(),
    });
    out.retain(|section| !section.items.is_empty());
    out
}

/// Shows the picker when one is open and returns the emoji picked.
pub fn show(
    ctx: &egui::Context,
    ws: &Workspace,
    view: &mut ViewState,
    actions: &mut Vec<Action>,
) -> Option<(PickerTarget, String)> {
    let (target, anchor) = view.picker.clone()?;
    let screen = ctx.content_rect();
    let mut pos = anchor;
    if pos.y + HEIGHT > screen.bottom() - 8.0 {
        pos.y = (anchor.y - HEIGHT - 36.0).max(screen.top() + 8.0);
    }
    pos.x = pos.x.min(screen.right() - WIDTH - 8.0).max(screen.left() + 8.0);

    let query = view.picker_query.to_lowercase();
    let tone = ws.emoji_prefs.skin_tone;
    let sections = sections(ws, &query);
    let mut lines = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        if !section.title.is_empty() {
            lines.push(Line::Heading(index));
        }
        lines.extend((0..section.items.len()).step_by(COLUMNS).map(|start| Line::Row(index, start)));
    }
    let offset_id = Id::unique("emoji-grid-offset");
    let offset = ctx.data(|data| data.get_temp::<f32>(offset_id)).unwrap_or(0.0);
    // The section scrolled to: the last heading at or above the top.
    let active = lines
        .iter()
        .enumerate()
        .take_while(|(line, _)| *line as f32 * CELL <= offset + 1.0)
        .filter_map(|(_, line)| match line {
            Line::Heading(section) => Some(*section),
            Line::Row(..) => None,
        })
        .last()
        .unwrap_or(0);

    let mut picked = None;
    let mut hovered: Option<Item<'_>> = None;
    let mut jump = None;
    let area = egui::Area::new(Id::unique("emoji-picker"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::POPUP_BG)
                .stroke(Stroke::new(1.0, theme::BORDER_SOFT))
                .corner_radius(CornerRadius::same(10))
                .shadow(ui.visuals().popup_shadow)
                .show(ui, |ui| {
                    ui.set_width(WIDTH);
                    ui.set_height(HEIGHT);
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    if query.is_empty() {
                        jump = category_tabs(ui, &sections, active).map(|section| {
                            lines
                                .iter()
                                .position(|line| matches!(line, Line::Heading(at) if *at == section))
                                .unwrap_or(0) as f32
                                * CELL
                        });
                    } else {
                        ui.allocate_exact_size(vec2(WIDTH, TABS), Sense::hover());
                    }
                    widgets::hline(ui, theme::BORDER_SOFT);
                    let search = search_box(ui, &mut view.picker_query);
                    if search.has_focus()
                        && ui.input(|input| input.key_pressed(Key::Enter))
                        && let Some(first) = sections.first().and_then(|section| section.items.first())
                    {
                        picked = Some(first.name(tone));
                    }
                    let mut scroll = egui::ScrollArea::vertical()
                        .id_salt("emoji-grid")
                        .max_height(HEIGHT - TABS - 1.0 - SEARCH - FOOTER - 1.0)
                        .auto_shrink(false);
                    if let Some(y) = jump {
                        scroll = scroll.vertical_scroll_offset(y);
                    }
                    let output = scroll.show_rows(ui, CELL, lines.len(), |ui, range| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        for line in &lines[range] {
                            let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, CELL), Sense::hover());
                            match *line {
                                Line::Heading(section) => {
                                    ui.painter().text(
                                        pos2(rect.left() + PAD + 2.0, rect.center().y + 4.0),
                                        Align2::LEFT_CENTER,
                                        sections[section].title,
                                        theme::bold(15.0),
                                        theme::TEXT_STRONG,
                                    );
                                }
                                Line::Row(section, start) => {
                                    let items = &sections[section].items;
                                    for (column, item) in items[start..(start + COLUMNS).min(items.len())].iter().enumerate() {
                                        let cell = Rect::from_min_size(
                                            pos2(rect.left() + PAD + column as f32 * CELL, rect.top()),
                                            Vec2::splat(CELL),
                                        );
                                        let response = ui.interact(cell, ui.scope_id().with(("emoji", section, start + column)), Sense::click());
                                        if response.hovered() {
                                            ui.painter().rect_filled(cell, CornerRadius::same(6), theme::MESSAGE_HOVER);
                                            hovered = Some(*item);
                                        }
                                        item.paint(ui, cell.center(), 24.0, tone);
                                        if response.clicked() {
                                            picked = Some(item.name(tone));
                                        }
                                    }
                                }
                            }
                        }
                    });
                    ctx.data_mut(|data| data.insert_temp(offset_id, output.state.clamped_offset().y));
                    widgets::hline(ui, theme::BORDER_SOFT);
                    footer(ui, ws, view, hovered, tone, actions);
                });
        });

    let escape = ctx.input(|input| input.key_pressed(Key::Escape));
    let clicked_outside = area.response.clicked_elsewhere();
    if picked.is_some() || escape || clicked_outside {
        view.picker = None;
        view.picker_query.clear();
        view.picker_tones = false;
    }
    picked.map(|name| (target, name))
}

/// The row of category icons; the section clicked, to scroll to.
fn category_tabs(ui: &mut Ui, sections: &[Section<'_>], active: usize) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, TABS), Sense::hover());
    let width = (WIDTH - 2.0 * 8.0) / sections.len() as f32;
    let mut clicked = None;
    for (index, section) in sections.iter().enumerate() {
        let tab = Rect::from_min_size(pos2(rect.left() + 8.0 + index as f32 * width, rect.top()), vec2(width, TABS));
        let response = ui.interact(tab, ui.scope_id().with(("emoji-category", index)), Sense::click());
        let strong = index == active || response.hovered();
        widgets::paint_icon(
            ui,
            section.icon,
            tab.center(),
            18.0,
            if strong { theme::TEXT_STRONG } else { theme::MUTED },
        );
        if index == active {
            ui.painter().rect_filled(
                Rect::from_min_max(pos2(tab.left() + 4.0, tab.bottom() - 2.0), pos2(tab.right() - 4.0, tab.bottom())),
                CornerRadius::same(1),
                theme::TEXT_STRONG,
            );
        }
        if widgets::named(response, section.title)
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(section.title)
            .clicked()
        {
            clicked = Some(index);
        }
    }
    clicked
}

/// "Search all emoji", focused while the picker is open.
fn search_box(ui: &mut Ui, query: &mut String) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, SEARCH), Sense::hover());
    let field = Rect::from_min_max(pos2(rect.left() + PAD, rect.top() + 14.0), pos2(rect.right() - PAD, rect.bottom() - 10.0));
    ui.painter().rect(field, CornerRadius::same(8), theme::COMPOSER_BG, Stroke::new(1.0, theme::LINK), StrokeKind::Inside);
    widgets::paint_icon(ui, Icon::Search, pos2(field.left() + 18.0, field.center().y), 15.0, theme::MUTED);
    let response = ui.put(
        Rect::from_min_max(pos2(field.left() + 34.0, field.top()), pos2(field.right() - 8.0, field.bottom())),
        egui::TextEdit::singleline(query)
            .id(Id::unique("emoji-picker-search"))
            .frame(Frame::NONE)
            .hint_text(egui::RichText::new("Search all emoji").color(theme::PLACEHOLDER))
            .font(theme::regular(15.0))
            .align(Align2::LEFT_CENTER)
            .desired_width(f32::INFINITY),
    );
    super::textmenu::field(&response);
    if !response.has_focus() && !response.lost_focus() {
        response.request_focus();
    }
    response
}

/// The emoji under the pointer, large, with its name; otherwise adding
/// emoji and the skin tone choice.
fn footer(
    ui: &mut Ui,
    ws: &Workspace,
    view: &mut ViewState,
    hovered: Option<Item<'_>>,
    tone: Option<u8>,
    actions: &mut Vec<Action>,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, FOOTER), Sense::hover());
    let y = rect.center().y;
    if let Some(item) = hovered {
        item.paint(ui, pos2(rect.left() + PAD + 16.0, y), 32.0, tone);
        ui.painter().text(
            pos2(rect.left() + PAD + 44.0, y),
            Align2::LEFT_CENTER,
            format!(":{}:", item.code()),
            theme::bold(15.0),
            theme::TEXT_STRONG,
        );
        return;
    }
    let hand = emojis::get("✋");
    if view.picker_tones {
        for (index, choice) in TONES.iter().rev().enumerate() {
            let cell = Rect::from_center_size(pos2(rect.right() - PAD - 18.0 - index as f32 * CELL, y), Vec2::splat(CELL));
            let response = ui.interact(cell, ui.scope_id().with(("skin-tone", index)), Sense::click());
            if *choice == tone || response.hovered() {
                ui.painter().rect_filled(cell, CornerRadius::same(6), theme::MESSAGE_HOVER);
            }
            if let Some(hand) = hand {
                Item::Standard(hand).paint(ui, cell.center(), 24.0, *choice);
            }
            let label = match choice {
                Some(tone) => format!("Skin tone {tone}"),
                None => "Default skin tone".to_owned(),
            };
            if widgets::named(response, &label).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                actions.push(Action::SetSkinTone(*choice));
                view.picker_tones = false;
            }
        }
        return;
    }
    let add = Rect::from_min_size(pos2(rect.left() + PAD, y - 16.0), vec2(104.0, 32.0));
    let response = ui.interact(add, ui.scope_id().with("add-emoji"), Sense::click());
    ui.painter().rect(
        add,
        CornerRadius::same(6),
        if response.hovered() { theme::MESSAGE_HOVER } else { theme::POPUP_BG },
        Stroke::new(1.0, theme::BUTTON_BORDER),
        StrokeKind::Inside,
    );
    ui.painter()
        .text(add.center(), Align2::CENTER_CENTER, "Add Emoji", theme::bold(14.0), theme::TEXT_STRONG);
    if widgets::named(response, "Add Emoji")
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        actions.push(Action::OpenUrl(format!("https://{}.slack.com/customize/emoji", ws.team.domain)));
    }
    let label = ui
        .painter()
        .layout_no_wrap("Skin Tone".to_owned(), theme::bold(15.0), theme::TEXT_STRONG);
    let tones = Rect::from_min_max(pos2(rect.right() - PAD - label.size().x - 44.0, y - 16.0), pos2(rect.right() - PAD, y + 16.0));
    let response = ui.interact(tones, ui.scope_id().with("skin-tones"), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(tones, CornerRadius::same(6), theme::MESSAGE_HOVER);
    }
    if let Some(hand) = hand {
        Item::Standard(hand).paint(ui, pos2(tones.left() + 18.0, y), 22.0, tone);
    }
    ui.painter()
        .galley(pos2(tones.left() + 36.0, y - label.size().y / 2.0), label, theme::TEXT_STRONG);
    if widgets::named(response, "Skin Tone")
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        view.picker_tones = true;
    }
}
