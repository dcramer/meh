use crate::{
    form::to_elicitation,
    quirks::{Quirks, SelfStartedTurns, SteerReadPoint},
    updates::Updates,
};
use agent_client_protocol_schema::v2::{
    AgentNotification, AgentRequest, AgentResponse, ClientResponse, ElicitationAction, Error,
    ErrorCode, IdleStateUpdate, PromptResponse, RequestId, RequiresActionStateUpdate,
    RunningStateUpdate, SessionUpdate, StateUpdate, StopReason, UpdateSessionNotification,
};
use meh_acp::protocol as acp;
use meh_acp_client::{FromAgent, Message};
use meh_acp_extensions::{AnswerSettled, InferredReceipt, MetaExtension, UpdateExtension};
use meh_harness::{
    Capabilities, NotSent,
    elicitation::{FormRequest, accept_result, cancel_result, decline_result, parse_form_request},
    now_ms,
    rpc::{INTERNAL, INVALID_PARAMS, Incoming, Peer, RpcError},
};
use serde_json::{Map, Value, json};
use std::{collections::VecDeque, path::PathBuf, time::Duration};
use tokio::{sync::mpsc, time::Instant};

const IGNORED_AFTER_STOP: Duration = Duration::from_secs(2);

struct Prompt {
    asked: u64,
    request: i64,
    key: String,
    is_first: bool,
    is_read: bool,
}

struct Question {
    id: i64,
    request: Value,
    tool_call: Option<String>,
}

struct Answered {
    question: i64,
    tool_call: Option<String>,
}

pub struct Turns {
    peer: Peer,
    session: String,
    name: String,
    capabilities: Capabilities,
    has_forms: bool,
    approves_tools: bool,
    can_say_what_it_heard: bool,
    read_point: Box<dyn SteerReadPoint>,
    self_started: Option<Box<dyn SelfStartedTurns>>,
    updates: Updates,
    prompts: Vec<Prompt>,
    deferred: Vec<(i64, String)>,
    questions: VecDeque<Question>,
    answered: Vec<Answered>,
    last_question: i64,
    asked_ms: u64,
    takes_no_more: bool,
    was_stopped: bool,
    is_preparing: bool,
    has_started_itself: bool,
    was_adopted: bool,
    deadline: Option<Instant>,
    ignored_until: Option<Instant>,
    stream: mpsc::UnboundedSender<FromAgent>,
}

fn not_running() -> NotSent {
    NotSent::Refused("nothing is running".to_owned())
}

impl Turns {
    pub fn new(
        peer: Peer,
        session: String,
        folder: PathBuf,
        quirks: Quirks,
        stream: mpsc::UnboundedSender<FromAgent>,
    ) -> Self {
        Self {
            peer,
            session,
            name: quirks.name,
            capabilities: quirks.capabilities,
            has_forms: quirks.has_forms,
            approves_tools: quirks.approves_tools,
            can_say_what_it_heard: quirks.can_say_what_it_heard,
            read_point: quirks.steer_read_point,
            self_started: quirks.self_started_turns,
            updates: Updates::new(folder, quirks.tools, quirks.parse_pause_ms),
            prompts: vec![],
            deferred: vec![],
            questions: VecDeque::new(),
            answered: vec![],
            last_question: 0,
            asked_ms: 0,
            takes_no_more: false,
            was_stopped: false,
            is_preparing: false,
            has_started_itself: false,
            was_adopted: false,
            deadline: None,
            ignored_until: None,
            stream,
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn is_steerable(&self) -> bool {
        self.in_turn() && !self.was_stopped
    }

    pub fn keeps_running(&self) -> bool {
        self.self_started
            .as_ref()
            .is_some_and(|turns| turns.keeps_running())
    }

    fn in_turn(&self) -> bool {
        !self.prompts.is_empty() || self.has_started_itself
    }

    fn is_ignoring(&self) -> bool {
        self.ignored_until
            .is_some_and(|until| Instant::now() < until)
    }

    fn tell(&self, update: SessionUpdate) {
        let news = UpdateSessionNotification::new(self.session.clone(), update);
        let news = AgentNotification::UpdateSessionNotification(Box::new(news));
        let news = FromAgent::Message(Message::Notification(Box::new(news)));
        let _ = self.stream.send(news);
    }

    fn tell_state(&self, state: StateUpdate) {
        self.tell(SessionUpdate::StateUpdate(state));
    }

    fn tell_running(&self) {
        self.tell_state(StateUpdate::Running(RunningStateUpdate::new()));
    }

    fn tell_updates(&mut self) {
        for update in self.updates.take() {
            self.tell(update);
        }
    }

    fn respond(&self, id: i64, result: Result<AgentResponse, Error>) {
        let result = Box::new(result);
        let response = FromAgent::Message(Message::Response { id, result });
        let _ = self.stream.send(response);
    }

    fn tell_read(&self, prompts: impl IntoIterator<Item = (i64, String)>) {
        for (id, key) in prompts {
            let receipt = InferredReceipt {
                can_be_checked: self.can_say_what_it_heard,
            };
            let response = PromptResponse::new(key).meta(receipt.to_meta());
            self.respond(id, Ok(AgentResponse::PromptResponse(Box::new(response))));
        }
    }

    fn tell_unread(&self, prompts: impl IntoIterator<Item = (i64, String)>) {
        for (id, _) in prompts {
            let why = format!("{} didn't read it", self.name);
            self.respond(id, Err(Error::new(ErrorCode::InternalError.into(), why)));
        }
    }

    pub fn steer_was_injected(&self, request: i64, key: String) {
        let response = PromptResponse::new(key);
        let response = AgentResponse::PromptResponse(Box::new(response));
        self.respond(request, Ok(response));
    }

    fn tell_steering(&self, is_open: bool) {
        let capabilities = Capabilities {
            steer: is_open && self.capabilities.steer,
            ..self.capabilities
        };
        let _ = self.stream.send(FromAgent::Capabilities(capabilities));
    }

    pub fn prepares(&mut self, is_preparing: bool) {
        self.is_preparing = is_preparing;
    }

    pub fn begins(&mut self, request: i64, key: String, prompt: Value) -> Result<(), NotSent> {
        if !std::mem::take(&mut self.is_preparing) {
            return Err(NotSent::Stopped);
        }
        self.was_stopped = false;
        self.ignored_until = None;
        self.was_adopted = false;
        self.asked_ms = now_ms();
        self.prompt(request, key, prompt, true)?;
        let is_running = self.has_started_itself;
        self.stops_running_itself();
        if !is_running {
            self.tell_running();
        }
        Ok(())
    }

    pub fn steers(&mut self, request: i64, key: String, prompt: Value) -> Result<(), NotSent> {
        if !self.is_steerable() {
            return Err(not_running());
        }
        let is_adopted = self.has_started_itself && self.prompts.is_empty();
        self.prompt(request, key, prompt, false)?;
        self.was_adopted |= is_adopted;
        self.stops_running_itself();
        Ok(())
    }

    fn prompt(
        &mut self,
        request: i64,
        key: String,
        prompt: Value,
        is_first: bool,
    ) -> Result<(), NotSent> {
        let asked = json!({"sessionId": self.session, "prompt": prompt});
        let asked = self.peer.request_in_order("session/prompt", asked)?;
        if is_first {
            self.deferred.clear();
            self.read_point.prompt_started();
        } else {
            self.read_point.steer_sent(!self.has_waiting_steer());
        }
        self.prompts.push(Prompt {
            asked,
            request,
            key,
            is_first,
            is_read: false,
        });
        Ok(())
    }

    fn stops_running_itself(&mut self) {
        self.has_started_itself = false;
        self.deadline = None;
        if let Some(turns) = &mut self.self_started {
            turns.ended();
        }
    }

    pub fn interrupt(&mut self) -> Result<(), NotSent> {
        let was_preparing = std::mem::take(&mut self.is_preparing);
        if !self.in_turn() {
            return was_preparing.then_some(()).ok_or_else(not_running);
        }
        self.was_stopped = true;
        self.cancel_questions();
        let cancel = json!({"sessionId": self.session});
        let sent = self.peer.notify("session/cancel", cancel);
        self.finish_self_started();
        Ok(sent?)
    }

    pub fn answered(
        &mut self,
        id: &RequestId,
        result: Result<ClientResponse, Error>,
    ) -> Result<(), NotSent> {
        let is_it = |question: &Question| RequestId::Number(question.id) == *id;
        let Some(at) = self.questions.iter().position(is_it) else {
            return Ok(());
        };
        if self.peer.is_closed() {
            return Err(not_running());
        }
        let Some(question) = self.questions.remove(at) else {
            return Ok(());
        };
        let sent = self.peer.respond(question.request, to_v1_answer(result));
        sent.map_err(|_| not_running())?;
        self.answered.push(Answered {
            question: question.id,
            tool_call: question.tool_call,
        });
        if self.questions.is_empty()
            && self.has_started_itself
            && let Some(turns) = &mut self.self_started
        {
            turns.goes_on();
            self.waits_for_end();
        }
        Ok(())
    }

    fn cancel_questions(&mut self) {
        for question in self.questions.drain(..) {
            let _ = self.peer.respond(question.request, cancel_result());
        }
    }

    fn waits_for_end(&mut self) {
        let is_busy =
            !self.has_started_itself || !self.prompts.is_empty() || !self.questions.is_empty();
        let turns = self.self_started.as_ref().filter(|_| !is_busy);
        let after = turns.and_then(|turns| turns.settles_after());
        self.deadline = after.map(|after| Instant::now() + after);
    }

    fn starts_itself(&mut self, update: &Value, now_ms: u64) {
        self.has_started_itself = true;
        self.asked_ms = now_ms;
        self.read_point.prompt_started();
        self.works_by_itself(update);
        self.tell_running();
    }

    fn works_by_itself(&mut self, update: &Value) {
        if let Some(turns) = &mut self.self_started {
            turns.works(update);
        }
        self.waits_for_end();
    }

    fn has_waiting_steer(&self) -> bool {
        let is_waiting = |prompt: &Prompt| !prompt.is_first && !prompt.is_read;
        !self.deferred.is_empty() || self.prompts.iter().any(is_waiting)
    }

    fn is_mid_sentence(&self) -> bool {
        self.has_waiting_steer() && self.read_point.is_mid_sentence()
    }

    fn settles_answers(&mut self, update: &Value) -> Vec<Answered> {
        if self.answered.is_empty() || self.was_stopped {
            return vec![];
        }
        let is_over = update["sessionUpdate"] == "tool_call_update"
            && matches!(update["status"].as_str(), Some("completed" | "failed"));
        let its = update["toolCallId"].as_str().filter(|_| is_over);
        if its.is_none() && !acp::is_activity(update) {
            return vec![];
        }
        let is_settled = |answered: &mut Answered| answered.tool_call.as_deref() == its;
        self.answered.extract_if(.., is_settled).collect()
    }

    fn tell_settled(&self, answers: Vec<Answered>, was_taken: bool) {
        for answered in answers {
            let request = RequestId::Number(answered.question);
            self.tell(AnswerSettled { request, was_taken }.to_update());
        }
    }

    fn reads(&mut self, update: &Value) -> Vec<(i64, String)> {
        let mut read = vec![];
        if acp::is_activity(update)
            && let Some(first) = self.prompts.first_mut()
            && first.is_first
            && !first.is_read
        {
            first.is_read = true;
            read.push((first.request, first.key.clone()));
        }
        let is_reached = self.read_point.observe(update);
        let first = self.prompts.first();
        let is_first_read = first.is_none_or(|first| !first.is_first || first.is_read);
        if is_reached && is_first_read && self.has_waiting_steer() {
            read.append(&mut self.deferred);
            let waiting = self.prompts.iter_mut();
            for prompt in waiting.filter(|prompt| !prompt.is_first && !prompt.is_read) {
                prompt.is_read = true;
                read.push((prompt.request, prompt.key.clone()));
            }
            self.read_point.cleared();
        }
        read
    }

    pub fn handle(&mut self, message: Incoming) {
        match message {
            Incoming::Notification { method, params } => {
                if method == "session/update" && params["sessionId"] == self.session.as_str() {
                    self.update(&params["update"], now_ms());
                }
            }
            Incoming::Request { id, method, params } => self.requested(id, &method, &params),
            Incoming::Reply { id, result } => self.replied(id, result),
        }
    }

    fn update(&mut self, update: &Value, now_ms: u64) {
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        let has_prompt = !self.prompts.is_empty();
        if !self.in_turn()
            && (self.was_stopped || self.is_ignoring())
            && kind != "session_info_update"
        {
            return;
        }
        if let Some(turns) = &mut self.self_started {
            turns.sees(update, has_prompt);
            if !has_prompt && !self.has_started_itself && turns.starts_turn(update) {
                self.starts_itself(update, now_ms);
            } else if self.has_started_itself {
                self.works_by_itself(update);
            }
        }
        let settled = self.settles_answers(update);
        let has_settled = !settled.is_empty();
        let read = self.reads(update);
        if has_settled || !read.is_empty() {
            self.updates.finish_message();
            self.tell_updates();
            self.tell_settled(settled, true);
            if has_settled && self.answered.is_empty() && self.questions.is_empty() {
                self.tell_running();
            }
            self.tell_read(read);
        } else if kind == "usage_update" && self.is_mid_sentence() {
            return;
        }
        let is_named = || ["title", "name"].iter().any(|key| update[*key].is_string());
        if self.in_turn() {
            self.updates.begins(self.asked_ms);
        } else if self.self_started.is_some() && kind == "tool_call_update" && is_named() {
            self.updates.begins(now_ms);
        }
        self.updates.update(update, now_ms);
        let updates = self.updates.take();
        if self.self_started.is_some()
            && !self.in_turn()
            && !self.was_stopped
            && !self.is_ignoring()
            && updates.iter().any(is_work)
        {
            self.starts_itself(update, now_ms);
        }
        for update in updates {
            self.tell(update);
        }
    }

    pub fn finish_self_started(&mut self) {
        if !self.has_started_itself || !self.prompts.is_empty() {
            return;
        }
        self.stops_running_itself();
        self.read_point.cleared();
        let was_stopped = std::mem::take(&mut self.was_stopped);
        if was_stopped {
            self.ignored_until = Some(Instant::now() + IGNORED_AFTER_STOP);
            self.cancel_questions();
        }
        self.finish(was_stopped, !was_stopped, vec![], vec![]);
    }

    fn finish(
        &mut self,
        was_stopped: bool,
        ended_cleanly: bool,
        read: Vec<(i64, String)>,
        unread: Vec<(i64, String)>,
    ) {
        if std::mem::take(&mut self.takes_no_more) {
            self.tell_steering(true);
        }
        let reason = self.updates.finish(was_stopped, now_ms());
        self.tell_updates();
        let answered = std::mem::take(&mut self.answered);
        self.tell_settled(answered, ended_cleanly);
        self.tell_read(read);
        let waits_for_you = waits_for_you(&reason);
        let (unread, unread_after_pause) = match waits_for_you {
            true => (vec![], unread),
            false => (unread, vec![]),
        };
        self.tell_unread(unread);
        self.tell_state(StateUpdate::Idle(
            IdleStateUpdate::new().stop_reason(reason),
        ));
        self.tell_unread(unread_after_pause);
    }

    fn replied(&mut self, id: u64, result: Result<Value, RpcError>) {
        let Some(at) = self.prompts.iter().position(|prompt| prompt.asked == id) else {
            return;
        };
        if matches!(result, Err(RpcError::Closed | RpcError::Unanswered)) {
            return;
        }
        let prompt = self.prompts.remove(at);
        let is_busy = !prompt.is_first
            && !prompt.is_read
            && matches!(result, Err(RpcError::Refused(INTERNAL, ..)));
        let was_cancelled = matches!(&result, Ok(reply) if reply["stopReason"] == "cancelled");
        let has_ended_cleanly = result.is_ok() && !self.was_stopped && !was_cancelled;
        let answers_a_steer = self.prompts.iter().any(|prompt| prompt.is_read);
        if prompt.is_first && result.is_ok() && !was_cancelled && !answers_a_steer {
            self.read_point.prompt_ended();
        }
        let (mut read, mut unread) = (vec![], vec![]);
        if !prompt.is_read {
            let its = (prompt.request, prompt.key);
            let is_dropped =
                result.is_err() || !prompt.is_first && (self.was_stopped || was_cancelled);
            let is_waiting =
                !prompt.is_first && !self.prompts.is_empty() && !self.read_point.is_reached();
            match (is_dropped, is_waiting) {
                (true, _) => unread.push(its),
                (_, true) => self.deferred.push(its),
                _ => read.push(its),
            }
        }
        let is_last = self.prompts.is_empty();
        let returns_to_itself = is_last && is_busy && self.was_adopted && !self.was_stopped;
        let may_go_on = self.read_point.is_generating() || self.is_mid_sentence();
        if (is_last && !returns_to_itself) || !read.is_empty() || !may_go_on {
            self.updates.finish_message();
            self.tell_updates();
        }
        if is_busy && !std::mem::replace(&mut self.takes_no_more, true) {
            self.tell_steering(false);
        }
        if !self.has_waiting_steer() {
            self.read_point.cleared();
        }
        if !is_busy {
            self.updates.reply(result);
        }
        if !is_last || returns_to_itself {
            if returns_to_itself {
                self.was_adopted = false;
                self.has_started_itself = true;
                if let Some(turns) = &mut self.self_started {
                    turns.goes_on();
                }
                self.waits_for_end();
            }
            if prompt.is_first && !has_ended_cleanly {
                let answered = std::mem::take(&mut self.answered);
                self.tell_settled(answered, false);
            }
            self.tell_read(read);
            self.tell_unread(unread);
            return;
        }
        let was_adopted = std::mem::take(&mut self.was_adopted);
        let was_stopped = std::mem::take(&mut self.was_stopped);
        if was_adopted && was_stopped {
            self.ignored_until = Some(Instant::now() + IGNORED_AFTER_STOP);
        }
        self.cancel_questions();
        let deferred = std::mem::take(&mut self.deferred);
        match was_stopped || was_cancelled {
            true => unread.splice(0..0, deferred),
            false => read.splice(0..0, deferred),
        };
        self.read_point.cleared();
        self.finish(was_stopped, has_ended_cleanly, read, unread);
    }

    fn requested(&mut self, id: Value, method: &str, params: &Value) {
        if method != "elicitation/create" || !self.has_forms {
            let is_active = self.in_turn() || self.self_started.is_some();
            let allows = self.approves_tools && is_active && !self.was_stopped;
            acp::respond_permission(&self.peer, id, method, params, allows);
            return;
        }
        let is_its = params["sessionId"].is_null() || params["sessionId"] == self.session.as_str();
        if !is_its {
            let _ = self.peer.fail(id, INVALID_PARAMS, "unknown session");
            return;
        }
        if !self.is_steerable() {
            let _ = self.peer.respond(id, cancel_result());
            return;
        }
        let form = parse_form_request(params);
        if form == FormRequest::UnsupportedMode {
            let why = "unsupported elicitation mode";
            let _ = self.peer.fail(id, INVALID_PARAMS, why);
            return;
        }
        let asked = to_elicitation(&self.session, params);
        let asked = asked.filter(|_| matches!(form, FormRequest::Form(_)));
        let Some(asked) = asked else {
            let _ = self.peer.respond(id, decline_result());
            return;
        };
        let tool_call = params["toolCallId"].as_str().map(str::to_owned);
        if let Some(call) = &tool_call {
            self.updates.tools.elicits(call);
        }
        self.updates.finish_message();
        self.tell_updates();
        self.last_question += 1;
        self.questions.push_back(Question {
            id: self.last_question,
            request: id,
            tool_call,
        });
        self.deadline = None;
        self.tell_state(StateUpdate::RequiresAction(RequiresActionStateUpdate::new()));
        let request = AgentRequest::CreateElicitationRequest(Box::new(asked));
        let _ = self.stream.send(FromAgent::Message(Message::Request {
            id: RequestId::Number(self.last_question),
            request: Box::new(request),
        }));
    }

    pub fn closes(&mut self) {
        self.questions.clear();
        let answered = std::mem::take(&mut self.answered);
        self.tell_settled(answered, false);
        if self.in_turn() {
            self.prompts.clear();
            self.stops_running_itself();
            if self.was_stopped {
                self.takes_no_more = false;
                self.finish(true, false, vec![], vec![]);
            } else {
                self.updates.is_gone(now_ms());
                self.tell_updates();
            }
        }
        let why = format!("{} stopped unexpectedly", self.name);
        let _ = self.stream.send(FromAgent::Closed(Some(why)));
    }
}

fn waits_for_you(reason: &StopReason) -> bool {
    let StopReason::Error(failed) = reason else {
        return false;
    };
    let code = failed.error.as_ref().map(|error| error.code);
    matches!(
        code,
        Some(ErrorCode::AuthRequired | ErrorCode::QuotaExceeded)
    )
}

fn is_work(update: &SessionUpdate) -> bool {
    matches!(
        update,
        SessionUpdate::AgentMessage(_)
            | SessionUpdate::AgentMessageChunk(_)
            | SessionUpdate::AgentThoughtChunk(_)
            | SessionUpdate::ToolCallUpdate(_)
            | SessionUpdate::PlanUpdate(_)
    )
}

fn to_v1_answer(result: Result<ClientResponse, Error>) -> Value {
    let Ok(ClientResponse::CreateElicitationResponse(response)) = result else {
        return cancel_result();
    };
    match response.action {
        ElicitationAction::Accept(accepted) => {
            let content = accepted.content.unwrap_or_default().into_iter();
            let content = content.map(|(key, value)| (key, json!(value)));
            accept_result(content.collect::<Map<_, _>>())
        }
        ElicitationAction::Decline => decline_result(),
        _ => cancel_result(),
    }
}
