use super::{Command, Result, Shared, Worker};
use crate::{now_ms, store::SavedToolCall};
use meh_proto::{
    event::{Event, EventKind, Offer, Suggestion, SuggestionEnd},
    id::{QuestionId, SuggestionId, ThreadId},
};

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
        Offer::NEW_THREAD => format!(
            "The person chose a new thread for \"{title}\". It runs there now, so don't do it here."
        ),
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
    pub async fn offer(&self, thread: ThreadId, offer: Offer) -> Result<()> {
        self.offer_tool(thread, offer, None).await
    }

    pub async fn offer_tool(
        &self,
        thread: ThreadId,
        offer: Offer,
        tool_call: Option<SavedToolCall>,
    ) -> Result<()> {
        let place = match &offer.project {
            Some(project) => &project.name,
            None => "its own thread",
        };
        let ask = Command::Ask {
            question: format!("Start “{}” in {place}?", offer.title),
            choices: vec![Offer::NEW_THREAD.to_owned(), Offer::HERE.to_owned()],
            pick: None,
            offer: Some(offer),
            tool_call,
        };
        self.ask(thread, ask).await
    }

    pub fn may_offer(&self, thread: ThreadId) -> Result<MayOffer> {
        let (summary, local) = (self.summary(thread)?, self.local(thread)?);
        Ok(if summary.parent.is_some() || local.wakes > 0 {
            MayOffer::NobodyAsked
        } else if local.new_task_is_settled {
            MayOffer::Settled
        } else {
            MayOffer::Yes
        })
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

    pub async fn suggest(
        &self,
        thread: ThreadId,
        title: String,
        why: String,
        prompt: String,
    ) -> Result<()> {
        let suggestion = Suggestion {
            id: SuggestionId::made_at(now_ms()),
            title,
            why,
            prompt,
            project: None,
        };
        self.suggest_tool(thread, suggestion, None).await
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
        };
        let said = answered(&offer, "Make it blue too");
        assert!(said.contains("wrote this instead: Make it blue too"));
        assert!(answered(&offer, Offer::HERE).contains("Do it now"));
        assert!(answered(&offer, Offer::NEW_THREAD).contains("don't do it here"));
    }
}
