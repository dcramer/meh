use crate::{
    command,
    content::{Block, texts},
    id::MessageId,
};
use serde::{Deserialize, Serialize};

pub const COMMAND_NAME: &str = "goal";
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
    Paused,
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

    pub fn is_paused(&self) -> bool {
        self.stuck.as_ref().is_some_and(Stuck::is_a_pause)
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
    pub const PAUSED: &str = "Paused";

    pub fn is_a_pause(&self) -> bool {
        self.why == StuckBy::Paused
    }

    pub fn words(&self) -> &str {
        match self.why {
            _ if !self.note.is_empty() => &self.note,
            StuckBy::NoProgress => "It went on several times without doing anything.",
            StuckBy::TurnLimit => "It went on very often without you.",
            StuckBy::Failed => "Its last turn failed.",
            StuckBy::Paused => Self::PAUSED,
            StuckBy::Blocked | StuckBy::Unknown => "It can't get any further.",
        }
    }
}

fn after_the_command(text: &str) -> Option<&str> {
    let (name, argument) = command::split(text)?;
    (name == COMMAND_NAME).then(|| argument.trim_end())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalAction {
    Clear,
    Pause,
    Resume,
}

impl GoalAction {
    pub const ALL: [Self; 3] = [Self::Clear, Self::Pause, Self::Resume];

    pub fn word(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Pause => "pause",
            Self::Resume => "resume",
        }
    }

    fn parse(argument: &str) -> Option<Self> {
        match argument.to_lowercase().as_str() {
            "clear" | "stop" | "off" | "reset" | "none" | "cancel" => Some(Self::Clear),
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoalCommand<'a> {
    Set(&'a str),
    Act(GoalAction),
    Empty,
}

pub fn command_in(content: &[Block]) -> Option<GoalCommand<'_>> {
    let argument = after_the_command(texts(content).next()?)?;
    Some(match GoalAction::parse(argument) {
        Some(action) => GoalCommand::Act(action),
        None if argument.is_empty() => GoalCommand::Empty,
        None => GoalCommand::Set(argument),
    })
}

pub fn is_read_by_0_4_0(content: &[Block]) -> bool {
    let argument = texts(content).next().and_then(after_the_command);
    argument.is_some_and(|argument| ["clear", "resume"].contains(&argument))
}

pub fn is_command(text: &str) -> bool {
    after_the_command(text).is_some()
}

pub fn set_by(content: &[Block]) -> Option<&str> {
    match command_in(content)? {
        GoalCommand::Set(goal) => Some(goal),
        GoalCommand::Act(_) | GoalCommand::Empty => None,
    }
}

pub fn in_words(text: &str) -> &str {
    let goal = after_the_command(text).filter(|goal| !goal.is_empty());
    goal.unwrap_or(text)
}

pub fn to_command(text: &str) -> String {
    let goal = after_the_command(text).unwrap_or(text);
    format!("{COMMAND} {}", goal.trim())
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
    fn a_draft_becomes_a_command_once() {
        for (draft, command) in [
            ("", "/goal "),
            ("/goal", "/goal "),
            (" all tests pass\n", "/goal all tests pass"),
            ("/goal all tests pass", "/goal all tests pass"),
            ("/goals", "/goal /goals"),
        ] {
            assert_eq!(to_command(draft), command);
            assert_eq!(to_command(command), command);
        }
    }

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
    fn an_action_is_only_the_whole_argument() {
        let read = |text: &str| format!("{:?}", command_in(&[Block::text(text)]));
        for (text, expected) in [
            ("/goal clear", "Some(Act(Clear))"),
            ("/goal  resume\n", "Some(Act(Resume))"),
            (
                "/goal clear the backlog",
                "Some(Set(\"clear the backlog\"))",
            ),
            ("/goal Clear", "Some(Act(Clear))"),
            ("/goal stop", "Some(Act(Clear))"),
            ("/goal OFF", "Some(Act(Clear))"),
            ("/goal reset", "Some(Act(Clear))"),
            ("/goal none", "Some(Act(Clear))"),
            ("/goal cancel", "Some(Act(Clear))"),
            ("/goal Pause", "Some(Act(Pause))"),
            ("/goal stop the leak", "Some(Set(\"stop the leak\"))"),
            ("/goal", "Some(Empty)"),
            ("clear", "None"),
        ] {
            assert_eq!(read(text), expected, "{text}");
        }
        assert_eq!(set_by(&[Block::text("/goal clear")]), None);
    }

    #[test]
    fn only_the_first_two_actions_are_read_by_0_4_0() {
        let is_read = |text: &str| is_read_by_0_4_0(&[Block::text(text)]);
        assert!(is_read("/goal clear") && is_read("/goal  resume "));
        for text in ["/goal Clear", "/goal stop", "/goal pause", "clear"] {
            assert!(!is_read(text), "{text}");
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
