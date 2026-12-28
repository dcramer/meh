use serde_json::Value;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Point {
    #[default]
    None,
    Held,
    Anchored,
    Reached,
}

#[derive(Debug, Default)]
pub struct SteerReadPoint {
    generating: bool,
    output: bool,
    missed_calls: bool,
    calls: HashSet<String>,
    seen: HashSet<String>,
    prior_step_calls: HashSet<String>,
    last_char: Option<char>,
    point: Point,
}

impl SteerReadPoint {
    pub fn prompt_started(&mut self) {
        self.generating = true;
        self.output = false;
        self.missed_calls = false;
        self.calls.clear();
        self.seen.clear();
        self.prior_step_calls.clear();
        self.last_char = None;
        self.point = Point::None;
    }

    pub fn prompt_ended(&mut self) {
        self.output = false;
        self.generating = false;
        self.missed_calls = false;
        self.prior_step_calls.extend(self.calls.drain());
        if self.point == Point::Held {
            self.point = Point::Anchored;
        }
    }

    pub fn cleared(&mut self) {
        self.point = Point::None;
    }

    pub fn is_reached(&self) -> bool {
        matches!(self.point, Point::None | Point::Reached)
    }

    pub fn is_generating(&self) -> bool {
        self.generating
    }

    pub fn is_mid_sentence(&self) -> bool {
        self.last_char.is_some_and(is_inside_sentence)
    }

    pub fn steer_sent(&mut self, first: bool) {
        if first || self.point == Point::None {
            self.point = if self.generating {
                Point::Held
            } else {
                Point::Anchored
            };
            self.missed_calls = true;
        }
    }

    pub fn observe(&mut self, update: &Value) -> bool {
        let Some(kind) = update["sessionUpdate"].as_str() else {
            return false;
        };
        match kind {
            "usage_update" => {
                if self.point == Point::Anchored {
                    self.missed_calls = false;
                }
                if self.output {
                    self.output = false;
                    self.generating = false;
                    self.prior_step_calls.extend(self.calls.drain());
                    if self.point == Point::Held {
                        self.point = Point::Anchored;
                    }
                }
                false
            }
            "tool_call" | "tool_call_update" => self.observe_call(update, kind == "tool_call"),
            "agent_message_chunk" | "agent_thought_chunk" => {
                let text = update["content"]["text"].as_str();
                let last_char = self.last_char;
                if kind == "agent_thought_chunk" {
                    self.last_char = None;
                } else if let Some(last) = text.and_then(|text| text.chars().last()) {
                    self.last_char = Some(last);
                }
                if text.is_some_and(|text| text.trim().is_empty()) {
                    return false;
                }
                let first_char = text.and_then(|text| text.chars().next());
                if kind == "agent_message_chunk"
                    && self.point == Point::Anchored
                    && continues_sentence(last_char, first_char)
                {
                    self.point = Point::Held;
                    self.missed_calls = true;
                }
                let released = self.output_seen(true);
                self.generating = true;
                released
            }
            "plan" => self.output_seen(true),
            _ => false,
        }
    }

    fn observe_call(&mut self, update: &Value, starts: bool) -> bool {
        let Some(id) = update["toolCallId"].as_str() else {
            return false;
        };
        self.last_char = None;
        self.output |= starts || self.calls.contains(id);
        let unseen = !self.seen.contains(id);
        let done = matches!(update["status"].as_str(), Some("completed" | "failed"));
        if done {
            self.seen.remove(id);
            self.prior_step_calls.remove(id);
            if (self.calls.remove(id) || starts) && self.calls.is_empty() {
                self.generating = true;
            }
        } else if starts {
            self.seen.insert(id.to_owned());
            if !self.prior_step_calls.contains(id) {
                self.calls.insert(id.to_owned());
            }
            if self.point == Point::Held && unseen && self.generating {
                self.point = Point::Anchored;
                self.generating = false;
                return false;
            }
            self.generating = false;
        }
        if !unseen || !starts {
            return false;
        }
        self.output_seen(!self.missed_calls)
    }

    fn output_seen(&mut self, shows_next_step: bool) -> bool {
        self.output = true;
        if self.point != Point::Anchored || !shows_next_step {
            return false;
        }
        self.point = Point::Reached;
        true
    }
}

fn is_inside_sentence(last: char) -> bool {
    last.is_alphanumeric() || " \t,;([{/-".contains(last)
}

fn continues_sentence(last: Option<char>, first: Option<char>) -> bool {
    let (Some(last), Some(first)) = (last, first) else {
        return false;
    };
    if !is_inside_sentence(last) || matches!(first, '\n' | '\r') {
        return false;
    }
    !last.is_alphanumeric()
        || " \t.,;:!?)]}/-'\"".contains(first)
        || (first.is_alphabetic() && !first.is_uppercase())
        || (first.is_numeric() && last.is_numeric())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn thought(text: &str) -> Value {
        json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": text}})
    }

    fn message(text: &str) -> Value {
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
    }

    fn call(id: &str, status: &str) -> Value {
        json!({"sessionUpdate": "tool_call", "toolCallId": id, "status": status})
    }

    fn call_update(id: &str, status: &str) -> Value {
        json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": status})
    }

    fn usage() -> Value {
        json!({"sessionUpdate": "usage_update"})
    }

    #[test]
    fn steer_during_generation_waits_past_old_thoughts_and_old_tool_calls() {
        let mut point = SteerReadPoint::default();
        point.prompt_started();
        assert!(!point.observe(&thought("Reading Phase 1 files.")));
        point.steer_sent(true);
        assert!(!point.is_reached());
        assert!(!point.observe(&thought("Still thinking about Phase 1.")));
        assert!(!point.observe(&call("c1", "in_progress")));
        assert!(!point.observe(&call("c2", "in_progress")));
        assert!(!point.observe(&call_update("c1", "completed")));
        assert!(!point.observe(&call_update("c2", "completed")));
        assert!(!point.observe(&usage()));
        assert!(!point.is_reached());
        assert!(point.observe(&thought("User wants the detail page redone.")));
        assert!(point.is_reached());
    }

    #[test]
    fn steer_during_running_tool_releases_on_next_step_output() {
        let mut point = SteerReadPoint::default();
        point.prompt_started();
        assert!(!point.observe(&call("c1", "in_progress")));
        point.steer_sent(true);
        assert!(!point.observe(&call_update("c1", "completed")));
        assert!(!point.observe(&usage()));
        assert!(point.observe(&thought("Pivoting now.")));
    }

    #[test]
    fn steer_after_text_and_usage_update_ignores_previous_steps_tool_call() {
        let mut point = SteerReadPoint::default();
        point.prompt_started();
        assert!(!point.observe(&message("Done.")));
        assert!(!point.observe(&usage()));
        point.steer_sent(true);
        assert!(!point.is_reached());
        assert!(!point.observe(&call("c1", "in_progress")));
        assert!(!point.is_reached());
        assert!(!point.observe(&call_update("c1", "completed")));
        assert!(point.observe(&thought("Reading the follow-up.")));
        assert!(point.is_reached());
    }

    #[test]
    fn a_boundary_inside_a_sentence_only_counts_once_the_sentence_is_over() {
        for (before, after, continues) in [
            ("a built-in updater (e.g", ". an npm package)", true),
            ("a built-in", " updater", true),
            ("a built-in ", "Updater", true),
            ("an upd", "ater", true),
            ("version 1", "2", true),
            ("更新", "する", true),
            ("Updated both.", "On Windows too.", false),
            ("- a system package", "On Windows too.", false),
            ("- a system package", "\n\non Windows too.", false),
            ("- a system package\n", "on Windows too.", false),
        ] {
            let mut point = SteerReadPoint::default();
            point.prompt_started();
            assert!(!point.observe(&message(before)));
            point.steer_sent(true);
            assert!(!point.observe(&usage()));
            assert_eq!(
                point.observe(&message(after)),
                !continues,
                "{before:?} {after:?}"
            );
            if continues {
                assert!(!point.observe(&usage()));
                assert!(!point.observe(&call("c1", "in_progress")));
                assert!(!point.observe(&call_update("c1", "completed")));
                assert!(point.observe(&thought("Reading the follow-up.")));
            }
        }
    }
}
