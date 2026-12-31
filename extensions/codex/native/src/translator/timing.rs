use super::STARTED;
use serde_json::Value;
use std::collections::BTreeSet;

const TOOLS: [&str; 5] = [
    "commandExecution",
    "fileChange",
    "mcpToolCall",
    "dynamicToolCall",
    "collabAgentToolCall",
];

#[derive(Debug)]
pub struct TurnTiming {
    began_ms: u64,
    wrote_ms: Option<u64>,
    has_run_one: bool,
    has_called: bool,
    waiting_for_tools: bool,
    runs: BTreeSet<String>,
    waits_for: BTreeSet<String>,
}

impl TurnTiming {
    pub fn since(began_ms: u64) -> Self {
        Self::once_over(BTreeSet::new(), began_ms)
    }

    fn once_over(waits_for: BTreeSet<String>, began_ms: u64) -> Self {
        Self {
            began_ms,
            wrote_ms: None,
            has_run_one: false,
            has_called: false,
            waiting_for_tools: !waits_for.is_empty(),
            runs: BTreeSet::new(),
            waits_for,
        }
    }

    pub fn writes(&mut self, now_ms: u64) {
        self.waits_for.clear();
        self.waiting_for_tools = false;
        self.wrote_ms = Some(now_ms);
    }

    pub fn item(&mut self, item: &Value, is_over: bool, now_ms: u64) {
        let kind = item["type"].as_str().unwrap_or_default();
        match kind {
            "userMessage" | "contextCompaction" => {}
            STARTED if item["kind"] != "started" => {}
            STARTED => self.calls(now_ms),
            _ if !TOOLS.contains(&kind) => self.writes(now_ms),
            _ => self.tool(item["id"].as_str().unwrap_or_default(), is_over, now_ms),
        }
    }

    fn tool(&mut self, id: &str, is_over: bool, now_ms: u64) {
        if self.waits_for.is_empty() {
            if is_over {
                self.has_run_one |= self.runs.remove(id);
            } else {
                self.calls(now_ms);
                self.runs.insert(id.to_owned());
            }
        } else if !is_over {
            self.waiting_for_tools = true;
            self.waits_for.insert(id.to_owned());
        } else if self.waits_for.remove(id) && self.waits_for.is_empty() {
            self.began_ms = now_ms;
        }
    }

    fn calls(&mut self, now_ms: u64) {
        self.has_called = true;
        self.waiting_for_tools = true;
        if !self.has_run_one {
            self.wrote_ms = Some(now_ms);
        }
    }

    pub fn is_waiting_for_tools(&self) -> bool {
        self.waiting_for_tools
    }

    pub fn has_begun(&self) -> bool {
        self.waits_for.is_empty()
    }

    pub fn responded(&mut self, now_ms: u64) -> (u64, u64) {
        let times = self.times(now_ms);
        let mut still_run = std::mem::take(&mut self.runs);
        still_run.append(&mut self.waits_for);
        *self = Self::once_over(still_run, now_ms);
        times
    }

    pub fn times(&self, now_ms: u64) -> (u64, u64) {
        let wrote_ms = self.wrote_ms.filter(|_| self.has_called);
        (self.began_ms, wrote_ms.unwrap_or(now_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn times(does: &[(u64, &str, bool)], now_ms: u64) -> (u64, u64) {
        let mut timing = TurnTiming::since(10);
        for (at_ms, kind, is_over) in does {
            let (kind, id) = kind.split_once(' ').unwrap_or((kind, "a"));
            timing.item(&json!({"type": kind, "id": id}), *is_over, *at_ms);
        }
        timing.times(now_ms)
    }

    #[test]
    fn what_its_tools_take_isnt_the_models_time() {
        let run = "commandExecution";
        assert_eq!(times(&[], 90), (10, 90));
        assert_eq!(times(&[(30, "agentMessage", true)], 90), (10, 90));
        let one = [(30, "reasoning", false), (40, run, false), (80, run, true)];
        assert_eq!(times(&one, 90), (10, 40));
        let beside = [
            (40, run, false),
            (45, "commandExecution b", false),
            (80, run, true),
        ];
        assert_eq!(times(&beside, 90), (10, 45));
        let one_by_one = [(40, run, false), (60, run, true), (61, run, false)];
        assert_eq!(times(&one_by_one, 90), (10, 40));
        let still_writing = [(40, run, false), (60, run, true), (70, "reasoning", true)];
        assert_eq!(times(&still_writing, 90), (10, 70));
    }

    #[test]
    fn the_next_response_begins_once_all_that_the_last_one_called_is_over() {
        let next = |does: &[(u64, &str, bool)], now_ms: u64| {
            let mut timing = TurnTiming::since(10);
            for (at_ms, what, is_over) in does {
                let item = |id: &str| json!({"type": "commandExecution", "id": id});
                match *what {
                    "used" => assert_eq!(timing.responded(*at_ms).0, 10),
                    "says" => timing.item(&json!({"type": "agentMessage"}), *is_over, *at_ms),
                    id => timing.item(&item(id), *is_over, *at_ms),
                }
            }
            timing.times(now_ms)
        };
        let after = [(40, "a", false), (80, "a", true), (81, "used", true)];
        assert_eq!(next(&after, 99), (81, 99));
        let before = [(40, "a", false), (41, "used", true), (80, "a", true)];
        assert_eq!(next(&before, 99), (80, 99));
        let beside = [
            (40, "a", false),
            (41, "b", false),
            (42, "used", true),
            (43, "c", false),
            (60, "b", true),
            (70, "a", true),
            (80, "c", true),
            (90, "d", false),
        ];
        assert_eq!(next(&beside, 99), (80, 90));
        let one_was_over = [
            (40, "a", false),
            (41, "b", false),
            (50, "a", true),
            (51, "used", true),
            (80, "b", true),
        ];
        assert_eq!(next(&one_was_over, 99), (80, 99));
        let goes_on_behind = [
            (40, "a", false),
            (41, "used", true),
            (60, "says", false),
            (80, "a", true),
        ];
        assert_eq!(next(&goes_on_behind, 99), (41, 99));
    }
}
