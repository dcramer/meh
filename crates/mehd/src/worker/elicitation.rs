use super::{Command, Shared, Worker};
use crate::now_ms;
use meh_harness::elicitation::{
    FormField, FormRequest, cancel_result, decline_result, parse_form_request,
};
use meh_link::api::gateway_rpc::Elicit;
use meh_proto::id::{QuestionId, ThreadId};
use serde_json::{Map, Value};
use std::{collections::VecDeque, sync::Arc};
use tokio::sync::{oneshot, watch};

pub(crate) struct ConnectorCall {
    pub id: QuestionId,
    thread: ThreadId,
    shared: Arc<Shared>,
    cancelled: watch::Receiver<u64>,
}

impl ConnectorCall {
    pub async fn cancelled(&mut self) {
        while self.cancelled.changed().await.is_ok() {}
    }
}

impl Drop for ConnectorCall {
    fn drop(&mut self) {
        self.shared
            .connector_calls
            .lock()
            .unwrap()
            .remove(&(self.thread, self.id));
    }
}

pub(super) struct Form {
    pub call: QuestionId,
    pub sequence: Option<u64>,
    pub fields: VecDeque<FormField>,
    pub error: Option<meh_harness::elicitation::AnswerError>,
    pub content: Map<String, Value>,
    pub reply: oneshot::Sender<Value>,
}

impl Worker {
    pub(crate) fn connector_call(&self, thread: ThreadId) -> ConnectorCall {
        let id = QuestionId::made_at(now_ms());
        let (cancel, cancelled) = watch::channel(0);
        self.shared
            .connector_calls
            .lock()
            .unwrap()
            .insert((thread, id), cancel);
        ConnectorCall {
            id,
            thread,
            shared: self.shared.clone(),
            cancelled,
        }
    }

    pub(crate) fn cancel_elicitation(
        &self,
        request: meh_link::api::gateway_rpc::CancelElicitation,
    ) {
        let calls = self.shared.connector_calls.lock().unwrap();
        if let Some(cancel) = calls.get(&(request.thread, request.call)) {
            cancel.send_modify(|last| *last = (*last).max(request.sequence));
        }
    }

    pub(crate) async fn elicit(
        &self,
        Elicit {
            sequence,
            thread,
            call,
            params,
        }: Elicit,
    ) -> Value {
        if self.is_unattended(thread) {
            return decline_result();
        }
        let Some(mut cancelled) = self
            .shared
            .connector_calls
            .lock()
            .unwrap()
            .get(&(thread, call))
            .map(watch::Sender::subscribe)
        else {
            return cancel_result();
        };
        let withdrawn = |last: &u64| sequence.is_some_and(|seq| seq <= *last);
        if withdrawn(&cancelled.borrow()) {
            return cancel_result();
        }
        let FormRequest::Form(fields) = parse_form_request(&params) else {
            return decline_result();
        };
        let (reply, answer) = oneshot::channel();
        let form = Form {
            call,
            sequence,
            error: None,
            fields: fields.into(),
            content: Map::new(),
            reply,
        };
        let ask = async {
            if self.ask(thread, Command::Elicit(form)).await.is_err() {
                return cancel_result();
            }
            answer.await.unwrap_or_else(|_| cancel_result())
        };
        tokio::select! {
            biased;
            result = ask => result,
            _ = cancelled.wait_for(withdrawn) => cancel_result(),
        }
    }
}
