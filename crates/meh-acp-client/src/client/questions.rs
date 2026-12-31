use agent_client_protocol_schema::{
    IndexMap,
    v2::{
        AgentRequest, ClientResponse, CreateElicitationRequest, CreateElicitationResponse,
        ElicitationAcceptAction, ElicitationAction, ElicitationContentValue, Error, ErrorCode,
        RequestId,
    },
};
use meh_acp_extensions::{AgentQuestion, MetaExtension};
use meh_harness::{
    NotSent, Output,
    elicitation::{FormRequest, FormState, FormStep, parse_form_request},
    now_ms,
};
use meh_proto::{event::EventKind, id::QuestionId};
use serde_json::{Map, Value};
use std::collections::VecDeque;

pub type Reply = (RequestId, Result<ClientResponse, Error>);

struct Pending {
    request: RequestId,
    form: FormState,
    is_from_agent: bool,
    handovers: Vec<String>,
}

struct Submitted {
    request: RequestId,
    handovers: Vec<String>,
}

#[derive(Default)]
pub struct Questions {
    pending: VecDeque<Pending>,
    current: Option<QuestionId>,
    last_ms: u64,
    submitted: Vec<Submitted>,
    is_interrupting: bool,
    replies: Vec<Reply>,
}

impl Questions {
    pub fn is_asking(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn take_replies(&mut self) -> Vec<Reply> {
        std::mem::take(&mut self.replies)
    }

    pub fn requested(&mut self, id: RequestId, request: AgentRequest) -> Vec<Output> {
        let AgentRequest::CreateElicitationRequest(request) = request else {
            self.replies.push((id, Err(Error::method_not_found())));
            return vec![];
        };
        let Some(form) = form(&request) else {
            self.replies
                .push((id, Ok(respond(ElicitationAction::Decline))));
            return vec![];
        };
        let asked = AgentQuestion::from_meta(request.meta.as_ref());
        if asked.as_ref().is_some_and(|asked| !asked.waits) {
            self.replies
                .push((id, Ok(respond(ElicitationAction::Cancel))));
            let question = self.next_id();
            let asked = form.current_asked(question);
            return asked.map(without_waiting).into_iter().collect();
        }
        self.pending.push_back(Pending {
            request: id,
            form,
            is_from_agent: asked.is_some(),
            handovers: vec![],
        });
        self.ask_next().into_iter().collect()
    }

    pub fn cancelled(&mut self, request: &RequestId) -> Vec<Output> {
        let is_it = |pending: &Pending| pending.request == *request;
        let Some(at) = self.pending.iter().position(is_it) else {
            return vec![];
        };
        let mut out = vec![];
        if let Some(pending) = self.pending.remove(at) {
            out.extend(pending.handovers.into_iter().map(Output::Dropped));
            self.gives_up(pending.request);
        }
        if at == 0 {
            out.extend(self.withdraw());
        }
        out.extend(self.ask_next());
        out
    }

    pub fn answer(
        &mut self,
        question: QuestionId,
        text: &str,
        is_dismissed: bool,
    ) -> Result<Vec<Output>, NotSent> {
        let is_open = self.current == Some(question);
        let Some(mut pending) = self.pending.pop_front_if(|_| is_open) else {
            let why = "that question was already answered or withdrawn";
            return Err(NotSent::Refused(why.to_owned()));
        };
        self.current = None;
        let mut out = vec![];
        let action = if is_dismissed && !pending.is_from_agent {
            out.extend(pending.handovers.drain(..).map(Output::Dropped));
            Some(ElicitationAction::Decline)
        } else {
            match pending.form.answer(text) {
                FormStep::Retry(_) => {
                    out.push(heard(question.to_string()));
                    self.pending.push_front(pending);
                    out.extend(self.ask_next());
                    return Ok(out);
                }
                FormStep::Next => None,
                FormStep::Complete(content) => Some(accept(content)),
            }
        };
        pending.handovers.push(question.to_string());
        match action {
            Some(action) => {
                let request = pending.request.clone();
                self.replies.push((request, Ok(respond(action))));
                self.submitted.push(Submitted {
                    request: pending.request,
                    handovers: pending.handovers,
                });
            }
            None => self.pending.push_front(pending),
        }
        out.extend(self.ask_next());
        Ok(out)
    }

    pub fn settled(&mut self, request: &RequestId, was_taken: bool) -> Vec<Output> {
        let is_it = |submitted: &mut Submitted| submitted.request == *request;
        let lost = self.submitted.extract_if(.., is_it);
        let handovers = lost.flat_map(|submitted| submitted.handovers);
        let settle = if was_taken { heard } else { Output::Dropped };
        handovers.map(settle).collect()
    }

    pub fn went_on(&mut self) -> Vec<Output> {
        let submitted = self.submitted.drain(..);
        let handovers = submitted.flat_map(|submitted| submitted.handovers);
        handovers.map(heard).collect()
    }

    pub fn interrupting(&mut self) {
        self.is_interrupting = true;
    }

    pub fn was_interrupted(&mut self, is_delivered: bool) -> Vec<Output> {
        if !self.is_interrupting {
            return vec![];
        }
        if is_delivered {
            let out = self.ended();
            self.is_interrupting = true;
            return out;
        }
        self.is_interrupting = false;
        self.ask_next().into_iter().collect()
    }

    pub fn ended(&mut self) -> Vec<Output> {
        self.is_interrupting = false;
        let mut out: Vec<_> = self.withdraw().into_iter().collect();
        for pending in std::mem::take(&mut self.pending) {
            out.extend(pending.handovers.into_iter().map(Output::Dropped));
            self.gives_up(pending.request);
        }
        let submitted = self.submitted.drain(..);
        let handovers = submitted.flat_map(|submitted| submitted.handovers);
        out.extend(handovers.map(Output::Dropped));
        out
    }

    fn gives_up(&mut self, request: RequestId) {
        let error = Error::new(ErrorCode::RequestCancelled.into(), "Request cancelled");
        self.replies.push((request, Err(error)));
    }

    fn withdraw(&mut self) -> Option<Output> {
        let id = self.current.take()?;
        Some(Output::Event(EventKind::QuestionWithdrawn {
            id,
            question: String::new(),
            dismissed: false,
        }))
    }

    fn next_id(&mut self) -> QuestionId {
        self.last_ms = now_ms().max(self.last_ms.saturating_add(1));
        QuestionId::made_at(self.last_ms)
    }

    fn ask_next(&mut self) -> Option<Output> {
        if self.current.is_some() || self.is_interrupting {
            return None;
        }
        let id = self.next_id();
        let pending = self.pending.front()?;
        let asked = pending.form.current_asked(id)?;
        self.current = Some(id);
        Some(match pending.is_from_agent {
            true => Output::Event(asked),
            false => Output::FormQuestion(asked),
        })
    }
}

fn form(request: &CreateElicitationRequest) -> Option<FormState> {
    match parse_form_request(&serde_json::to_value(request).ok()?) {
        FormRequest::Form(fields) => Some(FormState::new(fields)),
        FormRequest::Decline | FormRequest::UnsupportedMode => None,
    }
}

fn without_waiting(mut asked: EventKind) -> Output {
    if let EventKind::Asked { blocks, .. } = &mut asked {
        *blocks = false;
    }
    Output::Event(asked)
}

fn heard(handover: String) -> Output {
    Output::Heard {
        handover,
        is_saved: true,
    }
}

fn accept(content: Map<String, Value>) -> ElicitationAction {
    let content = content.into_iter().filter_map(|(key, value)| {
        let value: ElicitationContentValue = serde_json::from_value(value).ok()?;
        Some((key, value))
    });
    ElicitationAcceptAction::new()
        .content(content.collect::<IndexMap<_, _>>())
        .into()
}

fn respond(action: ElicitationAction) -> ClientResponse {
    ClientResponse::CreateElicitationResponse(Box::new(CreateElicitationResponse::new(action)))
}
