use super::Outpost;
use crate::{
    formatting::error_string,
    thread_validation::ThreadValidationError,
    worker::{Said, WorkerError},
};
use meh_link::{
    answer::Failure,
    api::{StartThread, SuggestionAct},
    habitat::{HabitatKind, Wanted},
    place,
    shared::Where,
};
use meh_proto::{
    content::Block,
    event::{EventKind, Offer, Suggestion, SuggestionEnd},
    extension::Notes,
    id::{DeviceId, QuestionId, SuggestionId, ThreadId},
};
use std::{fmt::Display, str::FromStr};

impl Outpost {
    pub(super) async fn answer_question(
        &self,
        thread: ThreadId,
        question: QuestionId,
        answer: String,
        device: Option<DeviceId>,
    ) -> Result<(), Failure> {
        let worker = self.worker();
        let person = device.unwrap_or(self.own());
        let offer = worker.open_offer(thread, question)?;
        let offer = offer.filter(|_| answer == Offer::NEW_THREAD);
        let splits_off = match offer {
            Some(offer) => {
                let id = the_same(question)?;
                self.split_off(thread, id, offer.clone(), person).await?;
                Some(EventKind::ThreadSplitOff {
                    thread: id,
                    title: offer.title,
                    project: offer.project,
                })
            }
            None => None,
        };
        let answered = worker.answer(thread, question, answer, person, splits_off);
        Ok(answered.await?)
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
        if worker.summary(thread).map_err(error_string)?.has_expired() {
            return Err(ThreadValidationError::Expired.to_string());
        }
        let open = worker.suggestions(thread).map_err(error_string)?;
        let suggestion = open.into_iter().find(|suggestion| suggestion.id == id);
        let Some(suggestion) = suggestion else {
            let ended = worker.how_it_ended(thread, id).map_err(error_string)?;
            return match ended {
                Some(EventKind::SuggestionOver { end, .. }) if is_what_came_of(act, &end) => Ok(()),
                _ => Err(WorkerError::NoSuggestion.to_string()),
            };
        };
        if act == SuggestionAct::Here {
            let content = vec![Block::text(to_do_here(&suggestion))];
            let said = Said {
                id: Some(the_same(id)?),
                ..Said::new(content, Some(person))
            };
            worker.hear(thread, said).await.map_err(error_string)?;
        }
        let end = match act {
            SuggestionAct::Start => {
                let new = the_same(id)?;
                let task = Offer {
                    title: suggestion.title,
                    prompt: suggestion.prompt,
                    project: suggestion.project,
                };
                self.split_off(thread, new, task, person).await?;
                SuggestionEnd::Started { thread: new }
            }
            SuggestionAct::Here => SuggestionEnd::Here,
            SuggestionAct::Dismiss => SuggestionEnd::Dismissed,
        };
        worker
            .end_suggestion(thread, id, end)
            .await
            .map_err(error_string)
    }

    async fn split_off(
        &self,
        thread: ThreadId,
        id: ThreadId,
        task: Offer,
        person: DeviceId,
    ) -> Result<(), String> {
        let own = self.worker().summary(thread).map_err(error_string)?;
        let its_own = self.worker().project(thread).map_err(error_string)?;
        let project = match task.project {
            Some(other) if !place::is_beside(&self.state(), its_own, other.id) => {
                let name = other.name;
                return Err(format!(
                    "{name} was removed, or isn't in this project's group anymore"
                ));
            }
            Some(other) => other.id,
            None => its_own,
        };
        let least = match self.worker().is_sandboxed(thread).map_err(error_string)? {
            true => HabitatKind::Sandbox,
            false => HabitatKind::Worktree,
        };
        let habitat = Wanted::AtLeast(least).on(&self.state(), project, self.own());
        let new = StartThread {
            id,
            on: Where::Computer { id: self.own() },
            project,
            profile: own.profile,
            choice: own.choice,
            content: vec![Block::text(task.prompt)],
            parent: None,
            sender: None,
            title: Some(task.title),
            notes: Notes::new(),
            message: None,
            may_wait: false,
            habitat: Some(habitat),
        };
        let started = self.start(new, None, None, Some(person)).await;
        started.map(drop).map_err(error_string)
    }
}

fn to_do_here(suggestion: &Suggestion) -> String {
    let Suggestion { title, prompt, .. } = suggestion;
    let text = format!("{title}\n\n{prompt}");
    match &suggestion.project {
        Some(project) => format!(
            "{text}\n\nThis is work in the project {}, not in this one. Do it from this thread \
             anyway.",
            project.name
        ),
        None => text,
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
    id.to_string().parse().map_err(error_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{event::OtherProject, id::ProjectId};

    #[test]
    fn what_was_for_another_project_says_so_when_its_done_here() {
        let mut suggestion = Suggestion {
            id: SuggestionId::made_at(1),
            title: "Fix the footer".into(),
            why: "It's broken.".into(),
            prompt: "Fix it".into(),
            project: None,
        };
        assert_eq!(to_do_here(&suggestion), "Fix the footer\n\nFix it");
        suggestion.project = Some(OtherProject {
            id: ProjectId::made_at(1),
            name: "web".into(),
        });
        assert!(to_do_here(&suggestion).contains("work in the project web, not in this one"));
    }
}
