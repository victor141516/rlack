//! Who may write in a channel, and the workflows it offers those who
//! can't: a form of theirs posts for them.

use std::collections::HashMap;

use serde_json::Value;

/// Where you may write in a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Anywhere,
    /// Only replies, in threads.
    Threads,
    Nowhere,
}

/// What you are in the workspace, as far as channels' rules go.
#[derive(Clone, Copy, Debug, Default)]
pub struct Standing {
    pub admin: bool,
    pub org_admin: bool,
    pub guest: bool,
}

impl Standing {
    /// `client.userBoot`'s `self`.
    pub fn from_json(value: &Value) -> Self {
        let any = |value: &Value, keys: [&str; 2]| keys.iter().any(|key| value[*key] == true);
        Self {
            admin: any(value, ["is_admin", "is_owner"]),
            org_admin: any(&value["enterprise_user"], ["is_admin", "is_owner"]),
            guest: any(value, ["is_restricted", "is_ultra_restricted"]),
        }
    }
}

/// Who may do something: these people, and those with any of the roles.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Rule {
    roles: Vec<String>,
    users: Vec<String>,
}

impl Rule {
    fn from_json(value: &Value) -> Option<Self> {
        let list = |key: &str| -> Vec<String> {
            value[key].as_array().into_iter().flatten().filter_map(|item| item.as_str().map(str::to_owned)).collect()
        };
        let rule = Self { roles: list("type"), users: list("user") };
        (!rule.roles.is_empty() || !rule.users.is_empty()).then_some(rule)
    }

    fn allows(&self, me: &str, standing: Standing) -> bool {
        self.users.iter().any(|user| user == me)
            || self.roles.iter().any(|role| match role.as_str() {
                "admin" => standing.admin || standing.org_admin,
                "org_admin" => standing.org_admin,
                "regular" => !standing.guest,
                _ => true,
            })
    }
}

/// A workflow a channel offers beside its messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workflow {
    /// What starts it, `Ft…`.
    pub trigger: String,
    pub title: String,
}

/// A channel's rules for writing in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Posting {
    messages: Option<Rule>,
    threads: Option<Rule>,
    /// What Slack itself says you may do, which only a channel fetched on
    /// its own tells.
    told: Option<Access>,
    pub workflows: Vec<Workflow>,
}

impl Posting {
    /// A channel, or the `updates` of a `channel_updated` event.
    pub fn from_json(value: &Value) -> Self {
        let properties = &value["properties"];
        let told = match (value["is_read_only"].as_bool(), value["is_thread_only"].as_bool()) {
            (None, None) => None,
            (Some(true), _) => Some(Access::Nowhere),
            (_, Some(true)) => Some(Access::Threads),
            _ => Some(Access::Anywhere),
        };
        Self {
            messages: Rule::from_json(&properties["posting_restricted_to"]),
            threads: Rule::from_json(&properties["threads_restricted_to"]),
            told,
            workflows: properties["channel_workflows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|workflow| {
                    Some(Workflow {
                        trigger: workflow["workflow_trigger_id"].as_str()?.to_owned(),
                        title: workflow["title"].as_str().unwrap_or("Workflow").to_owned(),
                    })
                })
                .collect(),
        }
    }

    /// Nothing but Slack's word on them sets the two apart.
    pub fn same_rules(&self, other: &Self) -> bool {
        self.messages == other.messages && self.threads == other.threads && self.workflows == other.workflows
    }

    pub fn access(&self, me: &str, standing: Standing) -> Access {
        self.told.unwrap_or_else(|| {
            let allows = |rule: &Option<Rule>| rule.as_ref().is_none_or(|rule| rule.allows(me, standing));
            match (allows(&self.messages), allows(&self.threads)) {
                (true, _) => Access::Anywhere,
                (false, true) => Access::Threads,
                (false, false) => Access::Nowhere,
            }
        })
    }

    /// It has rules, and Slack hasn't said what they come to for you: a
    /// channel can have managers of its own, for one.
    pub fn unsure(&self) -> bool {
        self.told.is_none() && (self.messages.is_some() || self.threads.is_some())
    }
}

/// What a channel's workflow starts with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trigger {
    Loading,
    /// Its link.
    Ready(String),
    /// Its owner doesn't let you use it.
    Denied,
    Gone,
}

/// `workflows.triggers.preview`'s answer, by trigger.
pub fn triggers(value: &Value) -> HashMap<String, Trigger> {
    let list = |key: &str| value[key].as_array().into_iter().flatten();
    let found = list("triggers").filter_map(|trigger| {
        Some((trigger["id"].as_str()?.to_owned(), Trigger::Ready(trigger["shortcut_url"].as_str()?.to_owned())))
    });
    let rejected = list("rejected_triggers").filter_map(|trigger| {
        let state = if trigger["error"] == "access_denied" { Trigger::Denied } else { Trigger::Gone };
        Some((trigger["id"].as_str()?.to_owned(), state))
    });
    found.chain(rejected).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ADMIN: Standing = Standing { admin: true, org_admin: false, guest: false };
    const MEMBER: Standing = Standing { admin: false, org_admin: false, guest: false };
    const GUEST: Standing = Standing { admin: false, org_admin: false, guest: true };

    fn rules(messages: Value, threads: Value) -> Posting {
        Posting::from_json(&json!({"properties": {"posting_restricted_to": messages, "threads_restricted_to": threads}}))
    }

    #[test]
    fn the_rules_say_who_writes_until_slack_does() {
        let admins = json!({"type": ["admin"], "user": ["U2"]});
        let announcements = rules(admins.clone(), admins.clone());
        assert_eq!(announcements.access("U1", MEMBER), Access::Nowhere);
        assert_eq!(announcements.access("U1", ADMIN), Access::Anywhere);
        assert_eq!(announcements.access("U2", MEMBER), Access::Anywhere);
        assert!(announcements.unsure());

        assert_eq!(rules(admins.clone(), json!({"type": ["ra"]})).access("U1", MEMBER), Access::Threads);
        assert_eq!(rules(admins.clone(), Value::Null).access("U1", MEMBER), Access::Threads);
        let no_guests = rules(json!({"type": ["regular"]}), json!({"type": ["regular"]}));
        assert_eq!(no_guests.access("U1", MEMBER), Access::Anywhere);
        assert_eq!(no_guests.access("U1", GUEST), Access::Nowhere);

        let open = Posting::from_json(&json!({"properties": {}}));
        assert_eq!(open.access("U1", GUEST), Access::Anywhere);
        assert!(!open.unsure());

        // A manager of the channel, who is no admin.
        let told = Posting::from_json(&json!({
            "is_read_only": false, "is_thread_only": false, "properties": {"posting_restricted_to": admins},
        }));
        assert_eq!(told.access("U1", MEMBER), Access::Anywhere);
        assert!(!told.unsure());
    }

    #[test]
    fn a_workflow_says_whether_it_can_be_used() {
        let found = triggers(&json!({
            "ok": true,
            "triggers": [{"id": "Ft1", "name": "Ask", "shortcut_url": "https://slack.com/shortcuts/Ft1/aa"}],
            "rejected_triggers": [{"id": "Ft2", "error": "access_denied"}, {"id": "Ft3", "error": "trigger_not_found"}],
        }));
        assert_eq!(found["Ft1"], Trigger::Ready("https://slack.com/shortcuts/Ft1/aa".into()));
        assert_eq!(found["Ft2"], Trigger::Denied);
        assert_eq!(found["Ft3"], Trigger::Gone);
    }
}
