//! Block Kit's interactive side: the buttons, menus, pickers and inputs apps
//! put in messages and forms, what is picked or typed in them, and the
//! requests the web client makes when they are used. The older attachment
//! buttons and dialogs are read into the same elements.

use std::collections::HashMap;

use chrono::{Local, NaiveDate, NaiveTime, TimeZone};
use serde_json::{Map, Value, json};

use crate::richtext::{self, Block, IsCustom};

/// Slack's longest action value for a text field without a limit.
const LONGEST: usize = 3000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonStyle {
    #[default]
    Default,
    Primary,
    Danger,
}

impl ButtonStyle {
    fn from_json(value: &Value) -> Self {
        match value.as_str() {
            Some("primary") => Self::Primary,
            Some("danger") => Self::Danger,
            _ => Self::Default,
        }
    }
}

/// One option of a menu, or the person, channel or time picked in one.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    pub description: String,
    /// The title of its option group.
    pub group: String,
    pub value: String,
    /// The option as the app wrote it, sent back when picked.
    raw: Value,
}

impl Choice {
    /// A person, a conversation or a time: just an id, with no option of
    /// the app's behind it.
    pub fn id(id: &str) -> Self {
        Self::named(id, id.to_owned())
    }

    pub fn named(id: &str, label: String) -> Self {
        Self {
            label,
            description: String::new(),
            group: String::new(),
            value: id.to_owned(),
            raw: Value::Null,
        }
    }

    fn from_json(value: &Value, group: &str) -> Option<Self> {
        let text = |value: &Value| {
            let text = value["text"].as_str().or_else(|| value.as_str())?;
            Some(richtext::decode_entities(text))
        };
        Some(Self {
            // Dialogs call it `label`, attachments write the text bare.
            label: text(&value["text"]).or_else(|| text(&value["label"]))?,
            description: text(&value["description"]).unwrap_or_default(),
            group: group.to_owned(),
            value: value["value"].as_str().unwrap_or_default().to_owned(),
            raw: value.clone(),
        })
    }
}

/// The options of an element or of a suggestions answer, groups flattened.
pub fn choices(value: &Value) -> Vec<Choice> {
    let list = |value: &Value, group: &str| -> Vec<Choice> {
        value.as_array().into_iter().flatten().filter_map(|option| Choice::from_json(option, group)).collect()
    };
    let mut out = list(&value["options"], "");
    for group in value["option_groups"].as_array().into_iter().flatten() {
        let label = &group["label"];
        let label = label["text"].as_str().or_else(|| label.as_str()).or_else(|| group["text"].as_str());
        out.extend(list(&group["options"], label.unwrap_or_default()));
    }
    out
}

/// Which conversations a conversation menu lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Among {
    pub public: bool,
    pub private: bool,
    pub im: bool,
    pub mpim: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Line,
    Paragraph,
    Number { decimal: bool },
    Email,
    Url,
    /// Text with formatting, sent as `rich_text`.
    Rich,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Button { style: ButtonStyle, url: Option<String> },
    /// Starts a workflow by its link.
    Workflow { style: ButtonStyle, url: String },
    /// The "⋯" menu.
    Overflow,
    Select,
    /// Options asked of the app for what is typed, from this many letters.
    External { least: usize },
    People,
    Conversations(Among),
    Radio,
    Checkboxes,
    Date,
    Time,
    DateTime,
    Text(TextKind),
    Files,
}

/// What an app asks before an action goes through.
#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub title: String,
    pub text: Vec<Block>,
    pub yes: String,
    pub no: String,
    pub danger: bool,
}

impl Confirm {
    fn from_json(value: &Value) -> Option<Self> {
        value.as_object()?;
        let text = |key: &str, or: &str| {
            let text = value[key]["text"].as_str().or_else(|| value[key].as_str());
            text.map_or_else(|| or.to_owned(), richtext::decode_entities)
        };
        let body = value["text"]["text"].as_str().or_else(|| value["text"].as_str()).unwrap_or_default();
        Some(Self {
            title: text("title", "Are you sure?"),
            text: richtext::from_mrkdwn(body),
            // Attachments' buttons name them `ok_text` and `dismiss_text`.
            yes: text(if value["ok_text"].is_string() { "ok_text" } else { "confirm" }, "OK"),
            no: text(if value["dismiss_text"].is_string() { "dismiss_text" } else { "deny" }, "Cancel"),
            danger: value["style"] == "danger",
        })
    }
}

/// What is picked or typed in an element so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub text: String,
    pub picked: Vec<Choice>,
    pub date: Option<NaiveDate>,
    pub time: Option<NaiveTime>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    /// Slack's type for it, as answers repeat it.
    tag: String,
    pub block_id: String,
    pub action_id: String,
    pub kind: Kind,
    /// A button's label.
    pub label: String,
    pub placeholder: String,
    pub options: Vec<Choice>,
    /// More than one can be picked.
    pub multi: bool,
    pub initial: Field,
    pub confirm: Option<Confirm>,
    /// Using it tells the app at once, not with the form.
    pub dispatch: bool,
    /// Typing alone tells the app, not only Enter.
    pub dispatch_typing: bool,
    /// The fewest and most characters, options or files.
    least: Option<usize>,
    most: Option<usize>,
    range: (Option<f64>, Option<f64>),
    /// Starts on the conversation on screen when the form opens.
    pub current_conversation: bool,
    /// A button, or a menu of the older attachments: its own JSON fields.
    own: Map<String, Value>,
    /// Of an attachment's `actions`, or of a dialog.
    legacy: bool,
}

fn button_field(key: &str) -> bool {
    matches!(key, "type" | "action_id" | "text" | "value" | "style" | "id" | "name")
}

impl Element {
    /// A date and a time of rlack's own, called `name`.
    pub fn date_time(name: &str) -> Self {
        Self { action_id: name.to_owned(), ..Self::new("datetimepicker", Kind::DateTime) }
    }

    fn new(tag: &str, kind: Kind) -> Self {
        Self {
            tag: tag.to_owned(),
            block_id: String::new(),
            action_id: String::new(),
            kind,
            label: String::new(),
            placeholder: String::new(),
            options: Vec::new(),
            multi: false,
            initial: Field::default(),
            confirm: None,
            dispatch: true,
            dispatch_typing: false,
            least: None,
            most: None,
            range: (None, None),
            current_conversation: false,
            own: Map::new(),
            legacy: false,
        }
    }

    /// An element of a block; `None` for the kinds rlack doesn't draw.
    pub fn from_json(value: &Value, block_id: &str) -> Option<Self> {
        let tag = value["type"].as_str()?;
        let multi = tag.starts_with("multi_") || tag == "checkboxes";
        let style = ButtonStyle::from_json(&value["style"]);
        let kind = match tag.trim_start_matches("multi_") {
            "button" => Kind::Button { style, url: value["url"].as_str().map(str::to_owned) },
            "workflow_button" => Kind::Workflow {
                style,
                url: value["workflow"]["trigger"]["url"].as_str()?.to_owned(),
            },
            "overflow" => Kind::Overflow,
            "static_select" => Kind::Select,
            "external_select" => Kind::External {
                least: value["min_query_length"].as_u64().map_or(3, |least| least as usize),
            },
            "users_select" => Kind::People,
            "conversations_select" => {
                let include = value["filter"]["include"].as_array();
                let kept = |name: &str| include.is_none_or(|include| include.iter().any(|kind| kind == name));
                Kind::Conversations(Among {
                    public: kept("public"),
                    private: kept("private"),
                    im: kept("im"),
                    mpim: kept("mpim"),
                })
            }
            "channels_select" => {
                Kind::Conversations(Among { public: true, private: false, im: false, mpim: false })
            }
            "radio_buttons" => Kind::Radio,
            "checkboxes" => Kind::Checkboxes,
            "datepicker" => Kind::Date,
            "timepicker" => Kind::Time,
            "datetimepicker" => Kind::DateTime,
            "plain_text_input" if value["multiline"] == true => Kind::Text(TextKind::Paragraph),
            "plain_text_input" => Kind::Text(TextKind::Line),
            "number_input" => Kind::Text(TextKind::Number { decimal: value["is_decimal_allowed"] == true }),
            "email_text_input" => Kind::Text(TextKind::Email),
            "url_text_input" => Kind::Text(TextKind::Url),
            "rich_text_input" => Kind::Text(TextKind::Rich),
            "file_input" => Kind::Files,
            _ => return None,
        };
        let number = |key: &str| value[key].as_str().and_then(|text| text.parse().ok()).or_else(|| value[key].as_f64());
        let count = |key: &str| value[key].as_u64().map(|count| count as usize);
        let triggers = value["dispatch_action_config"]["trigger_actions_on"].as_array();
        let mut element = Self {
            block_id: block_id.to_owned(),
            action_id: value["action_id"].as_str().unwrap_or_default().to_owned(),
            label: value["text"]["text"].as_str().map(richtext::decode_entities).unwrap_or_default(),
            placeholder: value["placeholder"]["text"].as_str().map(richtext::decode_entities).unwrap_or_default(),
            options: choices(value),
            multi,
            initial: Field::from_json(value),
            confirm: Confirm::from_json(&value["confirm"]),
            dispatch_typing: triggers.is_some_and(|on| on.iter().any(|on| on == "on_character_entered")),
            least: count("min_length"),
            most: count("max_length").or_else(|| count("max_selected_items")).or_else(|| count("max_files")),
            range: (number("min_value"), number("max_value")),
            current_conversation: value["default_to_current_conversation"] == true,
            ..Self::new(tag, kind)
        };
        if let Some(fields) = value.as_object() {
            match element.kind {
                Kind::Button { .. } | Kind::Workflow { .. } => {
                    element.own = fields.iter().filter(|(key, _)| button_field(key)).map(copied).collect();
                }
                // What the web client says along with the choice.
                _ => {
                    let said = |key: &str| matches!(key, "response_url_enabled" | "timezone");
                    element.own = fields.iter().filter(|(key, _)| said(key)).map(copied).collect();
                }
            }
        }
        Some(element)
    }

    /// A button or menu of an attachment's `actions`.
    pub fn from_attachment(value: &Value) -> Option<Self> {
        let kind = match value["type"].as_str()? {
            "button" => Kind::Button {
                style: ButtonStyle::from_json(&value["style"]),
                url: value["url"].as_str().map(str::to_owned),
            },
            "select" => legacy_menu(value),
            _ => return None,
        };
        let label = richtext::decode_entities(value["text"].as_str().unwrap_or_default());
        Some(Self {
            action_id: value["id"].as_str().unwrap_or_default().to_owned(),
            options: choices(value),
            initial: Field {
                picked: choices(&json!({"options": value["selected_options"]})),
                ..Field::default()
            },
            confirm: Confirm::from_json(&value["confirm"]),
            own: value.as_object()?.iter().filter(|(key, _)| button_field(key)).map(copied).collect(),
            legacy: true,
            placeholder: label.clone(),
            label,
            ..Self::new(value["type"].as_str()?, kind)
        })
    }

    /// A field of a dialog (`dialog.open`), as a form's input.
    fn from_dialog(value: &Value) -> Option<Self> {
        let kind = match (value["type"].as_str()?, value["subtype"].as_str()) {
            ("select", _) => legacy_menu(value),
            ("textarea", _) => Kind::Text(TextKind::Paragraph),
            ("text", Some("email")) => Kind::Text(TextKind::Email),
            ("text", Some("url")) => Kind::Text(TextKind::Url),
            ("text", Some("number")) => Kind::Text(TextKind::Number { decimal: true }),
            ("text", _) => Kind::Text(TextKind::Line),
            _ => return None,
        };
        let name = value["name"].as_str()?;
        let given = value["value"].as_str().unwrap_or_default();
        let options = choices(value);
        let mut initial = Field::default();
        match &kind {
            Kind::Text(_) => given.clone_into(&mut initial.text),
            Kind::Select => initial.picked.extend(options.iter().find(|option| option.value == given).cloned()),
            _ if !given.is_empty() => initial.picked.push(Choice::id(given)),
            _ => initial.picked = choices(&json!({"options": value["selected_options"]})),
        }
        Some(Self {
            block_id: name.to_owned(),
            action_id: name.to_owned(),
            placeholder: value["placeholder"].as_str().unwrap_or_default().to_owned(),
            options,
            initial,
            dispatch: false,
            least: value["min_length"].as_u64().map(|least| least as usize),
            most: value["max_length"].as_u64().map(|most| most as usize),
            legacy: true,
            ..Self::new(value["type"].as_str()?, kind)
        })
    }

    /// A menu of `options` in its place, for picking part of its value.
    pub fn listing(&self, options: Vec<Choice>) -> Self {
        Self { kind: Kind::Select, options, ..self.clone() }
    }

    /// Of an attachment's `actions`, or of a dialog.
    pub fn is_legacy(&self) -> bool {
        self.legacy
    }

    /// Whether answers hold its value: buttons and "⋯" menus only act.
    pub fn holds_value(&self) -> bool {
        !matches!(self.kind, Kind::Button { .. } | Kind::Workflow { .. } | Kind::Overflow)
    }

    /// Its value as `view.state` and actions write it. Files are filled in
    /// once uploaded.
    pub fn value(&self, field: &Field, is_custom: IsCustom<'_>) -> Value {
        let text = || match field.text.trim() {
            "" => Value::Null,
            _ => Value::from(field.text.as_str()),
        };
        let option = || field.picked.first().map_or(Value::Null, |choice| choice.raw.clone());
        let options = || field.picked.iter().map(|choice| choice.raw.clone()).collect::<Value>();
        let id = || field.picked.first().map_or(Value::Null, |choice| choice.value.clone().into());
        let ids = || field.picked.iter().map(|choice| choice.value.clone()).collect::<Value>();
        let channels = self.tag.ends_with("channels_select");
        let (key, value) = match (&self.kind, self.multi) {
            (Kind::Button { .. } | Kind::Workflow { .. }, _) => return Value::Object(self.own.clone()),
            (Kind::Text(TextKind::Rich), _) => (
                "rich_text_value",
                match field.text.trim() {
                    "" => Value::Null,
                    text => richtext::to_blocks(text, &[], is_custom)[0].take(),
                },
            ),
            (Kind::Text(_), _) => ("value", text()),
            (Kind::Overflow | Kind::Select | Kind::External { .. } | Kind::Radio, false) => ("selected_option", option()),
            (Kind::Overflow | Kind::Select | Kind::External { .. } | Kind::Radio | Kind::Checkboxes, _) => {
                ("selected_options", options())
            }
            (Kind::People, false) => ("selected_user", id()),
            (Kind::People, true) => ("selected_users", ids()),
            (Kind::Conversations(_), false) if channels => ("selected_channel", id()),
            (Kind::Conversations(_), true) if channels => ("selected_channels", ids()),
            (Kind::Conversations(_), false) => ("selected_conversation", id()),
            (Kind::Conversations(_), true) => ("selected_conversations", ids()),
            (Kind::Date, _) => ("selected_date", field.date.map(|date| date.to_string()).into()),
            (Kind::Time, _) => ("selected_time", field.time.map(|time| time.format("%H:%M").to_string()).into()),
            (Kind::DateTime, _) => ("selected_date_time", field.moment().into()),
            (Kind::Files, _) => ("files", json!([])),
        };
        let mut out = self.own.clone();
        out.insert("type".to_owned(), self.tag.clone().into());
        out.insert(key.to_owned(), value);
        Value::Object(out)
    }

    /// The action sent when it is used.
    fn action(&self, field: &Field, is_custom: IsCustom<'_>) -> Value {
        if self.legacy {
            let mut action = self.own.clone();
            if !matches!(self.kind, Kind::Button { .. }) {
                action.remove("text");
                let picked: Value = field.picked.iter().map(|choice| json!({"value": choice.value})).collect();
                action.insert("selected_options".to_owned(), picked);
            }
            return Value::Object(action);
        }
        let mut action = self.value(field, is_custom);
        action["action_id"] = self.action_id.as_str().into();
        action["block_id"] = self.block_id.as_str().into();
        action
    }

    /// Why the form can't go with this field yet, as Slack says it.
    pub fn check(&self, field: &Field, files: usize, optional: bool) -> Option<String> {
        let empty = match &self.kind {
            Kind::Text(_) => field.text.trim().is_empty(),
            Kind::Date => field.date.is_none(),
            Kind::Time => field.time.is_none(),
            Kind::DateTime if field.date.is_some() != field.time.is_some() => {
                return Some("Pick both a date and a time.".to_owned());
            }
            Kind::DateTime => field.date.is_none(),
            Kind::Files => files == 0,
            _ => field.picked.is_empty(),
        };
        if empty {
            return (!optional).then(|| "Please complete this required field.".to_owned());
        }
        let count = |count: usize, of: &str| format!("{count} {of}{}", if count == 1 { "" } else { "s" });
        match &self.kind {
            Kind::Text(kind) => {
                let text = field.text.trim();
                match kind {
                    TextKind::Number { decimal } => {
                        let Some(number) = text.parse::<f64>().ok().filter(|number| number.is_finite()) else {
                            return Some("Enter a number.".to_owned());
                        };
                        if !decimal && number.fract() != 0.0 {
                            return Some("Enter a whole number.".to_owned());
                        }
                        return match self.range {
                            (Some(least), _) if number < least => Some(format!("Enter {least} or more.")),
                            (_, Some(most)) if number > most => Some(format!("Enter {most} or less.")),
                            _ => None,
                        };
                    }
                    TextKind::Email if !is_email(text) => return Some("Enter a valid email address.".to_owned()),
                    TextKind::Url if !(text.starts_with("https://") || text.starts_with("http://")) => {
                        return Some("Enter a valid URL.".to_owned());
                    }
                    _ => {}
                }
                let length = field.text.chars().count();
                let most = self.most.unwrap_or(LONGEST);
                if let Some(least) = self.least.filter(|least| length < *least) {
                    Some(format!("You must enter at least {}.", count(least, "character")))
                } else if length > most && *kind != TextKind::Rich {
                    Some(format!("You can't enter more than {}.", count(most, "character")))
                } else {
                    None
                }
            }
            Kind::Files => self.most.filter(|most| files > *most).map(|most| format!("You can add up to {}.", count(most, "file"))),
            _ if self.multi => self
                .most
                .filter(|most| field.picked.len() > *most)
                .map(|most| format!("You can pick up to {}.", count(most, "option"))),
            _ => None,
        }
    }
}

fn copied((key, value): (&String, &Value)) -> (String, Value) {
    (key.clone(), value.clone())
}

fn is_email(text: &str) -> bool {
    text.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty() && host.contains('.') && !host.starts_with('.') && !host.ends_with('.')
    }) && !text.contains(char::is_whitespace)
}

/// The menu of an attachment or a dialog, by where its options come from.
fn legacy_menu(value: &Value) -> Kind {
    match value["data_source"].as_str() {
        Some("users") => Kind::People,
        Some("channels") => Kind::Conversations(Among { public: true, private: false, im: false, mpim: false }),
        Some("conversations") => Kind::Conversations(Among { public: true, private: true, im: true, mpim: true }),
        Some("external") => Kind::External {
            least: value["min_query_length"].as_u64().map_or(1, |least| least as usize),
        },
        _ => Kind::Select,
    }
}

impl Field {
    /// An element's `initial_…` values.
    fn from_json(value: &Value) -> Self {
        let mut field = Self::default();
        if let Some(text) = value["initial_value"].as_str() {
            text.clone_into(&mut field.text);
        } else if value["initial_value"]["type"] == "rich_text" {
            let blocks = richtext::from_blocks(std::slice::from_ref(&value["initial_value"]));
            field.text = richtext::composer_text(&blocks, &|_| String::new());
        }
        let options = value["initial_options"].as_array().into_iter().flatten();
        field.picked = options.chain(Some(&value["initial_option"])).filter_map(|o| Choice::from_json(o, "")).collect();
        for key in ["user", "conversation", "channel"] {
            let one = value[format!("initial_{key}")].as_str();
            let many = value[format!("initial_{key}s")].as_array().into_iter().flatten().filter_map(Value::as_str);
            field.picked.extend(one.into_iter().chain(many).map(Choice::id));
        }
        field.date = value["initial_date"].as_str().and_then(|date| date.parse().ok());
        field.time = value["initial_time"].as_str().and_then(|time| NaiveTime::parse_from_str(time, "%H:%M").ok());
        if let Some(moment) = value["initial_date_time"].as_i64().and_then(|at| Local.timestamp_opt(at, 0).single()) {
            field = Self::at(moment);
        }
        field
    }

    /// The date and time of `moment`.
    pub fn at(moment: chrono::DateTime<Local>) -> Self {
        Self { date: Some(moment.date_naive()), time: Some(moment.time()), ..Self::default() }
    }

    /// The date and time together, in Unix seconds.
    pub fn moment(&self) -> Option<i64> {
        Some(self.date?.and_time(self.time?).and_local_timezone(Local).earliest()?.timestamp())
    }
}

/// A labelled field of a form (an `input` block).
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub label: String,
    pub hint: String,
    pub optional: bool,
    pub element: Element,
}

impl Input {
    pub fn from_json(block: &Value) -> Option<Self> {
        let text = |key: &str| block[key]["text"].as_str().map(richtext::decode_entities).unwrap_or_default();
        let mut element = Element::from_json(&block["element"], block["block_id"].as_str().unwrap_or_default())?;
        element.dispatch = block["dispatch_action"] == true;
        Some(Self {
            label: text("label"),
            hint: text("hint"),
            optional: block["optional"] == true,
            element,
        })
    }
}

/// The app behind a message or a form, as its requests name it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Service {
    pub bot: String,
    /// The workspace the app is from, when Slack says.
    pub team: Option<String>,
    pub app: String,
    pub bot_user: String,
}

/// Where an element is.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    Message {
        channel: String,
        ts: String,
        /// Of a message only you see, when in a thread.
        thread_ts: Option<String>,
        ephemeral: bool,
        /// The attachment it is in: its id and `callback_id`.
        attachment: Option<(String, String)>,
        /// The workflow step that wrote the message.
        function: Option<String>,
        service: Service,
    },
    View { id: String, dialog: bool, service: Service },
}

/// A request to Slack: its method and parameters.
pub type Request = (&'static str, Vec<(&'static str, String)>);

impl Origin {
    /// Tells its fields from any other's.
    pub fn key(&self) -> String {
        match self {
            Origin::Message { channel, ts, attachment: Some((id, _)), .. } => format!("{channel}/{ts}/{id}"),
            Origin::Message { channel, ts, .. } => format!("{channel}/{ts}"),
            Origin::View { id, .. } => id.clone(),
        }
    }

    fn container(&self) -> Value {
        match self {
            Origin::Message { channel, ts, thread_ts, ephemeral, attachment, .. } => {
                let mut container = json!({
                    "type": if attachment.is_some() { "message_attachment" } else { "message" },
                    "message_ts": ts,
                    "channel_id": channel,
                    "is_ephemeral": ephemeral,
                });
                if let Some((id, _)) = attachment {
                    container["attachment_id"] = id.parse::<i64>().map_or_else(|_| id.as_str().into(), Value::from);
                }
                if *ephemeral && let Some(thread_ts) = thread_ts {
                    container["thread_ts"] = thread_ts.as_str().into();
                }
                container
            }
            Origin::View { id, .. } => json!({"type": "view", "view_id": id}),
        }
    }

    fn service(&self) -> &Service {
        match self {
            Origin::Message { service, .. } | Origin::View { service, .. } => service,
        }
    }

    /// Who the block requests are for.
    fn addressed(&self) -> Vec<(&'static str, String)> {
        let service = self.service();
        let mut params = vec![("service_id", service.bot.clone()), ("container", self.container().to_string())];
        params.extend(service.team.clone().map(|team| ("service_team_id", team)));
        if let Origin::Message { function: Some(function), .. } = self {
            params.push(("function_execution_id", function.clone()));
        }
        params
    }

    /// An attachment's payload with `extra` in it.
    fn attachment_payload(&self, team: &str, extra: Value) -> String {
        let mut payload = json!({"team_id": team});
        if let Origin::Message { channel, ts, ephemeral, attachment, thread_ts, .. } = self {
            let (id, callback) = attachment.clone().unwrap_or_default();
            payload["attachment_id"] = id.into();
            payload["callback_id"] = callback.into();
            payload["channel_id"] = channel.as_str().into();
            payload["message_ts"] = ts.as_str().into();
            if *ephemeral {
                payload["is_ephemeral"] = true.into();
                payload["thread_ts"] = thread_ts.clone().into();
            }
        }
        if let (Value::Object(payload), Value::Object(extra)) = (&mut payload, extra) {
            payload.extend(extra);
        }
        payload.to_string()
    }

    /// The app's options for `typed` in `element`.
    pub fn suggestions(&self, element: &Element, typed: &str, team: &str) -> Request {
        let service = self.service();
        match self {
            Origin::View { id, dialog: true, .. } => (
                "dialog.selectSuggestion",
                vec![("dialog_id", id.clone()), ("name", element.action_id.clone()), ("value", typed.to_owned())],
            ),
            _ if element.legacy => {
                let named = json!({"name": element.own.get("name"), "value": typed});
                (
                    "chat.attachmentSuggestion",
                    vec![
                        ("payload", self.attachment_payload(team, named)),
                        ("service_id", service.bot.clone()),
                        ("app_id", service.app.clone()),
                    ],
                )
            }
            _ => {
                let mut params = self.addressed();
                params.push(("action_id", element.action_id.clone()));
                params.push(("block_id", element.block_id.clone()));
                params.push(("value", typed.to_owned()));
                ("blocks.suggestions", params)
            }
        }
    }
}

/// An element used, and what is picked or typed in it: what the app is
/// told.
#[derive(Clone, Debug)]
pub struct Interaction {
    pub origin: Origin,
    pub element: Element,
    pub field: Field,
}

impl Interaction {
    /// The request that tells the app; `values` are the other fields' in
    /// the same message or form.
    pub fn request(&self, values: &Value, token: &str, team: &str, is_custom: IsCustom<'_>) -> Request {
        let action = self.element.action(&self.field, is_custom);
        let service = self.origin.service();
        if self.element.legacy {
            return (
                "chat.attachmentAction",
                vec![
                    ("payload", self.origin.attachment_payload(team, json!({"actions": [action], "prompt_app_install": false}))),
                    ("client_token", token.to_owned()),
                    ("service_id", service.bot.clone()),
                    ("app_id", service.app.clone()),
                    ("bot_user_id", service.bot_user.clone()),
                ],
            );
        }
        let mut params = self.origin.addressed();
        params.push(("client_token", token.to_owned()));
        params.push(("actions", json!([action]).to_string()));
        params.push(("state", json!({"values": values}).to_string()));
        ("blocks.actions", params)
    }

    /// Tells this element from the others while the app answers.
    pub fn key(&self) -> String {
        element_key(&self.origin, &self.element)
    }
}

pub fn element_key(origin: &Origin, element: &Element) -> String {
    format!("{}|{}|{}", origin.key(), element.block_id, element.action_id)
}

/// A form an app opened: a modal view, or an older dialog.
#[derive(Clone, Debug)]
pub struct View {
    pub id: String,
    /// The first of the forms stacked, for closing them all.
    pub root: String,
    pub title: String,
    pub submit: Option<String>,
    pub close: String,
    pub blocks: Vec<Block>,
    /// Closing it closes those under it.
    pub clear_on_close: bool,
    pub origin: Origin,
    /// A dialog whose app wants to hear it was cancelled.
    pub notify_cancel: bool,
}

/// What an app's DM offers (`conversations.info` with `return_app_home`).
#[derive(Clone, Debug)]
pub struct AppHome {
    /// It has a Home tab, and what the app put in it for you.
    pub tab: bool,
    pub view: Option<View>,
    /// It takes messages; if not, whether there are messages to read.
    pub writable: bool,
    pub messages: bool,
}

impl AppHome {
    /// `None` for a DM that isn't an app's.
    pub fn from_json(info: &Value) -> Option<Self> {
        let home = info["app_home"].as_object()?;
        let on = |key: &str| home.get(key).and_then(Value::as_bool);
        let messages = on("messages_tab_enabled").unwrap_or(true);
        Some(Self {
            tab: on("home_tab_enabled") == Some(true),
            view: View::from_json(&info["home_view"]),
            writable: messages && on("messages_tab_read_only_enabled") != Some(true),
            messages,
        })
    }
}

impl View {
    pub fn from_json(value: &Value) -> Option<Self> {
        let id = value["id"].as_str()?.to_owned();
        let text = |key: &str| value[key]["text"].as_str().map(richtext::decode_entities);
        let string = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        Some(Self {
            root: value["root_view_id"].as_str().unwrap_or(&id).to_owned(),
            title: text("title").unwrap_or_default(),
            submit: text("submit"),
            close: text("close").unwrap_or_else(|| "Close".to_owned()),
            blocks: richtext::from_blocks(value["blocks"].as_array().map_or(&[], Vec::as_slice)),
            clear_on_close: value["clear_on_close"] == true,
            origin: Origin::View {
                id: id.clone(),
                dialog: false,
                service: Service {
                    bot: string("bot_id"),
                    team: value["app_installed_team_id"].as_str().map(str::to_owned),
                    app: string("app_id"),
                    bot_user: String::new(),
                },
            },
            notify_cancel: false,
            id,
        })
    }

    /// `dialog.get`'s dialog.
    pub fn from_dialog(id: &str, value: &Value) -> Self {
        let inputs = value["elements"].as_array().into_iter().flatten().filter_map(|field| {
            Some(Block::Input(Box::new(Input {
                label: field["label"].as_str().unwrap_or_default().to_owned(),
                hint: field["hint"].as_str().unwrap_or_default().to_owned(),
                optional: field["optional"] == true,
                element: Element::from_dialog(field)?,
            })))
        });
        Self {
            id: id.to_owned(),
            root: id.to_owned(),
            title: value["title"].as_str().unwrap_or_default().to_owned(),
            submit: Some(value["submit_label"].as_str().unwrap_or("Submit").to_owned()),
            close: "Cancel".to_owned(),
            blocks: inputs.collect(),
            clear_on_close: false,
            origin: Origin::View { id: id.to_owned(), dialog: true, service: Service::default() },
            notify_cancel: value["notify_on_cancel"] == true,
        }
    }

    pub fn is_dialog(&self) -> bool {
        matches!(self.origin, Origin::View { dialog: true, .. })
    }

    pub fn inputs(&self) -> impl Iterator<Item = &Input> {
        self.blocks.iter().filter_map(|block| match block {
            Block::Input(input) => Some(&**input),
            _ => None,
        })
    }

    /// What the form is sent with, its fields read by `field`: `values` by
    /// block and action, or a dialog's by name.
    pub fn answers(&self, field: impl Fn(&Element) -> Field, is_custom: IsCustom<'_>) -> Value {
        if !self.is_dialog() {
            return values(&self.blocks, field, is_custom);
        }
        let answer = |input: &Input| {
            let field = field(&input.element);
            // Empty ones are empty text: Slack takes no null here.
            let value = match (&input.element.kind, field.picked.first()) {
                (Kind::Text(_), _) => field.text,
                (_, picked) => picked.map(|choice| choice.value.clone()).unwrap_or_default(),
            };
            (input.element.action_id.clone(), Value::from(value))
        };
        Value::Object(self.inputs().map(answer).collect())
    }
}

/// The elements of `blocks`, wherever they are in them.
pub fn elements(blocks: &[Block]) -> Vec<&Element> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Actions(elements) => out.extend(elements),
            Block::Accessory { element, .. } => out.push(element),
            Block::Input(input) => out.push(&input.element),
            _ => {}
        }
    }
    out
}

/// `state.values`: every field's value by block and action, empty ones too.
pub fn values(blocks: &[Block], field: impl Fn(&Element) -> Field, is_custom: IsCustom<'_>) -> Value {
    let mut values = Map::new();
    for element in elements(blocks) {
        if element.holds_value() && !element.legacy {
            let block = values.entry(element.block_id.clone()).or_insert_with(|| json!({}));
            block[&element.action_id] = element.value(&field(element), is_custom);
        }
    }
    Value::Object(values)
}

/// How Slack took a form.
#[derive(Clone, Debug)]
pub enum Answer {
    /// Done: this form closes, and those it was over show again.
    Close,
    /// Every form closes.
    Clear,
    /// The form changes, or another opens over it.
    Show { view: Box<View>, over: bool },
    /// The app turned it down: why, by block, and in general.
    Refused { fields: HashMap<String, String>, error: Option<String> },
}

impl Answer {
    /// `views.submit`'s or `dialog.submit`'s answer.
    pub fn from_json(value: &Value) -> Self {
        if value["ok"] == true {
            let view = || View::from_json(&value["view"]).map(Box::new);
            return match value["response_action"].as_str() {
                Some("clear") => Self::Clear,
                Some(action @ ("update" | "push")) => match view() {
                    Some(view) => Self::Show { view, over: action == "push" },
                    None => Self::Close,
                },
                _ => Self::Close,
            };
        }
        let mut fields: HashMap<String, String> = value["errors"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(block, error)| Some((block.clone(), error.as_str()?.to_owned())))
            .collect();
        for error in value["dialog_errors"].as_array().into_iter().flatten() {
            if let (Some(name), Some(error)) = (error["name"].as_str(), error["error"].as_str()) {
                fields.insert(name.to_owned(), error.to_owned());
            }
        }
        let said = value["view_error"].as_str().map(str::to_owned);
        let error = said.or_else(|| {
            fields.is_empty().then(|| match value["error"].as_str() {
                Some(code) => format!("The app couldn't take the form ({code}). Try again."),
                None => "The app couldn't take the form. Try again.".to_owned(),
            })
        });
        Self::Refused { fields, error }
    }
}

/// The workflow a link starts, `https://slack.com/shortcuts/Ft…`.
pub fn is_workflow_link(url: &str) -> bool {
    url.strip_prefix("https://slack.com/shortcuts/").is_some_and(|rest| rest.starts_with("Ft"))
}

/// Where a workflow is started from; one that posts "where it was used"
/// goes by it.
#[derive(Clone, Copy)]
pub enum Start<'a> {
    Link,
    Message { channel: &'a str, ts: &'a str },
    /// The channel's own button for it.
    Channel(&'a str),
}

/// Starts the workflow behind `url`.
pub fn start_workflow(url: &str, from: Start<'_>, token: &str) -> Request {
    let context = match from {
        Start::Link => json!({"location": "markdown_link"}),
        Start::Message { channel, ts } => json!({"location": "message", "channel_id": channel, "message_ts": ts}),
        // The web client calls it so, though no command was typed.
        Start::Channel(channel) => json!({"location": "slash_command", "channel_id": channel}),
    };
    (
        "workflows.triggers.trip",
        vec![
            ("url", url.to_owned()),
            ("client_token", token.to_owned()),
            ("context", context.to_string()),
            // Slack refuses, for now, one that first wants something of you.
            ("run_precheck", "true".to_owned()),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(_: &str) -> bool {
        false
    }

    fn input(element: Value) -> Element {
        Element::from_json(&element, "b").expect("an element")
    }

    fn typed(text: &str) -> Field {
        Field { text: text.to_owned(), ..Field::default() }
    }

    #[test]
    fn a_button_sends_what_the_web_client_does() {
        let element = input(json!({
            "type": "button", "action_id": "open", "value": "v1", "style": "primary",
            "text": {"type": "plain_text", "text": "Fill it in", "emoji": true},
            "confirm": {"title": {"type": "plain_text", "text": "Sure?"}},
        }));
        let press = Interaction {
            origin: Origin::Message {
                channel: "D1".into(),
                ts: "1.2".into(),
                thread_ts: Some("1.0".into()),
                ephemeral: false,
                attachment: None,
                function: None,
                service: Service { bot: "B1".into(), team: Some("T1".into()), ..Service::default() },
            },
            element,
            field: Field::default(),
        };
        let (method, params) = press.request(&json!({}), "web-1", "T1", &custom);
        let params: HashMap<_, _> = params.into_iter().collect();
        let sent = |key: &str| serde_json::from_str::<Value>(&params[key]).unwrap();
        assert_eq!(method, "blocks.actions");
        assert_eq!(params["service_id"], "B1");
        assert_eq!(params["client_token"], "web-1");
        assert_eq!(
            sent("actions"),
            json!([{
                "type": "button", "action_id": "open", "block_id": "b", "value": "v1", "style": "primary",
                "text": {"type": "plain_text", "text": "Fill it in", "emoji": true},
            }])
        );
        assert_eq!(
            sent("container"),
            json!({"type": "message", "message_ts": "1.2", "channel_id": "D1", "is_ephemeral": false})
        );
    }

    #[test]
    fn a_channels_workflow_knows_where_it_was_started() {
        let (_, params) = start_workflow("https://slack.com/shortcuts/Ft1/aa", Start::Channel("C1"), "web-1");
        let context = &params.iter().find(|(key, _)| *key == "context").unwrap().1;
        assert_eq!(serde_json::from_str::<Value>(context).unwrap()["channel_id"], "C1");
    }

    #[test]
    fn an_attachment_button_names_its_attachment() {
        let element =
            Element::from_attachment(&json!({"id": "1", "name": "go", "text": "Go", "type": "button", "value": "x", "style": ""}))
                .unwrap();
        let press = Interaction {
            origin: Origin::Message {
                channel: "C1".into(),
                ts: "1.2".into(),
                thread_ts: None,
                ephemeral: false,
                attachment: Some(("1".into(), "cb".into())),
                function: None,
                service: Service { bot: "B1".into(), team: None, app: "A1".into(), bot_user: "U1".into() },
            },
            element,
            field: Field::default(),
        };
        let (method, params) = press.request(&json!({}), "web-1", "T1", &custom);
        assert_eq!(method, "chat.attachmentAction");
        assert_eq!(
            serde_json::from_str::<Value>(&params[0].1).unwrap(),
            json!({
                "actions": [{"id": "1", "name": "go", "text": "Go", "type": "button", "value": "x", "style": ""}],
                "attachment_id": "1", "callback_id": "cb", "channel_id": "C1", "message_ts": "1.2",
                "prompt_app_install": false, "team_id": "T1",
            })
        );
    }

    #[test]
    fn a_form_answers_with_every_field_even_the_empty_ones() {
        let option = json!({"text": {"type": "plain_text", "text": "High"}, "value": "high"});
        let input = |block: &str, element: Value| json!({"type": "input", "block_id": block, "label": {"text": "L"}, "element": element});
        let view = View::from_json(&json!({"id": "V1", "blocks": [
            input("t", json!({"type": "plain_text_input", "action_id": "a", "initial_value": "hi"})),
            input("e", json!({"type": "plain_text_input", "action_id": "a"})),
            input("s", json!({"type": "static_select", "action_id": "a", "options": [option], "initial_option": option})),
            input("u", json!({"type": "multi_users_select", "action_id": "a", "initial_users": ["U1", "U2"]})),
            input("d", json!({"type": "datepicker", "action_id": "a", "initial_date": "2026-12-24"})),
            {"type": "actions", "block_id": "x", "elements": [{"type": "button", "action_id": "b", "text": {"text": "B"}}]},
        ]}))
        .unwrap();
        assert_eq!(
            view.answers(|element| element.initial.clone(), &custom),
            json!({
                "t": {"a": {"type": "plain_text_input", "value": "hi"}},
                "e": {"a": {"type": "plain_text_input", "value": null}},
                "s": {"a": {"type": "static_select", "selected_option": option}},
                "u": {"a": {"type": "multi_users_select", "selected_users": ["U1", "U2"]}},
                "d": {"a": {"type": "datepicker", "selected_date": "2026-12-24"}},
            })
        );
    }

    #[test]
    fn a_dialog_answers_by_name() {
        let view = View::from_dialog(
            "D1",
            &json!({"title": "T", "elements": [
                {"type": "text", "name": "who", "label": "Who", "value": "me"},
                {"type": "textarea", "name": "why", "label": "Why", "optional": true},
                {"type": "select", "name": "where", "label": "Where", "optional": true, "data_source": "channels"},
                {"type": "select", "name": "colour", "label": "Colour", "value": "b",
                 "options": [{"label": "Red", "value": "r"}, {"label": "Blue", "value": "b"}]},
            ]}),
        );
        assert_eq!(
            view.answers(|element| element.initial.clone(), &custom),
            json!({"who": "me", "why": "", "where": "", "colour": "b"})
        );
    }

    #[test]
    fn fields_are_checked_before_sending() {
        let short = input(json!({"type": "plain_text_input", "action_id": "a", "min_length": 3, "max_length": 5}));
        assert!(short.check(&typed(""), 0, false).is_some());
        assert!(short.check(&typed(""), 0, true).is_none());
        assert!(short.check(&typed("ab"), 0, true).is_some());
        assert!(short.check(&typed("abc"), 0, false).is_none());
        assert!(short.check(&typed("abcdef"), 0, false).is_some());

        let number = input(json!({"type": "number_input", "action_id": "a", "is_decimal_allowed": false, "min_value": "1", "max_value": "10"}));
        for (text, fine) in [("5", true), ("0", false), ("11", false), ("2.5", false), ("x", false), ("NaN", false)] {
            assert_eq!(number.check(&typed(text), 0, false).is_none(), fine, "{text}");
        }

        let email = input(json!({"type": "email_text_input", "action_id": "a"}));
        assert!(email.check(&typed("a@b.co"), 0, false).is_none());
        assert!(email.check(&typed("a@b"), 0, false).is_some());

        let files = input(json!({"type": "file_input", "action_id": "a", "max_files": 2}));
        assert!(files.check(&Field::default(), 0, false).is_some());
        assert!(files.check(&Field::default(), 3, false).is_some());
        assert!(files.check(&Field::default(), 2, false).is_none());

        let both = input(json!({"type": "datetimepicker", "action_id": "a"}));
        let half = Field { date: NaiveDate::from_ymd_opt(2026, 12, 24), ..Field::default() };
        assert!(both.check(&half, 0, true).is_some());
    }

    #[test]
    fn the_answer_to_a_form_says_what_shows_next() {
        assert!(matches!(Answer::from_json(&json!({"ok": true, "view": null, "response_action": null})), Answer::Close));
        assert!(matches!(Answer::from_json(&json!({"ok": true, "response_action": "clear"})), Answer::Clear));
        let shown = Answer::from_json(&json!({"ok": true, "response_action": "push", "view": {"id": "V2"}}));
        assert!(matches!(shown, Answer::Show { over: true, .. }));
        let refused = json!({"ok": false, "error": "validation_failed", "errors": {"b": "No"}});
        let Answer::Refused { fields, error: None } = Answer::from_json(&refused) else { panic!("refused") };
        assert_eq!(fields["b"], "No");
        let refused = json!({"ok": false, "error": "invalid_submission", "dialog_errors": [{"name": "who", "error": "No"}]});
        let Answer::Refused { fields, .. } = Answer::from_json(&refused) else { panic!("refused") };
        assert_eq!(fields["who"], "No");
        assert!(matches!(Answer::from_json(&json!({"ok": false, "error": "x"})), Answer::Refused { error: Some(_), .. }));
    }
}
