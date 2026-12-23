//! What apps' buttons, menus and forms do: telling the app one was used,
//! showing the forms it opens for that, and sending them.
//!
//! Each use carries a token. A form comes over the socket with the token of
//! the use it answers, so every client knows whether it is its own.

use std::collections::{HashMap, HashSet, VecDeque};

use super::Workspace;
use crate::backend::{Command, FormFiles};
use crate::blockkit::{self, Answer, AppHome, Choice, Element, Interaction, Kind, Origin, View};
use crate::ui::controls;
use crate::ui::view::{Form, Tab};

/// How many uses' tokens are kept, as many as the web client does.
const TOKENS: usize = 10;

#[derive(Default)]
pub struct Apps {
    /// The elements used whose app hasn't answered, by
    /// [`blockkit::element_key`].
    pub acting: HashSet<String>,
    /// The options an app sent for the menu being searched.
    pub suggestions: Suggestions,
    tokens: VecDeque<String>,
    /// Forms on their way, by id.
    wanted: HashSet<String>,
}

#[derive(Default)]
pub struct Suggestions {
    /// The menu's [`blockkit::element_key`].
    pub key: String,
    pub query: String,
    pub loading: bool,
    pub options: Vec<Choice>,
}

impl Apps {
    /// A new token: the time, as the web client writes it, and never twice
    /// the same.
    pub(super) fn token(&mut self) -> String {
        let mut now = chrono::Utc::now().timestamp_millis();
        let write = |now: i64| format!("web-{now}");
        while self.tokens.contains(&write(now)) {
            now += 1;
        }
        self.tokens.push_front(write(now));
        self.tokens.truncate(TOKENS);
        write(now)
    }
}

impl Workspace {
    /// Someone used an element: what it does, once confirmed when its app
    /// wants that.
    pub fn interact(&mut self, interaction: Interaction, ctx: &egui::Context) {
        if interaction.element.confirm.is_some() {
            self.view.confirm_use = Some(interaction);
        } else {
            self.act(&interaction, ctx);
        }
    }

    pub fn act(&mut self, interaction: &Interaction, ctx: &egui::Context) {
        let key = interaction.key();
        if self.apps.acting.contains(&key) {
            return;
        }
        let link = match &interaction.element.kind {
            Kind::Workflow { url, .. } => Some(url),
            Kind::Button { url, .. } => url.as_ref(),
            _ => None,
        };
        if let Some(url) = link {
            if blockkit::is_workflow_link(url) {
                let message = match &interaction.origin {
                    Origin::Message { channel, ts, .. } => Some((channel.as_str(), ts.as_str())),
                    Origin::View { .. } => None,
                };
                self.start_workflow(url, key, message);
                return;
            }
            if let Err(error) = open::that_detached(url) {
                log::warn!("opening {url}: {error}");
            }
            // The older buttons with a link only open it.
            if interaction.element.is_legacy() {
                return;
            }
        }
        let token = self.apps.token();
        let is_custom = |name: &str| self.emoji.contains_key(name);
        let field = |element: &Element| controls::field(ctx, &interaction.origin, element);
        let values = blockkit::values(self.blocks_of(&interaction.origin), field, &is_custom);
        let request = interaction.request(&values, &token, &self.team.id, &is_custom);
        self.apps.acting.insert(key.clone());
        self.backend.send(Command::Act { key, request });
    }

    /// Starts the workflow behind a link, from a message if any.
    pub fn start_workflow(&mut self, url: &str, key: String, message: Option<(&str, &str)>) {
        let token = self.apps.token();
        self.apps.acting.insert(key.clone());
        self.backend.send(Command::StartWorkflow {
            key,
            url: url.to_owned(),
            request: blockkit::start_workflow(url, message, &token),
        });
    }

    /// The blocks around an element: its message's, attachment's or form's.
    fn blocks_of(&self, origin: &Origin) -> &[crate::richtext::Block] {
        match origin {
            Origin::Message { channel, ts, attachment, .. } => {
                let Some(message) = self.find_message(channel, ts) else { return &[] };
                match attachment {
                    Some((id, _)) => message.attachments.iter().find(|a| a.id == *id).map_or(&[], |a| a.body.as_slice()),
                    None => &message.blocks,
                }
            }
            Origin::View { id, .. } => {
                let forms = self.view.forms.iter().map(|form| &form.view);
                let homes = self.homes.values().filter_map(|home| home.view.as_ref());
                forms.chain(homes).find(|view| view.id == *id).map_or(&[], |view| view.blocks.as_slice())
            }
        }
    }

    /// Asks an app for its options for what is typed in a menu.
    pub fn suggest(&mut self, interaction: &Interaction) {
        let key = interaction.key();
        let query = interaction.field.text.as_str();
        let request = interaction.origin.suggestions(&interaction.element, query, &self.team.id);
        let suggestions = &mut self.apps.suggestions;
        if suggestions.key != key {
            suggestions.options.clear();
        }
        suggestions.key = key.clone();
        suggestions.query = query.to_owned();
        suggestions.loading = true;
        self.backend.send(Command::Suggest { key, query: query.to_owned(), request });
    }

    /// An app's options arrived; those for an earlier search don't count.
    pub(super) fn suggested(&mut self, key: &str, query: &str, options: Vec<Choice>) {
        let suggestions = &mut self.apps.suggestions;
        if suggestions.key == key && suggestions.query == query {
            suggestions.options = options;
            suggestions.loading = false;
        }
    }

    /// An app opened a form for the use with `token`: ours, or another
    /// client's.
    pub(super) fn form_opened(&mut self, id: String, token: &str, view: Option<View>, dialog: bool, ctx: &egui::Context) {
        if self.apps.tokens.iter().any(|ours| ours == token) {
            self.want_form(id, view, dialog, ctx);
        }
    }

    pub(super) fn form_updated(&mut self, id: String, view: Option<View>, ctx: &egui::Context) {
        let home = |home: &AppHome| home.view.as_ref().is_some_and(|view| view.id == id);
        if self.view.forms.iter().any(|form| form.view.id == id) {
            self.want_form(id, view, false, ctx);
        } else if let Some((channel, home)) = self.homes.iter_mut().find(|(_, shown)| home(shown)) {
            match view {
                Some(view) => home.view = Some(view),
                None => self.backend.send(Command::LoadHome(channel.clone())),
            }
        }
    }

    /// A DM opened: an app's is told, and what it offers fetched.
    pub(super) fn open_app(&mut self, channel: &str) {
        let app = self
            .conversation(channel)
            .and_then(|conversation| conversation.im_user())
            .and_then(|user| self.users.get(user))
            .is_some_and(|user| user.is_app());
        if app {
            self.backend.send(Command::LoadHome(channel.to_owned()));
            self.backend.send(Command::AppOpened { channel: channel.to_owned(), home: false });
        }
    }

    /// Shows an app's Home tab, which the app may bring up to date.
    pub fn show_home(&mut self, channel: &str) {
        self.view.tab = Some((channel.to_owned(), Tab::Home));
        self.backend.send(Command::AppOpened { channel: channel.to_owned(), home: true });
    }

    fn want_form(&mut self, id: String, view: Option<View>, dialog: bool, ctx: &egui::Context) {
        match view {
            Some(view) => self.show_form(view, ctx),
            None => {
                self.apps.wanted.insert(id.clone());
                self.backend.send(Command::LoadForm { id, dialog });
            }
        }
    }

    pub(super) fn form_loaded(&mut self, view: View, ctx: &egui::Context) {
        if self.apps.wanted.remove(&view.id) {
            self.show_form(view, ctx);
        }
    }

    /// Shows a form over those it was opened from, or changes it in place;
    /// what was filled in stays.
    fn show_form(&mut self, view: View, ctx: &egui::Context) {
        if let Some(current) = &self.current {
            for input in view.inputs().filter(|input| input.element.current_conversation) {
                let mut field = controls::field(ctx, &view.origin, &input.element);
                if field.picked.is_empty() {
                    field.picked.push(Choice::id(current));
                    controls::keep(ctx, &view.origin, &input.element, field);
                }
            }
        }
        if let Some(form) = self.view.forms.iter_mut().find(|form| form.view.id == view.id) {
            *form = Form::new(view);
            return;
        }
        let forms = std::mem::take(&mut self.view.forms);
        let (stacked, others): (Vec<Form>, Vec<Form>) = forms.into_iter().partition(|form| form.view.root == view.root);
        self.view.forms = stacked;
        for form in &others {
            self.forget(&form.view, ctx);
        }
        self.view.forms.push(Form::new(view));
    }

    /// Sends the form on top, or says what is missing in it.
    pub fn submit_form(&mut self, id: &str, ctx: &egui::Context) {
        let Some(index) = self.view.forms.iter().position(|form| form.view.id == id && !form.busy) else { return };
        let view = &self.view.forms[index].view;
        let staged = |element: &Element| self.staged.get(&blockkit::element_key(&view.origin, element));
        let errors: HashMap<String, String> = view
            .inputs()
            .filter_map(|input| {
                let element = &input.element;
                let field = controls::field(ctx, &view.origin, element);
                let error = element.check(&field, staged(element).map_or(0, Vec::len), input.optional)?;
                Some((element.block_id.clone(), error))
            })
            .collect();
        if !errors.is_empty() {
            let form = &mut self.view.forms[index];
            form.errors = errors;
            form.error = None;
            form.reveal = true;
            return;
        }
        let files = view
            .inputs()
            .filter_map(|input| {
                Some(FormFiles {
                    block_id: input.element.block_id.clone(),
                    action_id: input.element.action_id.clone(),
                    files: staged(&input.element)?.clone(),
                })
            })
            .filter(|field| !field.files.is_empty())
            .collect();
        let is_custom = |name: &str| self.emoji.contains_key(name);
        let answers = view.answers(|element| controls::field(ctx, &view.origin, element), &is_custom);
        let command = Command::SubmitForm {
            id: id.to_owned(),
            dialog: view.is_dialog(),
            answers,
            files,
            token: self.apps.token(),
        };
        self.backend.send(command);
        let form = &mut self.view.forms[index];
        form.busy = true;
        form.errors.clear();
        form.error = None;
    }

    pub(super) fn form_answered(&mut self, id: &str, answer: Answer, ctx: &egui::Context) {
        let Some(index) = self.view.forms.iter().position(|form| form.view.id == id) else { return };
        match answer {
            Answer::Close => self.drop_forms(index, ctx),
            Answer::Clear => self.drop_forms(0, ctx),
            Answer::Show { view, over } => {
                if over {
                    self.view.forms[index].busy = false;
                    self.show_form(*view, ctx);
                } else {
                    self.view.forms[index] = Form::new(*view);
                }
            }
            Answer::Refused { fields, error } => {
                let form = &mut self.view.forms[index];
                form.busy = false;
                form.reveal = true;
                form.errors = fields;
                form.error = error;
            }
        }
    }

    /// Closes the form on top without sending it, going back to the one
    /// under it; `all` closes every one.
    pub fn close_form(&mut self, all: bool, ctx: &egui::Context) {
        let Some(top) = self.view.forms.last().map(|form| form.view.clone()) else { return };
        let all = all || top.clear_on_close;
        if !top.is_dialog() || top.notify_cancel {
            let token = self.apps.token();
            self.backend.send(Command::CloseForm {
                root: all.then(|| top.root.clone()),
                dialog: top.is_dialog(),
                id: top.id,
                token,
            });
        }
        let from = if all { 0 } else { self.view.forms.len() - 1 };
        self.drop_forms(from, ctx);
    }

    fn drop_forms(&mut self, from: usize, ctx: &egui::Context) {
        for form in self.view.forms.split_off(from) {
            self.forget(&form.view, ctx);
        }
    }

    /// Lets go of what was filled in a form that closed.
    fn forget(&mut self, view: &View, ctx: &egui::Context) {
        for element in blockkit::elements(&view.blocks) {
            controls::forget(ctx, &view.origin, element);
            for file in self.staged.remove(&blockkit::element_key(&view.origin, element)).unwrap_or_default() {
                if file.image.is_some() {
                    ctx.forget_image(&file.preview_uri());
                }
            }
        }
    }
}
