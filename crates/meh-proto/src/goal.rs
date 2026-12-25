use crate::{content::Block, id::MessageId};
use serde::{Deserialize, Serialize};

const COMMAND: &str = "/goal";
const NAME: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Goal {
    pub id: MessageId,
    pub text: String,
    pub since_ms: u64,
    #[serde(default)]
    pub edits: u32,
    #[serde(default)]
    pub turns: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stuck: Option<Stuck>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Stuck {
    pub why: StuckBy,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub since_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StuckBy {
    Blocked,
    NoProgress,
    TurnLimit,
    Failed,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum GoalEnd {
    Met,
    Dropped,
    Cleared,
    #[serde(other)]
    Unknown,
}

impl Goal {
    pub const LONGEST: usize = 4096;
    pub const LONGEST_NOTE: usize = 1000;

    pub fn new(id: MessageId, text: String, since_ms: u64) -> Self {
        Self {
            id,
            text,
            since_ms,
            edits: 0,
            turns: 0,
            stuck: None,
        }
    }

    pub fn name(&self) -> String {
        let id = self.id.to_string().to_lowercase();
        let name = &id[id.len().saturating_sub(NAME)..];
        match self.edits {
            0 => name.to_owned(),
            edits => format!("{name}-{}", edits + 1),
        }
    }
}

impl Stuck {
    pub fn words(&self) -> &str {
        match self.why {
            _ if !self.note.is_empty() => &self.note,
            StuckBy::NoProgress => "It went on several times without doing anything.",
            StuckBy::TurnLimit => "It went on very often without you.",
            StuckBy::Failed => "Its last turn failed.",
            StuckBy::Blocked | StuckBy::Unknown => "It can't get any further.",
        }
    }
}

fn after_the_command(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix(COMMAND)?;
    let is_a_word = rest.is_empty() || rest.starts_with(char::is_whitespace);
    is_a_word.then(|| rest.trim())
}

fn first_text(content: &[Block]) -> Option<&str> {
    content.iter().find_map(|block| match block {
        Block::Text { text } => Some(text.as_str()),
        _ => None,
    })
}

pub fn set_by(content: &[Block]) -> Option<&str> {
    after_the_command(first_text(content)?).filter(|goal| !goal.is_empty())
}

pub fn in_words(text: &str) -> &str {
    let goal = after_the_command(text).filter(|goal| !goal.is_empty());
    goal.unwrap_or(text)
}

pub fn put_to(text: &str) -> String {
    match after_the_command(text) {
        None if !text.trim().is_empty() => format!("{COMMAND} {}", text.trim()),
        _ => text.to_owned(),
    }
}

pub fn without_the_command(content: &mut [Block]) {
    for block in content {
        let Block::Text { text } = block else {
            continue;
        };
        match after_the_command(text) {
            Some("") => text.insert(0, ' '),
            Some(goal) => *text = goal.to_owned(),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_goal_is_what_follows_the_command_at_the_start() {
        let set = |text: &str| set_by(&[Block::text(text)]).map(str::to_owned);
        assert_eq!(
            set("/goal all tests pass").as_deref(),
            Some("all tests pass")
        );
        assert_eq!(set(" /goal\nall\ntests ").as_deref(), Some("all\ntests"));
        for text in [
            "/goal",
            "/goal  ",
            "/goals a",
            "/goal/a",
            "a /goal b",
            "goal a",
        ] {
            assert_eq!(set(text), None, "{text}");
        }
    }

    #[test]
    fn no_agent_gets_a_command_of_its_own() {
        for (said, told) in [
            ("/goal all pass", "all pass"),
            ("/goal", " /goal"),
            ("/goals/a.md", "/goals/a.md"),
            ("see /goal", "see /goal"),
        ] {
            let mut content = [Block::text(said)];
            without_the_command(&mut content);
            assert_eq!(content, [Block::text(told)]);
        }
    }

    #[test]
    fn each_edit_gives_a_goal_another_name() {
        let mut goal = Goal::new(MessageId::made_at(1), "a".into(), 1);
        let first = goal.name();
        goal.edits += 1;
        assert_eq!(goal.name(), format!("{first}-2"));
    }
}
