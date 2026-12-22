//! Signing in through the browser, as Slack's desktop app does: the person
//! types their workspace, signs in on Slack's own page (Google, SSO, email
//! code…), and the browser hands the session back. A pasted `slack://`
//! link, or a token and cookie under "Advanced", work too.

use egui::{CornerRadius, Frame, Rect, Stroke, Ui, UiBuilder, vec2};

use super::widgets;
use crate::app::App;
use crate::theme;

pub fn show(app: &mut App, ui: &mut Ui) {
    let full = ui.max_rect();
    let can_cancel = !app.workspaces.is_empty();
    let ctx = ui.ctx().clone();
    let Some(login) = app.login.as_mut() else { return };

    enum Step {
        None,
        Browser,
        Link(String),
        Manual,
        Retry,
        Back,
        Cancel,
    }
    let mut step = Step::None;
    let busy = login.busy();

    let card = Rect::from_center_size(full.center(), vec2(520.0, (full.height() - 40.0).min(640.0)));
    ui.scope_builder(UiBuilder::new().max_rect(card), |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(8.0);
                ui.add(egui::Image::new(theme::Icon::Messages.uri()).tint(theme::TEXT_STRONG).fit_to_exact_size(vec2(40.0, 40.0)));
                ui.add_space(10.0);
                let title = if login.waiting.is_some() {
                    "Finish signing in in your browser"
                } else {
                    "Sign in to Slack"
                };
                ui.label(egui::RichText::new(title).font(theme::black(30.0)).color(theme::TEXT_STRONG));
            });
            ui.add_space(18.0);
            Frame::new()
                .fill(theme::MAIN_BG)
                .stroke(Stroke::new(1.0, theme::chrome().container_border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::same(24))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 10.0;
                    match login.waiting.clone() {
                        None => {
                            ui.label(
                                egui::RichText::new("Enter your workspace's Slack URL")
                                    .font(theme::bold(15.0))
                                    .color(theme::TEXT_STRONG),
                            );
                            let response = ui.add(
                                egui::TextEdit::singleline(&mut login.workspace)
                                    .hint_text("your-workspace.slack.com")
                                    .font(theme::regular(17.0))
                                    .desired_width(f32::INFINITY)
                                    .margin(vec2(12.0, 10.0)),
                            );
                            super::textmenu::field(&response);
                            if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                step = Step::Browser;
                            }
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                let ready = !login.workspace.trim().is_empty();
                                if widgets::primary_button(ui, "Continue in the browser", theme::SEND, ready && !busy)
                                    .clicked()
                                {
                                    step = Step::Browser;
                                }
                                if can_cancel && widgets::outline_button(ui, "Cancel").clicked() {
                                    step = Step::Cancel;
                                }
                            });
                            ui.label(
                                egui::RichText::new(
                                    "rlack opens Slack's sign-in page in your browser, so you can use Google, \
                                     SSO, an email code or a password — whatever your workspace allows.",
                                )
                                .font(theme::regular(13.0))
                                .color(theme::MUTED),
                            );
                        }
                        Some(host) => {
                            ui.label(
                                egui::RichText::new(format!(
                                    "We opened {host} in your browser. Sign in there; when the browser asks \
                                     to open the Slack app, allow it and you'll be signed in here."
                                ))
                                .font(theme::regular(15.0))
                                .color(theme::TEXT),
                            );
                            if !login.handled() {
                                ui.label(
                                    egui::RichText::new(
                                        "This system can't receive the link automatically: copy the \
                                         slack://… link the page tries to open and paste it below.",
                                    )
                                    .font(theme::regular(13.0))
                                    .color(theme::MENTION_SELF),
                                );
                            }
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(16.0).color(theme::MUTED));
                                ui.label(
                                    egui::RichText::new(if busy {
                                        "Signing you in…"
                                    } else {
                                        "Waiting for your browser…"
                                    })
                                    .font(theme::regular(14.0))
                                    .color(theme::MUTED),
                                );
                            });
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("Or paste the slack:// link")
                                    .font(theme::bold(13.0))
                                    .color(theme::TEXT),
                            );
                            ui.horizontal(|ui| {
                                let field = ui.add(
                                    egui::TextEdit::singleline(&mut login.link)
                                        .hint_text("slack://T…/magic-login/…")
                                        .font(theme::regular(14.0))
                                        .desired_width(ui.available_width() - 90.0)
                                        .margin(vec2(8.0, 6.0)),
                                );
                                super::textmenu::field(&field);
                                let ready = crate::protocol::is_login_link(&login.link);
                                let submit = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                if (widgets::primary_button(ui, "Sign in", theme::SEND, ready && !busy).clicked() || submit)
                                    && ready
                                {
                                    step = Step::Link(login.link.trim().to_owned());
                                }
                            });
                            ui.horizontal(|ui| {
                                if widgets::outline_button(ui, "Open the browser again").clicked() {
                                    step = Step::Retry;
                                }
                                if widgets::outline_button(ui, "Back").clicked() {
                                    step = Step::Back;
                                }
                            });
                        }
                    }
                    if let Some(error) = &login.error {
                        ui.label(egui::RichText::new(error).font(theme::regular(14.0)).color(theme::DANGER));
                    }

                    ui.add_space(6.0);
                    let (rule, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
                    ui.painter()
                        .hline(rule.x_range(), rule.center().y, Stroke::new(1.0, theme::DIVIDER));
                    let toggle = ui.add(
                        egui::Label::new(
                            egui::RichText::new(if login.advanced {
                                "▾ Advanced: sign in with a token"
                            } else {
                                "▸ Advanced: sign in with a token"
                            })
                            .font(theme::regular(13.0))
                            .color(theme::MUTED),
                        )
                        .sense(egui::Sense::click()),
                    );
                    if toggle.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        login.advanced = !login.advanced;
                    }
                    if login.advanced {
                        field(ui, "Workspace URL", "your-workspace.slack.com", &mut login.url, false);
                        field(ui, "Token", "xoxc-…", &mut login.token, true);
                        field(ui, "Cookie d", "xoxd-…", &mut login.cookie, true);
                        let ready = !login.url.trim().is_empty()
                            && !login.token.trim().is_empty()
                            && !login.cookie.trim().is_empty();
                        if widgets::primary_button(ui, "Sign in with token", theme::SEND, ready && !busy).clicked() {
                            step = Step::Manual;
                        }
                    }
                });
            ui.add_space(14.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    egui::RichText::new("Your session stays on this computer, in rlack's config folder.")
                        .font(theme::regular(12.0))
                        .color(theme::chrome().sidebar_text),
                );
            });
        });
    });

    match step {
        Step::None => {}
        Step::Browser | Step::Retry => app.start_browser_signin(),
        Step::Link(link) => app.submit_link(link, &ctx),
        Step::Manual => app.sign_in_manually(&ctx),
        Step::Back => app.cancel_browser_signin(),
        Step::Cancel => app.login = None,
    }
}

fn field(ui: &mut Ui, label: &str, hint: &str, value: &mut String, password: bool) {
    ui.label(egui::RichText::new(label).font(theme::bold(14.0)).color(theme::TEXT));
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(hint)
            .password(password)
            .font(theme::regular(14.0))
            .desired_width(f32::INFINITY)
            .margin(vec2(8.0, 6.0)),
    );
    super::textmenu::field(&response);
}
