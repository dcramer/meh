use super::{Actor, Result, WorkerError};
use crate::{
    now_ms,
    store::{Change, Local},
    worker::elicitation::Form,
};
use meh_harness::elicitation::{FormStep, accept_result, decline_result};
use meh_proto::{event::EventKind, id::QuestionId};
use std::collections::VecDeque;

pub(super) async fn closed(forms: &mut VecDeque<Form>) {
    match forms.front_mut() {
        Some(form) => form.reply.closed().await,
        None => std::future::pending().await,
    }
}

impl Actor {
    pub(super) fn withdraw_orphan(&mut self) -> Result<()> {
        if self.local.elicitation.is_some() {
            let mut local = self.next_local();
            let mut change = Change::default();
            self.withdraw_form(&mut local, &mut change);
            change.local = Some(local);
            self.commit(change)?;
        }
        Ok(())
    }

    pub(super) fn withdraw_form(&self, local: &mut Local, change: &mut Change) {
        if let Some(id) = local.elicitation.take() {
            self.withdraw_field(id, change);
        }
    }

    pub(super) fn withdraw_field(&self, id: QuestionId, change: &mut Change) {
        if self.summary.question == Some(id) {
            let (question, _) = self.shared.asked(self.thread).unwrap_or_default();
            let next = std::mem::take(change);
            change.events.push(EventKind::QuestionWithdrawn {
                id,
                question,
                dismissed: false,
            });
            change.and(next);
        }
    }

    pub(super) fn cancel_calls(&mut self) {
        let mut calls = self.shared.connector_calls.lock().unwrap();
        self.forms.clear();
        calls.retain(|(thread, _), _| *thread != self.thread);
    }

    pub(super) fn cancel_forms(&mut self) {
        self.cancel_calls();
        self.hide_form();
    }

    fn hide_form(&mut self) {
        let mut local = self.next_local();
        if local.elicitation.is_some() {
            let mut change = Change::default();
            self.withdraw_form(&mut local, &mut change);
            change.local = Some(local);
            self.happened(change);
        }
    }

    pub(super) fn drop_form(&mut self) {
        self.forms.pop_front();
        self.hide_form();
    }

    fn call_is_active(&self, form: &Form) -> bool {
        !form.reply.is_closed()
            && self
                .shared
                .connector_calls
                .lock()
                .unwrap()
                .get(&(self.thread, form.call))
                .is_some_and(|cancelled| form.sequence.is_none_or(|seq| seq > *cancelled.borrow()))
    }

    pub(super) fn queue_form(&mut self, form: Form) {
        let local = self.next_local();
        if !self.is_at_work()
            || self.is_quitting
            || local.hold.is_stopping()
            || self.gives_way_by.is_some()
            || self.summary.archived.is_some()
            || !self.call_is_active(&form)
        {
            return;
        }
        self.forms.push_back(form);
    }

    pub(super) fn show_form(&mut self) {
        if self.forms.is_empty()
            || self.unsaved.is_some()
            || self.summary.asks_something()
            || self.native.is_some()
            || !self.is_at_work()
        {
            return;
        }
        while self
            .forms
            .front()
            .is_some_and(|form| !self.call_is_active(form))
        {
            self.forms.pop_front();
        }
        let Some(form) = self.forms.front() else {
            return;
        };
        let id = QuestionId::made_at(now_ms());
        let Some(asked) = form.state.current_asked(id) else {
            return;
        };
        let mut local = self.next_local();
        local.elicitation = Some(id);
        let shown = self.commit(Change {
            events: vec![asked],
            local: Some(local),
            ..Change::default()
        });
        if let Err(error) = shown {
            if let WorkerError::Store(error) = error {
                self.report(&error);
            }
            self.forms.clear();
        }
    }

    pub(super) fn answer_form(&mut self, event: EventKind, answer: Option<&str>) -> Result<()> {
        self.write_unsaved()?;
        if self.local.elicitation.is_none()
            || self.local.elicitation != self.summary.question
            || self
                .forms
                .front()
                .is_none_or(|form| !self.call_is_active(form))
        {
            return Err(WorkerError::NotRunning);
        }
        let mut local = self.next_local();
        local.elicitation = None;
        self.commit(Change {
            events: vec![event],
            form_answers: self.local.elicitation.into_iter().collect(),
            local: Some(local),
            ..Change::default()
        })?;
        let mut form = self.forms.pop_front().unwrap();
        let Some(answer) = answer else {
            let _ = form.reply.send(decline_result());
            return Ok(());
        };
        match form.state.answer(answer) {
            FormStep::Retry(_) | FormStep::Next => self.forms.push_front(form),
            FormStep::Complete(content) => {
                let _ = form.reply.send(accept_result(content));
            }
        }
        Ok(())
    }
}
