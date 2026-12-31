use agent_client_protocol_schema::v2::{
    AgentNotification, AgentResponse, Error, PromptResponse, QuotaStatusUpdateNotification,
    UpdateSessionNotification,
};
use meh_acp_client::{Client, Message};
use meh_claude::{background::Job, translator::Translator};
use meh_claude_acp::{Adapter, SessionStart};
use meh_harness::Output;
use meh_proto::{event::Live, event::workflow::Workflow, usage_totals::UsageTotals};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path};

pub const BEGAN_MS: u64 = 1_798_677_000_000;
const GOES_ON_WITHIN_MS: u64 = 3000;

pub struct Case {
    pub name: String,
    pub is_recorded: bool,
    pub is_odd: bool,
    pub steps: Vec<Value>,
}

pub fn cases() -> Vec<Case> {
    let folder = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("tests");
    let read = |text: String| -> Vec<Value> {
        let lines = text.lines().map(|line| serde_json::from_str(line).unwrap());
        lines.collect()
    };
    let files = fs::read_dir(folder.join("recordings")).unwrap();
    let mut cases: Vec<_> = files
        .map(|file| {
            let file = file.unwrap().path();
            Case {
                name: file.file_stem().unwrap().to_string_lossy().into_owned(),
                is_recorded: true,
                is_odd: false,
                steps: read(fs::read_to_string(&file).unwrap()),
            }
        })
        .collect();
    cases.sort_by(|a, b| a.name.cmp(&b.name));
    assert!(cases.len() > 25);
    let mut synthetic: Vec<Case> = vec![];
    for step in read(fs::read_to_string(folder.join("synthetic.jsonl")).unwrap()) {
        let name = format!("{} #{}", step["case"].as_str().unwrap(), step["it"]);
        if synthetic.last().is_none_or(|last| last.name != name) {
            synthetic.push(Case {
                name,
                is_recorded: false,
                is_odd: false,
                steps: vec![],
            });
        }
        synthetic.last_mut().unwrap().steps.push(step);
    }
    cases.extend(synthetic);
    cases
}

fn is_no_repeat(output: &Output) -> bool {
    !matches!(output, Output::Live(Live::Workflow { .. }))
}

#[derive(Clone, Debug)]
pub struct Rest {
    pub can_rest: bool,
    pub waits_a_moment: bool,
    pub jobs: Vec<String>,
}

impl Rest {
    fn new(can_rest: bool, waits_a_moment: bool, jobs: &[Job]) -> Self {
        let jobs = jobs.iter().map(|job| job.task.clone()).collect();
        Self {
            can_rest,
            waits_a_moment,
            jobs,
        }
    }
}

struct Both {
    today: Translator,
    before: Vec<Output>,
    told_workflows: HashMap<String, Workflow>,
    adapter: Adapter,
    client: Client,
    after: Vec<Output>,
    without: String,
    now_ms: u64,
    ids: HashMap<String, i64>,
    counted: UsageTotals,
    has_no_plans: bool,
    rests: [Vec<Rest>; 2],
}

impl Both {
    fn new(new: &Value, without: &str) -> Self {
        let folder = new["folder"].as_str().unwrap_or("/work");
        let session = new["session"].as_str().unwrap_or_default();
        let counted: UsageTotals =
            serde_json::from_value(new["counted"].clone()).unwrap_or_default();
        let has_no_plans = new["has_no_plans"] != false;
        let is_resumed = !has_no_plans || counted != UsageTotals::default();
        let thinks_in_notes = new["thinks_in_notes"] == true;
        let mut today = Translator::going_on(folder, counted.clone(), has_no_plans);
        today.session = session.to_owned();
        today.thinks_in_notes = thinks_in_notes;
        let adapter = Adapter::new(SessionStart {
            session: session.to_owned(),
            folder: folder.into(),
            is_resumed,
            has_no_plans,
            thinks_in_notes,
        });
        let mut both = Self {
            today,
            before: vec![],
            told_workflows: HashMap::new(),
            adapter,
            client: Client::new(session, folder, counted.clone(), has_no_plans)
                .with_account_connector_prefix(meh_claude::translator::ACCOUNT_CONNECTOR_PREFIX),
            after: vec![],
            without: without.to_owned(),
            now_ms: BEGAN_MS,
            ids: HashMap::new(),
            counted,
            has_no_plans,
            rests: Default::default(),
        };
        let said = both.adapter.starts();
        both.reads(said);
        both
    }

    fn reads(&mut self, messages: Vec<Message>) {
        for message in messages {
            let Some(message) = over_the_wire(message, &self.without) else {
                continue;
            };
            self.after.extend(self.client.read(message, self.now_ms));
        }
    }

    fn passes(&mut self, until_ms: u64) {
        let goes_on_at = self.now_ms + GOES_ON_WITHIN_MS;
        if self.today.may_go_on() && goes_on_at <= until_ms {
            self.before.extend(self.today.did_not_go_on());
        }
        while let Some(at) = self.today.is_late_at_ms().filter(|at| *at <= until_ms) {
            self.before.extend(self.today.forget_what_is_late(at));
        }
        loop {
            let due = [self.adapter.deadline(), self.client.deadline()];
            let Some(at) = due.into_iter().flatten().min() else {
                break;
            };
            if at > until_ms {
                break;
            }
            let before = self.after.len();
            let ticked = self.client.tick(at);
            self.after.extend(ticked.into_iter().filter(is_no_repeat));
            if self.adapter.deadline().is_some_and(|due| due <= at) {
                let said = self.adapter.tick(at);
                self.now_ms = self.now_ms.max(at);
                self.reads(said);
            }
            if self.after.len() == before && self.client.deadline() == Some(at) {
                break;
            }
        }
        self.now_ms = self.now_ms.max(until_ms);
    }

    fn message(&mut self, message: &Value, now_ms: u64) {
        self.now_ms = now_ms;
        self.before.extend(self.today.message(message, now_ms));
        let said = self.adapter.message(message, now_ms);
        self.reads(said);
        let runs = self.today.workflows();
        self.told_workflows
            .retain(|task, _| runs.iter().any(|(its, _)| its == task));
        for (task, workflow) in runs {
            if self.told_workflows.get(&task) != Some(&workflow) {
                self.told_workflows.insert(task.clone(), workflow.clone());
                self.before
                    .push(Output::Live(Live::Workflow { task, workflow }));
            }
        }
        let said = self.adapter.looks(vec![]);
        self.reads(said);
        self.keeps_up();
    }

    fn keeps_up(&mut self) {
        for output in &self.before {
            match output {
                Output::TurnFinished { counted, .. } => self.counted = (**counted).clone(),
                Output::HasNoPlans(has_none) => self.has_no_plans = *has_none,
                _ => {}
            }
        }
        assert_eq!(self.today.in_turn(), self.adapter.in_turn());
        assert_eq!(self.today.in_turn(), self.client.in_turn());
        self.rests[0].push(Rest::new(
            self.today.can_rest(),
            self.today.may_go_on(),
            &self.today.jobs(),
        ));
        self.rests[1].push(Rest::new(
            self.client.can_rest(),
            false,
            &self.adapter.jobs(),
        ));
    }

    fn hands(&mut self, handover: &str) {
        self.today.is_handed(handover);
        if let Some(id) = self.ids.remove(handover) {
            self.client.was_not_delivered(id);
            self.adapter.didnt_get(handover);
        }
        let id = self.client.hands_over(handover);
        self.ids.insert(handover.to_owned(), id);
        self.adapter.holds(id, handover, vec![]);
    }

    fn plans(&mut self, planned: &Value) {
        self.before.extend(self.today.plans(planned));
        let said = self.adapter.plans(planned);
        self.reads(said);
    }

    fn finds_on_disk(&mut self, jobs: &Value) {
        self.today.finds_on_disk(jobs);
        self.adapter.finds_on_disk(jobs);
    }

    fn interrupts(&mut self) {
        self.today.interrupting();
        self.adapter.interrupting();
    }

    fn step(&mut self, step: &Value) {
        if let Some(message) = step.get("message") {
            return self.message(message, step["now_ms"].as_u64().unwrap());
        }
        if let Some(handover) = step["handed"].as_str() {
            self.hands(handover);
        } else if let Some(handover) = step["didnt_get"].as_str() {
            self.today.didnt_get(handover);
            let said = self.adapter.gave_back(handover);
            self.reads(said);
        } else if step["interrupting"] == true {
            self.interrupts();
        } else if let Some(turns) = step["begin_after"].as_u64() {
            self.before.extend(self.today.begin_after(turns));
            let said = self.adapter.begin_after(turns);
            self.reads(said);
        } else if step["did_not_go_on"] == true {
            self.before.extend(self.today.did_not_go_on());
            if !self.client.in_turn() {
                let ticked = self.client.tick(self.now_ms + GOES_ON_WITHIN_MS);
                self.after.extend(ticked.into_iter().filter(is_no_repeat));
            }
        } else if let Some(planned) = step.get("plans") {
            self.plans(planned);
        } else if let Some(jobs) = step.get("on_disk") {
            self.finds_on_disk(jobs);
        } else if let Some(now_ms) = step["late"].as_u64() {
            self.now_ms = self.now_ms.max(now_ms);
            self.before.extend(self.today.forget_what_is_late(now_ms));
            let said = self.adapter.tick(now_ms);
            self.reads(said);
        }
    }

    fn recorded(&mut self, line: &Value, asked: &mut Vec<(String, u64)>) {
        self.passes(BEGAN_MS + line["at_ms"].as_u64().unwrap());
        let params = &line["params"];
        match line["says"].as_str() {
            Some("message") => return self.message(&params["message"], self.now_ms),
            Some("title") => {
                let title = params["title"].as_str().unwrap().to_owned();
                self.before.push(Output::Title(title.clone()));
                let said = self.adapter.title(title);
                self.reads(said);
            }
            Some("wake_ups") => self.plans(&params["wake_ups"]),
            Some("on_disk") => self.finds_on_disk(&params["wake_ups"]),
            Some("closed") if self.today.in_turn() => {
                let error = params["error"].as_str().unwrap_or("stopped").to_owned();
                self.before.push(Output::CutOff(error.clone()));
                if self.client.in_turn() {
                    self.after.push(Output::CutOff(error));
                }
            }
            _ => {}
        }
        match line["calls"].as_str() {
            Some("send" | "steer") => {
                let handover = params["handover"].as_str().unwrap();
                self.hands(handover);
                asked.push((handover.to_owned(), self.today.turns()));
            }
            Some("give_back") => {
                let handover = params["handover"].as_str().unwrap();
                asked.push((handover.to_owned(), 0));
            }
            Some("interrupt") => self.interrupts(),
            _ => {}
        }
        match line["answers"].as_str() {
            Some("send") => {
                let (_, turns) = asked.remove(0);
                self.before.extend(self.today.begin_after(turns));
                let said = self.adapter.begin_after(turns);
                self.reads(said);
            }
            Some("steer") => {
                let (_, turns) = asked.remove(0);
                if !self.adapter.in_turn() {
                    let _ = turns;
                }
            }
            Some("give_back") => {
                let (handover, _) = asked.remove(0);
                if line["result"]["is_back"] == true {
                    self.today.didnt_get(&handover);
                    let withdrawn = self.client.withdraws(&handover);
                    let said = self.adapter.gave_back(&handover);
                    self.reads(said);
                    drop(withdrawn);
                }
            }
            _ => {}
        }
    }
}

pub struct Compared {
    pub before: Vec<Output>,
    pub after: Vec<Output>,
    pub rests: [Vec<Rest>; 2],
}

pub fn compare(case: &Case, without: &str) -> Compared {
    let start = json!({"session": "11111111-2222-4333-8444-555555555555"});
    let mut both = Both::new(
        if case.is_recorded {
            &start
        } else {
            &Value::Null
        },
        without,
    );
    let (mut before, mut after) = (vec![], vec![]);
    let mut rests: [Vec<Rest>; 2] = Default::default();
    let mut asked = vec![];
    for step in &case.steps {
        if !case.is_recorded {
            match step.get("new") {
                Some(new) => both = Both::new(new, without),
                None => both.step(step),
            }
            continue;
        }
        let has_begun = !both.before.is_empty();
        if step["calls"] == "start" && has_begun {
            let new = json!({"session": start["session"], "counted": both.counted,
                "has_no_plans": both.has_no_plans});
            let next = Both::new(&new, without);
            let mut last = std::mem::replace(&mut both, next);
            before.append(&mut last.before);
            after.append(&mut last.after);
            for (all, its) in rests.iter_mut().zip(&mut last.rests) {
                all.append(its);
            }
            continue;
        }
        both.recorded(step, &mut asked);
    }
    if case.is_recorded {
        both.passes(both.now_ms + 10_000);
    }
    before.append(&mut both.before);
    after.append(&mut both.after);
    for (all, its) in rests.iter_mut().zip(&mut both.rests) {
        all.append(its);
    }
    Compared {
        before,
        after,
        rests,
    }
}

fn over_the_wire(message: Message, without: &str) -> Option<Message> {
    let notification = match message {
        Message::Response { id, result } => {
            let result = match *result {
                Ok(AgentResponse::PromptResponse(response)) => {
                    let text = serde_json::to_string(&response).unwrap();
                    let response: PromptResponse = serde_json::from_str(&text).unwrap();
                    Ok(AgentResponse::PromptResponse(Box::new(response)))
                }
                Err(error) => {
                    let text = serde_json::to_string(&error).unwrap();
                    Err(serde_json::from_str::<Error>(&text).unwrap())
                }
                other => other,
            };
            let result = Box::new(result);
            return Some(Message::Response { id, result });
        }
        Message::Notification(notification) => *notification,
    };
    let notification = match notification {
        AgentNotification::UpdateSessionNotification(news) => {
            let news = leave_out(serde_json::to_value(&news).unwrap(), without)?;
            let news: UpdateSessionNotification = serde_json::from_str(&news.to_string()).unwrap();
            AgentNotification::UpdateSessionNotification(Box::new(news))
        }
        AgentNotification::QuotaStatusUpdateNotification(quota) => {
            let text = serde_json::to_string(&quota).unwrap();
            let quota: QuotaStatusUpdateNotification = serde_json::from_str(&text).unwrap();
            AgentNotification::QuotaStatusUpdateNotification(Box::new(quota))
        }
        other => other,
    };
    Some(Message::Notification(Box::new(notification)))
}

fn leave_out(mut value: Value, without: &str) -> Option<Value> {
    if without.is_empty() {
        return Some(value);
    }
    let is_it = |key: &str| value[key] == without;
    if is_it("sessionUpdate") || is_it("type") || value["update"]["sessionUpdate"] == without {
        return None;
    }
    match &mut value {
        Value::Object(fields) => {
            fields.remove(without);
            for (_, field) in fields.iter_mut() {
                *field = leave_out(field.take(), without).unwrap_or(Value::Null);
            }
        }
        Value::Array(items) => {
            let kept = items.drain(..).filter_map(|item| leave_out(item, without));
            *items = kept.collect();
        }
        _ => {}
    }
    Some(value)
}
