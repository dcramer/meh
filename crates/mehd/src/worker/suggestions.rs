use super::{Command, Result, Shared, Worker};
use crate::store::{PlannedStart, SavedToolCall};
use meh_proto::{
    event::{Event, EventKind, Offer, Suggestion, SuggestionEnd},
    id::{DeviceId, QuestionId, SuggestionId, ThreadId},
};
use tokio::sync::oneshot;

pub const MOST_SUGGESTIONS: usize = 3;

pub fn answered(offer: &Offer, answer: &str) -> String {
    let title = &offer.title;
    let whose = match &offer.project {
        Some(project) => format!(
            " It's work in the project {}, not in this one.",
            project.name
        ),
        None => String::new(),
    };
    match answer {
        answer if answer == offer.new_choice() => {
            let kind = match offer.subthread {
                true => "a new subthread",
                false => "a new thread",
            };
            format!(
                "The person chose {kind} for \"{title}\". It runs there now, so don't do it here."
            )
        }
        Offer::HERE => format!(
            "The person chose to do \"{title}\" here. Do it now, in this thread: plan_update with \
             the scope new_task, together with your first tool call, and then the work.{whose}"
        ),
        words => format!(
            "You asked if \"{title}\" should get a thread of its own. The person didn't choose, \
             and wrote this instead: {words}\n\nThat closes the offer, so don't make it again. \
             What they wrote may change the task or call it off, so deal with it first. Then do \
             the task here, but only if it still fits.{whose}"
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MayOffer {
    Yes,
    Settled,
    NobodyAsked,
}

impl Shared {
    pub(super) fn asked(&self, thread: ThreadId) -> Result<(String, Option<Offer>)> {
        let last = self.store.with(|store| store.last_of(thread, "asked"))?;
        Ok(match last.map(|event| event.kind) {
            Some(EventKind::Asked {
                question, offer, ..
            }) => (question, offer),
            _ => Default::default(),
        })
    }
}

impl Worker {
    pub async fn offer_tool(
        &self,
        thread: ThreadId,
        offer: Offer,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        let question = match (offer.subthread, &offer.project) {
            (true, Some(project)) => {
                format!(
                    "Start “{}” as a subthread in {}?",
                    offer.title, project.name
                )
            }
            (true, None) => format!("Start “{}” as a subthread?", offer.title),
            (false, Some(project)) => format!("Start “{}” in {}?", offer.title, project.name),
            (false, None) => format!("Start “{}” in its own thread?", offer.title),
        };
        let choices = vec![offer.new_choice().to_owned(), Offer::HERE.to_owned()];
        let ask = Command::Ask {
            question,
            choices,
            pick: None,
            offer: Some(offer),
            tool_call,
        };
        self.ask(thread, ask).await
    }

    pub fn may_offer(&self, thread: ThreadId) -> Result<MayOffer> {
        let (summary, local) = (self.summary(thread)?, self.local(thread)?);
        Ok(
            if summary.parent.is_some() || local.wakes > 0 || local.is_unattended_now() {
                MayOffer::NobodyAsked
            } else if local.new_task_is_settled {
                MayOffer::Settled
            } else {
                MayOffer::Yes
            },
        )
    }

    pub fn open_offer(&self, thread: ThreadId, question: QuestionId) -> Result<Option<Offer>> {
        if self.summary(thread)?.question != Some(question) {
            return Ok(None);
        }
        Ok(self.shared.asked(thread)?.1)
    }

    pub fn suggestions(&self, thread: ThreadId) -> Result<Vec<Suggestion>> {
        let open = self
            .shared
            .store
            .with(|store| store.suggestions(thread))?
            .into_iter();
        Ok(open.map(|(_, suggestion)| suggestion).collect())
    }

    pub fn suggested_in_this_turn(&self, thread: ThreadId) -> Result<usize> {
        let (open, began) = self.shared.store.with(|store| {
            let began = store.last_of(thread, "turn_started")?;
            Ok::<_, crate::store::StoreError>((store.suggestions(thread)?, began))
        })?;
        let began = began.map_or(0, |Event { seq, .. }| seq);
        Ok(open.iter().filter(|(seq, _)| *seq > began).count())
    }

    pub async fn suggest_tool(
        &self,
        thread: ThreadId,
        suggestion: Suggestion,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        self.record_tool(thread, EventKind::Suggested(suggestion), tool_call)
            .await
    }

    pub fn existing_planned_start(
        &self,
        thread: ThreadId,
        key: impl ToString,
    ) -> Result<Option<PlannedStart>> {
        Ok(self
            .local(thread)?
            .started_suggestions
            .get(&key.to_string())
            .copied())
    }

    pub fn planned_person(&self, parent: ThreadId, child: ThreadId) -> Option<DeviceId> {
        let local = self.local(parent).ok()?;
        local
            .started_suggestions
            .values()
            .find(|planned| planned.thread == child)
            .map(|planned| planned.person)
    }

    pub async fn planned_start(
        &self,
        thread: ThreadId,
        key: impl ToString,
        person: DeviceId,
    ) -> Result<ThreadId> {
        let (done, reply) = oneshot::channel();
        let command = Command::PlanStart {
            key: key.to_string(),
            person,
            done,
        };
        self.ask(thread, command).await?;
        reply.await.map_err(|_| super::WorkerError::Gone)
    }

    pub async fn clear_planned_start(&self, thread: ThreadId, key: impl ToString) -> Result<()> {
        self.ask(thread, Command::ClearPlannedStart(key.to_string()))
            .await
    }

    pub async fn end_suggestion(
        &self,
        thread: ThreadId,
        id: SuggestionId,
        end: SuggestionEnd,
    ) -> Result<()> {
        self.end_suggestion_tool(thread, id, end, None).await
    }

    pub async fn end_suggestion_tool(
        &self,
        thread: ThreadId,
        id: SuggestionId,
        end: SuggestionEnd,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        self.ask(thread, Command::EndSuggestion { id, end, tool_call })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{event::OtherProject, id::ProjectId};

    #[test]
    fn what_belongs_in_another_project_says_so_when_its_done_here() {
        let offer = Offer {
            title: "Fix the footer".into(),
            prompt: "Fix it".into(),
            project: Some(OtherProject {
                id: ProjectId::made_at(1),
                name: "web".into(),
            }),
            subthread: false,
        };
        for answer in [Offer::HERE, "Go on"] {
            assert!(answered(&offer, answer).contains("work in the project web"));
        }
    }

    #[test]
    fn what_someone_wrote_instead_comes_before_the_task() {
        let offer = Offer {
            title: "Fix the footer".into(),
            prompt: "Fix it".into(),
            project: None,
            subthread: false,
        };
        let said = answered(&offer, "Make it blue too");
        assert!(said.contains("wrote this instead: Make it blue too"));
        assert!(answered(&offer, Offer::HERE).contains("Do it now"));
        assert!(answered(&offer, Offer::NEW_THREAD).contains("don't do it here"));
        assert!(
            answered(&offer, Offer::NEW_SUBTHREAD).contains("wrote this instead: New subthread")
        );
        let sub = Offer {
            subthread: true,
            ..offer
        };
        assert!(answered(&sub, Offer::NEW_SUBTHREAD).contains("new subthread"));
        assert!(answered(&sub, Offer::NEW_THREAD).contains("wrote this instead: New thread"));
    }
}
