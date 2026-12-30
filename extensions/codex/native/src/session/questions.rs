use super::{Result, SessionError};
use meh_harness::{
    Output,
    elicitation::{
        FormRequest, FormState, FormStep, accept_result, cancel_result, decline_result,
        parse_form_request,
    },
    now_ms,
    rpc::Peer,
};
use meh_proto::{event::EventKind, id::QuestionId};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use tokio::sync::mpsc::UnboundedSender;

pub(super) enum Fields {
    UserInput(VecDeque<Value>),
    Form(FormState),
}

pub(super) fn form(params: &Value, active: bool) -> std::result::Result<Fields, Value> {
    match parse_form_request(params) {
        FormRequest::Decline | FormRequest::UnsupportedMode => Err(form_reply(decline_result())),
        FormRequest::Form(_) if !active => Err(form_reply(cancel_result())),
        FormRequest::Form(fields) => Ok(Fields::Form(FormState::new(fields))),
    }
}

fn form_reply(mut result: Value) -> Value {
    result["_meta"] = Value::Null;
    if result.get("content").is_none() {
        result["content"] = Value::Null;
    }
    result
}

struct Pending {
    request: Value,
    fields: Fields,
    answers: Map<String, Value>,
    handovers: Vec<String>,
}

struct Submitted {
    request: Value,
    user_input: bool,
    handovers: Vec<String>,
}

#[derive(Default)]
pub(super) struct Questions {
    pending: VecDeque<Pending>,
    current: Option<QuestionId>,
    last_ms: u64,
    in_flight: Vec<Submitted>,
}

impl Questions {
    pub(super) fn is_asking(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn enqueue(&mut self, request: Value, fields: Fields) {
        self.pending.push_back(Pending {
            request,
            fields,
            answers: Map::new(),
            handovers: Vec::new(),
        });
    }

    fn next_id(&mut self) -> QuestionId {
        self.last_ms = now_ms().max(self.last_ms.saturating_add(1));
        QuestionId::made_at(self.last_ms)
    }

    pub(super) fn ask_next(&mut self, outputs: &UnboundedSender<Output>) {
        if self.current.is_some() || self.pending.is_empty() {
            return;
        }
        let id = self.next_id();
        let event = match &self.pending[0].fields {
            Fields::UserInput(questions) => Output::Event(user_input(id, &questions[0])),
            Fields::Form(form) => Output::FormQuestion(form.current_asked(id).unwrap()),
        };
        self.current = Some(id);
        let _ = outputs.send(event);
    }

    pub(super) fn respond(
        &mut self,
        peer: &Peer,
        outputs: &UnboundedSender<Output>,
        question: QuestionId,
        text: &str,
        dismissed: bool,
    ) -> Result<()> {
        if self.current != Some(question) {
            return Err(SessionError::NoQuestion);
        }
        if peer.is_closed() {
            return Err(SessionError::NotRunning);
        }
        self.current = None;
        let mut pending = self.pending.pop_front().unwrap();
        let reply = match &mut pending.fields {
            Fields::UserInput(questions) => {
                let name = questions[0]["id"].as_str().unwrap_or_default().to_owned();
                pending.answers.insert(name, json!({"answers": [text]}));
                questions.pop_front();
                questions
                    .is_empty()
                    .then(|| json!({"answers": pending.answers}))
            }
            Fields::Form(_) if dismissed => {
                settle(outputs, std::mem::take(&mut pending.handovers), false);
                Some(form_reply(decline_result()))
            }
            Fields::Form(form) => match form.answer(text) {
                FormStep::Retry(_) => {
                    let retry = self.next_id();
                    let _ = outputs.send(heard(question.to_string()));
                    let _ = outputs.send(Output::FormQuestion(form.current_asked(retry).unwrap()));
                    self.current = Some(retry);
                    self.pending.push_front(pending);
                    return Ok(());
                }
                FormStep::Next => None,
                FormStep::Complete(content) => Some(form_reply(accept_result(content))),
            },
        };
        if let Some(reply) = reply {
            if peer.respond(pending.request.clone(), reply).is_err() {
                settle(outputs, pending.handovers, false);
                return Err(SessionError::NotRunning);
            }
            pending.handovers.push(question.to_string());
            self.in_flight.push(Submitted {
                request: pending.request,
                user_input: matches!(pending.fields, Fields::UserInput(_)),
                handovers: pending.handovers,
            });
        } else {
            pending.handovers.push(question.to_string());
            self.pending.push_front(pending);
        }
        self.ask_next(outputs);
        Ok(())
    }

    pub(super) fn resolved(&mut self, request: &Value, outputs: &UnboundedSender<Output>) {
        if let Some(index) = self.pending.iter().position(|p| p.request == *request) {
            let pending = self.pending.remove(index).unwrap();
            settle(outputs, pending.handovers, false);
            if index == 0 {
                self.withdraw(outputs);
                self.ask_next(outputs);
            }
        }
        for submitted in self.in_flight.extract_if(.., |s| s.request == *request) {
            settle(outputs, submitted.handovers, true);
        }
    }

    pub(super) fn heard_user_input(&mut self, outputs: &UnboundedSender<Output>) {
        for submitted in self.in_flight.extract_if(.., |s| s.user_input) {
            settle(outputs, submitted.handovers, true);
        }
    }

    fn withdraw(&mut self, outputs: &UnboundedSender<Output>) {
        if let Some(id) = self.current.take() {
            let _ = outputs.send(Output::Event(EventKind::QuestionWithdrawn {
                id,
                question: String::new(),
                dismissed: false,
            }));
        }
    }

    pub(super) fn interrupt(&mut self, peer: &Peer, outputs: &UnboundedSender<Output>) {
        if matches!(
            self.pending.front().map(|p| &p.fields),
            Some(Fields::Form(_))
        ) {
            self.withdraw(outputs);
        }
        for pending in std::mem::take(&mut self.pending) {
            if matches!(pending.fields, Fields::Form(_)) {
                let _ = peer.respond(pending.request, form_reply(cancel_result()));
                settle(outputs, pending.handovers, false);
            } else {
                self.pending.push_back(pending);
            }
        }
        for submitted in self.in_flight.extract_if(.., |s| !s.user_input) {
            settle(outputs, submitted.handovers, false);
        }
    }

    pub(super) fn finish(&mut self, peer: &Peer, outputs: &UnboundedSender<Output>, clean: bool) {
        self.withdraw(outputs);
        for pending in self.pending.drain(..) {
            if matches!(pending.fields, Fields::Form(_)) {
                let _ = peer.respond(pending.request, form_reply(cancel_result()));
            }
            settle(outputs, pending.handovers, false);
        }
        for submitted in self.in_flight.drain(..) {
            settle(outputs, submitted.handovers, clean);
        }
    }
}

fn heard(handover: String) -> Output {
    Output::Heard {
        handover,
        is_saved: true,
    }
}

fn settle(outputs: &UnboundedSender<Output>, handovers: Vec<String>, clean: bool) {
    for handover in handovers {
        let _ = outputs.send(if clean {
            heard(handover)
        } else {
            Output::Dropped(handover)
        });
    }
}

fn user_input(id: QuestionId, question: &Value) -> EventKind {
    let choices: Vec<_> = question["options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| option["label"].as_str().map(str::to_owned))
        .collect();
    let pick = choices
        .iter()
        .position(|label| label.ends_with("(Recommended)"));
    let text = question["question"].as_str().unwrap_or_default().to_owned();
    EventKind::Asked {
        id,
        question: text,
        choices,
        pick,
        blocks: true,
        offer: None,
    }
}
