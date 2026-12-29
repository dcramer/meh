use crate::{
    content::{Block, texts},
    event::{Event, EventKind, Step, StepKind, StepStatus},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MOST_OF_A_COMMAND: usize = 1000;
const TESTS_END_WITHIN: usize = 20_000;
const LONGEST_RESULT_LINE: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Brief"))]
pub struct StepSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<TestCounts>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_gone: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_cut: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS), ts(rename = "Tests"))]
pub struct TestCounts {
    pub passed: u32,
    pub failed: u32,
}

impl Event {
    #[must_use]
    pub fn brief(mut self) -> Self {
        if let EventKind::Step(step) = &mut self.kind {
            step.shorten();
        }
        self
    }
}

#[must_use]
pub fn summarize_steps(events: Vec<Event>) -> Vec<Event> {
    events.into_iter().map(Event::brief).collect()
}

impl Step {
    pub fn tool_name(&self) -> &str {
        self.tool.as_deref().unwrap_or(match self.kind {
            StepKind::Read => "read",
            StepKind::Edit => "edit",
            StepKind::Run => "run",
            StepKind::Search => "search",
            StepKind::Other => "other",
        })
    }

    pub fn is_gone(&mut self, command: Option<String>) {
        let shortest_cut = MOST_OF_A_COMMAND + 1 - char::MAX.len_utf8();
        let is_long = self.kind == StepKind::Run && self.subject.len() >= shortest_cut;
        let is_cut = is_long && command.is_none();
        if let Some(command) = command {
            self.subject = command;
        }
        if let Some(brief) = &mut self.brief {
            (brief.is_gone, brief.is_cut) = (true, is_cut);
        }
    }

    fn shorten(&mut self) {
        if self.brief.is_some() {
            return;
        }
        let output = self.output();
        let is_run = self.kind == StepKind::Run;
        let is_long = is_run && self.subject.len() > MOST_OF_A_COMMAND;
        let has_values = self.result.iter().any(is_value);
        if output.trim().is_empty() && !has_values && !is_long {
            return;
        }
        self.brief = Some(StepSummary {
            exit_code: exit_code(&output).filter(|_| is_run && self.status == StepStatus::Failed),
            tests: tests_in(self),
            is_gone: false,
            is_cut: false,
        });
        if is_long {
            let end = self.subject.floor_char_boundary(MOST_OF_A_COMMAND);
            self.subject.truncate(end);
        }
        if let Some(mcp) = &mut self.mcp {
            mcp.input = None;
        }
        for block in &mut self.result {
            match block {
                Block::Text { text } => *text = String::new(),
                Block::Structured { value } => *value = Value::Null,
                _ => {}
            }
        }
    }

    fn output(&self) -> String {
        texts(&self.result).collect::<Vec<_>>().join("\n")
    }
}

pub fn tests_in(step: &Step) -> Option<TestCounts> {
    let is_over = step.kind == StepKind::Run && step.status != StepStatus::Running;
    is_over.then(|| tests(&step.output())).flatten()
}

fn is_value(block: &Block) -> bool {
    matches!(block, Block::Structured { .. })
}

fn exit_code(output: &str) -> Option<u32> {
    first_number(output.strip_prefix("Exit code ")?)
}

fn tests(output: &str) -> Option<TestCounts> {
    let from = output.len().saturating_sub(TESTS_END_WITHIN);
    let end = &output[output.ceil_char_boundary(from)..];
    let mut all = TestCounts::default();
    for line in end.lines().filter(|line| counts_tests(line)) {
        let told = |word: &str| {
            let after =
                after_mark(line).and_then(|said| said.strip_prefix(word)?.strip_prefix(' '));
            after.and_then(first_number)
        };
        let passed = number_before(line, " passed").or_else(|| told("pass"));
        let failed = number_before(line, " failed").or_else(|| told("fail"));
        all.passed = all.passed.saturating_add(passed.unwrap_or(0));
        all.failed = all.failed.saturating_add(failed.unwrap_or(0));
    }
    (all != TestCounts::default()).then_some(all)
}

fn counts_tests(line: &str) -> bool {
    line.chars().count() <= LONGEST_RESULT_LINE
        && (line.contains("test result:") || is_js(line) || is_pytest(line) || is_node(line))
}

fn is_js(line: &str) -> bool {
    let Some(rest) = line.trim_start().strip_prefix("Test") else {
        return false;
    };
    let rest = rest.strip_prefix('s').unwrap_or(rest);
    let rest = rest.strip_prefix(':').unwrap_or(rest);
    rest.starts_with(char::is_whitespace) && first_number(rest.trim_start()).is_some()
}

fn is_pytest(line: &str) -> bool {
    let is_time = |said: &str| {
        let end = said.find(|c: char| !c.is_ascii_digit() && c != '.');
        end.is_some_and(|end| end > 0 && said[end..].starts_with('s'))
    };
    line.starts_with('=') && line.split(" in ").skip(1).any(is_time)
}

fn is_node(line: &str) -> bool {
    let told =
        after_mark(line).and_then(|said| said.strip_prefix("pass ").or(said.strip_prefix("fail ")));
    told.and_then(first_number).is_some()
}

fn after_mark(line: &str) -> Option<&str> {
    line.strip_prefix("# ").or(line.strip_prefix("ℹ "))
}

fn first_number(text: &str) -> Option<u32> {
    let end = text.find(|c: char| !c.is_ascii_digit());
    text[..end.unwrap_or(text.len())].parse().ok()
}

fn number_before(line: &str, word: &str) -> Option<u32> {
    line.match_indices(word).find_map(|(at, _)| {
        let before = &line[..at];
        let digits = before.trim_end_matches(|c: char| c.is_ascii_digit());
        before[digits.len()..].parse().ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::Data;
    use crate::content::Looks;
    use serde_json::json;

    fn run(command: &str, status: StepStatus, result: Vec<Block>) -> Event {
        let step = Step {
            id: "1".into(),
            kind: StepKind::Run,
            subject: command.into(),
            status,
            files: vec![],
            result,
            helper: None,
            tool: None,
            brief: None,
            about: None,
            mcp: None,
        };
        Event {
            seq: 1,
            at_ms: 1,
            kind: EventKind::Step(step),
        }
    }

    fn step(event: Event) -> Step {
        match event.kind {
            EventKind::Step(step) => step,
            other => panic!("{other:?}"),
        }
    }

    fn told(output: &str) -> Option<(u32, u32)> {
        tests(output).map(|TestCounts { passed, failed }| (passed, failed))
    }

    #[test]
    fn what_a_step_printed_is_left_out_and_everything_else_stays_where_it_was() {
        let picture = Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: None,
            looks: Looks::default(),
        };
        let value = Block::Structured {
            value: json!({"rows": [1, 2, 3]}),
        };
        let printed = vec![Block::text("Compiling"), picture.clone(), value];
        let short = step(run("cargo build", StepStatus::Done, printed).brief());
        let left = [
            Block::text(""),
            picture,
            Block::Structured { value: Value::Null },
        ];
        assert_eq!(short.result, left);
        assert_eq!(short.subject, "cargo build");
        assert_eq!(short.brief, Some(StepSummary::default()));
    }

    #[test]
    fn how_it_ended_is_said_without_what_it_printed() {
        let output = "Exit code 101\ntest result: FAILED. 40 passed; 2 failed; 0 ignored";
        let short = run("cargo test", StepStatus::Failed, vec![Block::text(output)]).brief();
        let wanted = StepSummary {
            exit_code: Some(101),
            tests: Some(TestCounts {
                passed: 40,
                failed: 2,
            }),
            ..StepSummary::default()
        };
        assert_eq!(step(short.clone()).brief, Some(wanted));
        assert_eq!(short.clone().brief(), short, "again changes nothing");
        let read: Event = serde_json::from_value(serde_json::to_value(&short).unwrap()).unwrap();
        assert_eq!(read, short);
    }

    #[test]
    fn a_long_command_is_cut_between_letters_and_a_short_one_with_no_output_is_whole() {
        let long = "é".repeat(MOST_OF_A_COMMAND);
        let short = step(run(&long, StepStatus::Running, vec![]).brief());
        assert_eq!(short.subject.len(), MOST_OF_A_COMMAND);
        assert!(short.brief.is_some());
        for (command, is_cut) in [(&*short.subject, true), ("cargo build", false)] {
            let result = vec![Block::text("a line")];
            let mut gone = step(run(command, StepStatus::Done, result).brief());
            let (mut kept, about) = (gone.clone(), |step: &Step| {
                step.brief.map(|its| (its.is_gone, its.is_cut))
            });
            gone.is_gone(None);
            assert_eq!(about(&gone), Some((true, is_cut)));
            assert_eq!(gone.subject, command);
            kept.is_gone(Some(long.clone()));
            assert_eq!(about(&kept), Some((true, false)));
            assert_eq!(kept.subject, long, "its command stayed");
        }
        let whole = run("ls", StepStatus::Done, vec![]);
        assert_eq!(whole.clone().brief(), whole);
    }

    #[test]
    fn only_a_command_that_failed_has_an_exit_code() {
        let output = || vec![Block::text("Exit code 2\nls: x: No such file")];
        let code = |event: Event| step(event.brief()).brief.unwrap().exit_code;
        assert_eq!(code(run("ls x", StepStatus::Failed, output())), Some(2));
        assert_eq!(code(run("ls x", StepStatus::Done, output())), None);
    }

    #[test]
    fn test_runners_say_how_many_passed() {
        let twice =
            "test result: ok. 4 passed; 0 failed; 0 ignored\ntest result: ok. 3 passed; 0 failed";
        assert_eq!(told(twice), Some((7, 0)));
        assert_eq!(
            told("===== 1 failed, 5 passed in 0.31s ====="),
            Some((5, 1))
        );
        assert_eq!(told("Tests: 48 passed, 48 total"), Some((48, 0)));
        assert_eq!(told("Tests:       12 passed, 12 total"), Some((12, 0)));
        assert_eq!(told("      Tests  1 passed (1)"), Some((1, 0)));
        assert_eq!(told("ℹ pass 9\nℹ fail 2"), Some((9, 2)));
        assert_eq!(told("# pass 9\n# fail 0"), Some((9, 0)));
        assert_eq!(told("I think 4 passed and 2 failed"), None);
        assert_eq!(
            told(&format!("test result: 1 passed {}", "x".repeat(200))),
            None
        );
        let early = format!(
            "test result: ok. 4 passed\n{}",
            "é\n".repeat(TESTS_END_WITHIN)
        );
        assert_eq!(told(&early), None);
    }

    #[test]
    fn mcp_input_alone_does_not_create_a_brief_without_output() {
        use crate::event::{StepMcp, StepMcpSource};

        let mut empty = run("sentry_get_issue_details", StepStatus::Running, vec![]);
        if let EventKind::Step(step) = &mut empty.kind {
            step.kind = StepKind::Other;
            step.mcp = Some(Box::new(StepMcp {
                source: StepMcpSource::Service {
                    extension: "sentry".into(),
                    installation: String::new(),
                },
                tool: "get_issue_details".into(),
                input: Some(json!({"issueId": "MEH-1"})),
            }));
        }
        assert_eq!(step(empty.clone().brief()).brief, None);
        assert!(step(empty.brief()).mcp.unwrap().input.is_some());

        let mut with_output = run(
            "sentry_get_issue_details",
            StepStatus::Done,
            vec![Block::text("details")],
        );
        if let EventKind::Step(step) = &mut with_output.kind {
            step.kind = StepKind::Other;
            step.mcp = Some(Box::new(StepMcp {
                source: StepMcpSource::Service {
                    extension: "sentry".into(),
                    installation: String::new(),
                },
                tool: "get_issue_details".into(),
                input: Some(json!({"issueId": "MEH-1"})),
            }));
        }
        let short = step(with_output.brief());
        assert!(short.brief.is_some());
        assert_eq!(short.mcp.unwrap().input, None);
    }
}
