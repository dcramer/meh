use super::Resources;
use serde::Deserialize;
use serde_json::{Map, Value};

pub const MAX_THREAD_EVENTS: usize = 4;
pub const MAX_ARGUMENTS: usize = 16;
pub const LONGEST_EVENT_NAME: usize = 128;
pub const LONGEST_ARGUMENT_NAME: usize = 64;
pub const LONGEST_ARGUMENT: usize = 200;
const REPOSITORY: &str = "{repository}";
const BRANCH: &str = "{branch}";

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ThreadEvent {
    pub event: String,
    #[serde(default)]
    pub arguments: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadEventContext<'a> {
    pub repository: Option<&'a str>,
    pub branch: Option<&'a str>,
}

impl ThreadEventContext<'_> {
    fn fill(self, template: &str) -> Option<String> {
        let (mut filled, mut rest) = (String::new(), template);
        while let Some(at) = rest.find('{') {
            filled.push_str(&rest[..at]);
            let (placeholder, value) = [
                (
                    REPOSITORY,
                    self.repository
                        .filter(|its| Resources::is_valid_repository(its)),
                ),
                (BRANCH, self.branch.filter(|its| !its.is_empty())),
            ]
            .into_iter()
            .find(|(placeholder, _)| rest[at..].starts_with(placeholder))?;
            filled.push_str(value?);
            rest = &rest[at + placeholder.len()..];
        }
        filled.push_str(rest);
        Some(filled)
    }
}

impl ThreadEvent {
    pub fn arguments_for(&self, context: ThreadEventContext) -> Option<Value> {
        let filled = self.arguments.iter().map(|(name, value)| {
            let value = match value {
                Value::String(template) => Value::String(context.fill(template)?),
                other => other.clone(),
            };
            Some((name.clone(), value))
        });
        filled.collect::<Option<Map<_, _>>>().map(Value::Object)
    }

    fn uses(&self, placeholder: &str) -> bool {
        let mut texts = self.arguments.values().filter_map(Value::as_str);
        texts.any(|text| text.contains(placeholder))
    }

    pub fn uses_repository(&self) -> bool {
        self.uses(REPOSITORY)
    }

    pub fn uses_branch(&self) -> bool {
        self.uses(BRANCH)
    }

    fn is_all_known(&self) -> Result<(), String> {
        let Self { event, arguments } = self;
        if event.is_empty()
            || event.len() > LONGEST_EVENT_NAME
            || !event.chars().all(|it| it.is_ascii_graphic())
        {
            return Err(format!(
                "thread_events: event names must contain 1 to {LONGEST_EVENT_NAME} printable ASCII characters, without spaces"
            ));
        }
        if arguments.len() > MAX_ARGUMENTS {
            return Err(format!(
                "thread_events: {event} can have at most {MAX_ARGUMENTS} arguments"
            ));
        }
        for (name, value) in arguments {
            if !is_an_argument_name(name) {
                return Err(format!(
                    "thread_events: the argument name {name} can only contain letters, digits, underscores and hyphens"
                ));
            }
            check_argument(value)
                .map_err(|why| format!("thread_events: {name} of {event} {why}"))?;
        }
        Ok(())
    }
}

pub(super) fn check_all(all: &[ThreadEvent]) -> Result<(), String> {
    if all.len() > MAX_THREAD_EVENTS {
        return Err(format!(
            "thread_events can have at most {MAX_THREAD_EVENTS} entries"
        ));
    }
    all.iter().try_for_each(ThreadEvent::is_all_known)
}

fn is_an_argument_name(name: &str) -> bool {
    name.len() <= LONGEST_ARGUMENT_NAME
        && name.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
        && name
            .chars()
            .all(|it| it.is_ascii_alphanumeric() || matches!(it, '_' | '-'))
}

fn check_argument(value: &Value) -> Result<(), String> {
    match value {
        Value::Bool(_) | Value::Number(_) => Ok(()),
        Value::String(text) if text.chars().count() > LONGEST_ARGUMENT => {
            Err(format!("can have at most {LONGEST_ARGUMENT} characters"))
        }
        Value::String(text) => {
            let rest = text.replace(REPOSITORY, "").replace(BRANCH, "");
            match rest.contains(['{', '}']) {
                true => Err(format!("can only have {REPOSITORY} and {BRANCH} in braces")),
                false => Ok(()),
            }
        }
        _ => Err("has to be text, a number, true or false".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use crate::extension::{API, Package, ThreadEvent, ThreadEventContext, ours_in};
    use serde_json::{Value, json};

    fn package(api: u32, thread_events: Value) -> Package {
        let ours =
            json!({"api": api, "name": "Toy", "icon": "box", "thread_events": thread_events});
        Package::new(json!({"extensions": {"tools.meh": ours}}).to_string(), "")
    }

    fn event(arguments: Value) -> ThreadEvent {
        let all = json!([{"event": "ticket.created", "arguments": arguments}]);
        let ours = ours_in(&package(API, all).manifest).unwrap();
        ours.thread_events[0].clone()
    }

    #[test]
    fn a_declared_event_has_a_name_and_plain_arguments() {
        for (its, is_fine) in [
            (json!({"event": "ticket.created"}), true),
            (
                json!({"event": "a", "arguments": {"repo": "{repository}", "n": 1, "on": true}}),
                true,
            ),
            (
                json!({"event": "a", "arguments": {"at": "{repository}@{branch}"}}),
                true,
            ),
            (json!({"event": ""}), false),
            (json!({"event": "a b"}), false),
            (
                json!({"event": "a", "arguments": {"repo": "{thread}"}}),
                false,
            ),
            (
                json!({"event": "a", "arguments": {"repo": "{repository"}}),
                false,
            ),
            (
                json!({"event": "a", "arguments": {"repo": ["{repository}"]}}),
                false,
            ),
            (json!({"event": "a", "arguments": {"repo": null}}), false),
            (json!({"event": "a", "arguments": {"a b": "c"}}), false),
            (
                json!({"event": "a", "arguments": {"a": "b".repeat(201)}}),
                false,
            ),
            (json!({"event": "a", "argument": {}}), false),
        ] {
            let read = package(API, json!([its.clone()])).is_all_known();
            assert_eq!(read.is_ok(), is_fine, "{its}: {read:?}");
        }
        let many =
            json!([{"event": "a"}, {"event": "b"}, {"event": "c"}, {"event": "d"}, {"event": "e"}]);
        assert!(package(API, many).is_all_known().is_err());
        let older = package(22, json!([{"event": "a"}])).is_all_known();
        assert!(older.unwrap_err().contains("\"api\": 23"));
    }

    #[test]
    fn whats_known_of_the_thread_is_put_into_the_arguments() {
        let its = event(json!({"repo": "{repository}", "at": "{repository}@{branch}", "n": 2}));
        let context = ThreadEventContext {
            repository: Some("acme/rocket"),
            branch: Some("fix/{repository}"),
        };
        let filled = json!({"repo": "acme/rocket", "at": "acme/rocket@fix/{repository}", "n": 2});
        assert_eq!(its.arguments_for(context), Some(filled));
        assert!(its.uses_repository() && its.uses_branch());
    }

    #[test]
    fn an_event_is_skipped_where_something_it_needs_is_missing() {
        let (repository, branch) = (Some("acme/rocket"), Some("main"));
        let whole = ThreadEventContext { repository, branch };
        let no_branch = ThreadEventContext {
            branch: None,
            ..whole
        };
        let odd = ThreadEventContext {
            repository: Some("acme"),
            ..whole
        };
        let both = event(json!({"repo": "{repository}", "branch": "{branch}"}));
        assert!(both.arguments_for(whole).is_some());
        for context in [no_branch, odd, ThreadEventContext::default()] {
            assert_eq!(both.arguments_for(context), None);
        }
        let repository_only = event(json!({"repo": "{repository}"}));
        assert!(repository_only.arguments_for(no_branch).is_some());
        let plain = event(json!({}));
        assert_eq!(
            plain.arguments_for(ThreadEventContext::default()),
            Some(json!({}))
        );
    }
}
