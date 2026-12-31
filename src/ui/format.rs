//! Slack's message formatting in the message boxes: the formatting bar, its
//! shortcuts, the link dialog, and how the text is drawn.

use std::ops::Range;

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, CornerRadius, CursorIcon, Event, Id, Key, Layout, Modifiers, Sense, Stroke, Ui, Vec2, vec2};

use super::{textbox, widgets};
use crate::richtext::doc::{Doc, Look};
use crate::richtext::{Inline, Mark};
use crate::theme::{self, Icon};

/// The bar's buttons in Slack's order: mark, icon, name, shortcut, and
/// whether a separator follows.
const BUTTONS: [(Mark, Icon, &str, &str, bool); 9] = [
    (Mark::Bold, Icon::Bold, "Bold", "Ctrl+B", false),
    (Mark::Italic, Icon::Italic, "Italic", "Ctrl+I", false),
    (Mark::Strike, Icon::Strike, "Strikethrough", "Ctrl+Shift+X", true),
    (Mark::Link, Icon::Link, "Link", "Ctrl+Shift+U", true),
    (Mark::Ordered, Icon::OrderedList, "Ordered list", "Ctrl+Shift+7", false),
    (Mark::Bullet, Icon::BulletedList, "Bulleted list", "Ctrl+Shift+8", true),
    (Mark::Quote, Icon::Quote, "Blockquote", "Ctrl+Shift+9", true),
    (Mark::Code, Icon::Code, "Code", "Ctrl+Shift+C", false),
    (Mark::CodeBlock, Icon::CodeBlock, "Code block", "Ctrl+Alt+Shift+C", false),
];

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::COMMAND };
const CTRL_ALT_SHIFT: Modifiers = Modifiers { shift: true, alt: true, ..Modifiers::COMMAND };

/// Slack's shortcuts. Digits match the physical key, so Ctrl+Shift+7 is
/// the same key on any layout.
const SHORTCUTS: [(Mark, Modifiers, Key); 9] = [
    (Mark::Bold, CTRL, Key::B),
    (Mark::Italic, CTRL, Key::I),
    (Mark::Strike, CTRL_SHIFT, Key::X),
    (Mark::Link, CTRL_SHIFT, Key::U),
    (Mark::Ordered, CTRL_SHIFT, Key::Num7),
    (Mark::Bullet, CTRL_SHIFT, Key::Num8),
    (Mark::Quote, CTRL_SHIFT, Key::Num9),
    (Mark::Code, CTRL_SHIFT, Key::C),
    (Mark::CodeBlock, CTRL_ALT_SHIFT, Key::C),
];

/// The formatting shortcut pressed this frame, if any. Call it before the
/// text box is shown, while it has the focus: the key is consumed.
pub fn shortcut(ui: &Ui) -> Option<Mark> {
    ui.input_mut(|input| {
        let mut found = None;
        input.events.retain(|event| {
            let Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if found.is_some() {
                return true;
            }
            found = SHORTCUTS
                .iter()
                .find(|(_, wanted, wanted_key)| {
                    modifiers.matches_exact(*wanted) && (key == wanted_key || *physical_key == Some(*wanted_key))
                })
                .map(|(mark, ..)| *mark);
            found.is_none()
        });
        found
    })
}

/// Slack's formatting bar, over the text. `active` lights up the marks
/// the cursor is in; returns the one clicked.
pub fn bar(ui: &mut Ui, active: &[Mark]) -> Option<Mark> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (mark, icon, label, keys, separator) in BUTTONS {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
            let on = active.contains(&mark);
            if on {
                ui.painter().rect_filled(rect, CornerRadius::same(6), Color32::from_white_alpha(24));
            }
            widgets::paint_icon_button(ui, rect, &response, icon, 16.0, if on { theme::TEXT_STRONG } else { theme::MUTED });
            if widgets::named(response, label)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{label}   {keys}"))
                .clicked()
            {
                clicked = Some(mark);
            }
            if separator {
                let (sep, _) = ui.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
                ui.painter().vline(sep.center().x, sep.y_range(), Stroke::new(1.0, theme::BORDER_SOFT));
            }
        }
    });
    clicked
}

/// Whether the link dialog of text box `id` is open (it has the focus).
pub fn linking(ctx: &egui::Context, id: Id) -> bool {
    ctx.data(|data| data.get_temp::<LinkDraft>(link_id(id)).is_some())
}

// ---------------------------------------------------------------------------
// The link dialog

#[derive(Clone)]
struct LinkDraft {
    text: String,
    url: String,
    /// What the link replaces: the selection, or the link being edited.
    range: Range<usize>,
    editing: bool,
    /// Closed, and the keyboard yet to go back to the message box: egui
    /// keeps it from what was under a dialog for one frame more.
    closed: bool,
}

fn link_id(id: Id) -> Id {
    id.with("link")
}

pub fn open_link(ctx: &egui::Context, id: Id, text: &str) {
    let draft = textbox::read(ctx, id, text, |doc, selection| match doc.link_at(&selection) {
        Some((range, url)) => {
            // A bare address has no text of its own.
            let label = doc.slice_str(range.clone());
            let text = if label == url { String::new() } else { label.to_owned() };
            LinkDraft { text, url, range, editing: true, closed: false }
        }
        None => LinkDraft {
            text: doc.slice_str(selection.clone()).to_owned(),
            url: String::new(),
            range: selection,
            editing: false,
            closed: false,
        },
    });
    ctx.data_mut(|data| data.insert_temp(link_id(id), draft));
}

/// Slack's "Add link" dialog: the text and the address, in place of the
/// selection. True when it changed `text`.
pub fn link_dialog(ctx: &egui::Context, id: Id, text: &mut String) -> bool {
    let key = link_id(id);
    let Some(mut draft) = ctx.data(|data| data.get_temp::<LinkDraft>(key)) else {
        return false;
    };
    if draft.closed {
        ctx.data_mut(|data| data.remove::<LinkDraft>(key));
        ctx.memory_mut(|memory| memory.request_focus(id));
        return false;
    }
    let mut close = false;
    let mut save = false;
    let modal = egui::Modal::new(key).frame(widgets::dialog_frame()).show(ctx, |ui| {
        ui.set_width(440.0);
        close |= widgets::dialog_title(ui, if draft.editing { "Edit link" } else { "Add link" }, |_| {});
        ui.add_space(18.0);
        let field = |ui: &mut Ui, label: &str, value: &mut String, salt: &str| {
            widgets::field_label(ui, label);
            let response = ui.add(
                egui::TextEdit::singleline(value)
                    .id(key.with(salt))
                    .font(theme::regular(15.0))
                    .text_color(theme::TEXT_STRONG)
                    .desired_width(f32::INFINITY)
                    .margin(vec2(10.0, 9.0)),
            );
            super::textmenu::field(&response);
            ui.add_space(14.0);
            response
        };
        let label = field(ui, "Text", &mut draft.text, "text");
        let url = field(ui, "Link", &mut draft.url, "url");
        // Before a field takes the focus back.
        let entered = (label.lost_focus() || url.lost_focus()) && ui.input(|input| input.key_pressed(Key::Enter));
        if ui.memory(|memory| memory.focused().is_none()) {
            if draft.text.is_empty() { label.request_focus() } else { url.request_focus() }
        }
        let ready = !draft.url.trim().is_empty();
        ui.add_space(6.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            save = widgets::primary_button(ui, "Save", theme::SEND, ready).clicked() || (ready && entered);
            close |= widgets::outline_button(ui, "Cancel").clicked();
        });
    });
    if save {
        let url = draft.url.trim();
        let url = if url.contains("://") || url.starts_with("mailto:") {
            url.to_owned()
        } else {
            format!("https://{url}")
        };
        textbox::edit(ctx, id, text, |doc, _| {
            let range = draft.range.start.min(doc.len())..draft.range.end.min(doc.len());
            let end = doc.set_link(range, draft.text.trim(), &url);
            end..end
        });
    }
    draft.closed = save || close || modal.should_close();
    if draft.closed {
        ctx.request_repaint();
    }
    ctx.data_mut(|data| data.insert_temp(key, draft));
    save
}

// ---------------------------------------------------------------------------
// Drawing

/// The document as it is drawn: a character for each of its own, so that
/// positions match. Lists get their bullets; the `>` of a quote takes no
/// room, for the bar beside the text. `picked` are the `(label, id)` it may
/// mention, and `mine` the ids of those that are you.
pub fn styled(doc: &Doc, picked: &[(String, String)], mine: &[String]) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut chars = doc.text().chars().zip(doc.looks());
    for line in doc.lines() {
        let addresses = doc.addresses(&line);
        let mentions = doc.mentions(&line, picked);
        let mut run = String::new();
        let mut format = None;
        // With its break.
        for (at, (c, &look)) in (line.chars.start..=line.chars.end).zip(chars.by_ref()) {
            let mark = line.mark.filter(|_| at < line.body);
            let next = match mark {
                Some(mark) if mark.mark == Mark::Quote => TextFormat {
                    line_height: Some(18.0),
                    ..TextFormat::simple(theme::regular(0.5), Color32::TRANSPARENT)
                },
                Some(_) => TextFormat::simple(theme::regular(SIZE), theme::MUTED),
                None => {
                    let plain = self::look(look, line.code, addresses.iter().any(|address| address.contains(&at)));
                    match mentions.iter().find(|(range, _)| range.contains(&at)) {
                        Some((_, mention)) => mentioned(plain, mention, mine),
                        None => plain,
                    }
                }
            };
            if format.as_ref() != Some(&next)
                && let Some(done) = format.replace(next)
            {
                job.append(&std::mem::take(&mut run), 0.0, done);
            }
            run.push(match mark {
                Some(mark) if mark.mark == Mark::Bullet && !c.is_whitespace() => {
                    if mark.depth == 0 { '•' } else { '◦' }
                }
                _ => c,
            });
        }
        if let Some(format) = format {
            job.append(&run, 0.0, format);
        }
    }
    if job.is_empty() {
        return LayoutJob::single_section(String::new(), look(Look::default(), false, false));
    }
    job
}

const SIZE: f32 = 15.0;

/// A mention, colored as in a message.
fn mentioned(plain: TextFormat, mention: &Inline, mine: &[String]) -> TextFormat {
    let (color, background) = if mention.mentioned().is_none_or(|id| mine.iter().any(|me| me == id)) {
        (theme::MENTION_SELF, theme::COMPOSER_MENTION_SELF_BG)
    } else {
        (theme::LINK, theme::COMPOSER_MENTION_BG)
    };
    let strikethrough = Stroke { color, ..plain.strikethrough };
    TextFormat { color, background, strikethrough, ..plain }
}

/// How a character looks; `block` in a block of code, `address` in one
/// written as it is.
fn look(look: Look, block: bool, address: bool) -> TextFormat {
    let size = SIZE;
    let crate::richtext::Style { bold, italic, strike, code, .. } = look.style;
    let link = address || look.is_link();
    let font_id = match (code || block, bold, italic) {
        (true, ..) => theme::mono(14.0),
        (false, true, true) => theme::bold_italic(size),
        (false, true, false) => theme::bold(size),
        (false, false, true) => theme::italic(size),
        (false, false, false) => theme::regular(size),
    };
    let color = if code {
        theme::CODE
    } else if link {
        theme::LINK
    } else {
        theme::TEXT
    };
    TextFormat {
        font_id,
        color,
        background: if code { theme::CODE_BG } else { Color32::TRANSPARENT },
        background_corner_radius: CornerRadius::same(3),
        line_height: block.then_some(22.0),
        strikethrough: if strike { Stroke::new(1.0, color) } else { Stroke::NONE },
        valign: Align::Center,
        ..Default::default()
    }
}
