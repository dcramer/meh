use super::Desk;
use crate::{
    words::say,
    worker::{Said, WorkerError},
};
use meh_link::{
    api::{StartThread, SuggestionAct},
    shared::Where,
};
use meh_proto::{
    content::Block,
    event::{EventKind, Offer, SuggestionEnd},
    extension::Notes,
    id::{DeviceId, QuestionId, SuggestionId, ThreadId},
};
use std::{fmt::Display, str::FromStr};

impl Desk {
    pub(super) async fn answer_question(
        &self,
        thread: ThreadId,
        question: QuestionId,
        answer: String,
        device: Option<DeviceId>,
    ) -> Result<(), String> {
        let worker = self.worker();
        let person = device.unwrap_or(self.own());
        let ended = worker.how_it_ended(thread, question).map_err(say)?;
        if let Some(EventKind::Answered {
            answer: before,
            device,
            ..
        }) = ended
            && (before == answer && device == person)
        {
            return Ok(());
        }
        let offer = worker.open_offer(thread, question).map_err(say)?;
        let offer = offer.filter(|_| answer == Offer::NEW_THREAD);
        let started = match offer {
            Some(Offer { title, prompt }) => {
                let id = the_same(question)?;
                self.split_off(thread, id, &title, prompt, person).await?;
                Some(EventKind::ThreadSplitOff { thread: id, title })
            }
            None => None,
        };
        let answered = worker.answer(thread, question, answer, person).await;
        answered.map_err(say)?;
        if let Some(started) = started {
            worker.record(thread, started).await.map_err(say)?;
        }
        Ok(())
    }

    pub(super) async fn act_on_suggestion(
        &self,
        thread: ThreadId,
        id: SuggestionId,
        act: SuggestionAct,
        device: Option<DeviceId>,
    ) -> Result<(), String> {
        let worker = self.worker();
        let person = device.unwrap_or(self.own());
        let open = worker.suggestions(thread).map_err(say)?;
        let suggestion = open.into_iter().find(|suggestion| suggestion.id == id);
        let Some(suggestion) = suggestion else {
            let ended = worker.how_it_ended(thread, id).map_err(say)?;
            return match ended {
                Some(EventKind::SuggestionOver { end, .. }) if is_what_came_of(act, &end) => Ok(()),
                _ => Err(WorkerError::NoSuggestion.to_string()),
            };
        };
        if act == SuggestionAct::Here {
            let text = format!("{}\n\n{}", suggestion.title, suggestion.prompt);
            let content = vec![Block::text(text)];
            let said = Said {
                id: Some(the_same(id)?),
                ..Said::new(content, Some(person))
            };
            worker.hear(thread, said).await.map_err(say)?;
        }
        let end = match act {
            SuggestionAct::Start => {
                let (new, title) = (the_same(id)?, &suggestion.title);
                let prompt = suggestion.prompt.clone();
                self.split_off(thread, new, title, prompt, person).await?;
                SuggestionEnd::Started { thread: new }
            }
            SuggestionAct::Here => SuggestionEnd::Here,
            SuggestionAct::Dismiss => SuggestionEnd::Dismissed,
        };
        worker.end_suggestion(thread, id, end).await.map_err(say)
    }

    async fn split_off(
        &self,
        thread: ThreadId,
        id: ThreadId,
        title: &str,
        prompt: String,
        person: DeviceId,
    ) -> Result<(), String> {
        let own = self.worker().summary(thread).map_err(say)?;
        let new = StartThread {
            id,
            on: Where::Computer { id: self.own() },
            project: self.worker().project(thread).map_err(say)?,
            profile: own.profile,
            choice: own.choice,
            content: vec![Block::text(prompt)],
            parent: None,
            sender: None,
            title: Some(title.to_owned()),
            notes: Notes::new(),
            message: None,
        };
        let started = self.start(new, None, None, Some(person)).await;
        started.map(drop).map_err(say)
    }
}

fn is_what_came_of(act: SuggestionAct, end: &SuggestionEnd) -> bool {
    match act {
        SuggestionAct::Start => matches!(end, SuggestionEnd::Started { .. }),
        SuggestionAct::Here => *end == SuggestionEnd::Here,
        SuggestionAct::Dismiss => *end == SuggestionEnd::Dismissed,
    }
}

fn the_same<Id: FromStr<Err: Display>>(id: impl ToString) -> Result<Id, String> {
    id.to_string().parse().map_err(say)
}
