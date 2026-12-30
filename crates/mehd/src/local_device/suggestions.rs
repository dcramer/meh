use super::LocalDevice;
use crate::{
    tools,
    worker::{Said, WorkerError},
};
use meh_daemon_common::{formatting::error_string, thread_validation::ThreadValidationError};
use meh_link::{
    api::{StartThread, SuggestionAct, ancestors, threads::MOST_LEVELS_BELOW, worker_rpc},
    habitat::{HabitatKind, HabitatRequirement},
    placement,
    rpc::RpcError,
    shared::Where,
};
use meh_proto::{
    content::Block,
    event::{EventKind, Offer, Suggestion, SuggestionEnd},
    extension::ExtensionMetadata,
    id::{DeviceId, QuestionId, SuggestionId, ThreadId},
    thread::ThreadTarget,
};
use std::{fmt::Display, str::FromStr};

impl LocalDevice {
    pub(super) async fn answer_question(
        &self,
        thread: ThreadId,
        question: QuestionId,
        answer: String,
        device: Option<DeviceId>,
    ) -> Result<(), RpcError> {
        let _guard = self.lock_below(thread).await;
        let worker = self.worker();
        let person = device.unwrap_or(self.own());
        let offer = worker.open_offer(thread, question)?;
        let offer = offer.filter(|offer| answer == offer.new_choice());
        let splits_off = match offer {
            Some(offer) => {
                let id = self
                    .start_suggested(thread, question.to_string(), offer.clone(), person)
                    .await?;
                Some(EventKind::ThreadSplitOff {
                    thread: id,
                    title: offer.title,
                    project: offer.project,
                    subthread: offer.subthread,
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
        let _guard = self.lock_below(thread).await;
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
                settles_new_task: true,
                ..Said::new(content, Some(person))
            };
            worker.hear(thread, said).await.map_err(error_string)?;
        }
        let end = match act {
            SuggestionAct::Start => {
                let subthread = suggestion.subthread;
                let task = Offer {
                    title: suggestion.title,
                    prompt: suggestion.prompt,
                    project: suggestion.project,
                    subthread,
                };
                let new = self
                    .start_suggested(thread, id.to_string(), task, person)
                    .await?;
                SuggestionEnd::Started {
                    thread: new,
                    subthread,
                }
            }
            SuggestionAct::Here => SuggestionEnd::Here,
            SuggestionAct::Dismiss => SuggestionEnd::Dismissed,
        };
        worker
            .end_suggestion(thread, id, end)
            .await
            .map_err(error_string)
    }

    async fn start_suggested(
        &self,
        thread: ThreadId,
        key: String,
        task: Offer,
        person: DeviceId,
    ) -> Result<ThreadId, String> {
        let worker = self.worker();
        let own = worker.summary(thread).map_err(error_string)?;
        let its_own = worker.target(thread).map_err(error_string)?;
        let target = match &task.project {
            Some(other) if !placement::is_beside(&self.state(), its_own, other.id) => {
                let name = &other.name;
                return Err(format!(
                    "{name} was removed, or isn't in this project's group anymore"
                ));
            }
            Some(other) => other.id.into(),
            None if its_own.space().is_some() => self
                .state()
                .chat_for(its_own)
                .ok_or_else(|| "this space has no chat room yet".to_owned())?
                .into(),
            None => its_own,
        };
        if task.subthread {
            return self
                .start_suggested_subthread(thread, key, target, task, person)
                .await;
        }
        let least = match worker.is_sandboxed(thread).map_err(error_string)? {
            true => HabitatKind::Sandbox,
            false => HabitatKind::Worktree,
        };
        let habitat =
            HabitatRequirement::AtLeast(least).resolve_for(&self.state(), target, self.own());
        let id = worker
            .planned_start(thread, &key, person)
            .await
            .map_err(error_string)?;
        let new = StartThread {
            id,
            on: Where::Computer { id: self.own() },
            target,
            profile: own.profile,
            choice: own.choice,
            content: vec![Block::text(task.prompt)],
            parent: None,
            sender: None,
            artifact: None,
            title: Some(task.title),
            notes: ExtensionMetadata::new(),
            message: None,
            may_wait: false,
            habitat: Some(habitat),
            prompt_source: None,
        };
        let started = self.start(new, None, None, Some(person)).await;
        match started {
            Ok(_) => Ok(id),
            Err(error) => {
                if !worker.has_begun(id).unwrap_or(true) {
                    let _ = worker.clear_planned_start(thread, &key).await;
                }
                Err(error_string(error))
            }
        }
    }

    async fn start_suggested_subthread(
        &self,
        thread: ThreadId,
        key: String,
        target: ThreadTarget,
        task: Offer,
        person: DeviceId,
    ) -> Result<ThreadId, String> {
        let worker = self.worker();
        let own = worker.summary(thread).map_err(error_string)?;
        let its_own = worker.target(thread).map_err(error_string)?;
        if own.archived.is_some() {
            return Err("restore this thread before starting a subthread".to_owned());
        }
        let is_in_another = target != its_own;
        if is_in_another && worker.is_sandboxed(thread).map_err(error_string)? {
            return Err(
                "a thread in a sandbox can't start subthreads in another project".to_owned(),
            );
        }
        if is_in_another {
            tools::can_start_there(self, target)
                .await
                .map_err(|problem| problem.to_string())?;
        }
        let all = self
            .project_threads_with_families(its_own)
            .await
            .map_err(error_string)?
            .into_known();
        let existing = worker
            .existing_planned_start(thread, &key)
            .map_err(error_string)?;
        let already_exists = existing.is_some_and(|planned| {
            all.contains_key(&planned.thread) || worker.has_begun(planned.thread).unwrap_or(false)
        });
        let most = worker.advanced().subthreads as usize;
        if !already_exists && tools::going_below(&all, thread) >= most {
            return Err(format!(
                "this thread already has {most} subthreads running, the most there can be"
            ));
        }
        if ancestors(thread, |parent| all.get(&parent)?.summary.parent).count() >= MOST_LEVELS_BELOW
        {
            return Err("this thread is nested too deep to start more subthreads".to_owned());
        }
        if worker.is_chat(thread) && !is_in_another {
            let habitat = worker.habitat(thread).map_err(error_string)?;
            habitat
                .commit_all("What a subthread starts from")
                .await
                .map_err(error_string)?;
        }
        let id = worker
            .planned_start(thread, &key, person)
            .await
            .map_err(error_string)?;
        let on = match its_own {
            ThreadTarget::Space(_) => Where::Anywhere,
            ThreadTarget::Project(_) | ThreadTarget::Chat(_) => Where::Computer { id: self.own() },
        };
        let new = StartThread {
            id,
            on,
            target,
            profile: own.profile,
            choice: own.choice,
            content: vec![Block::text(task.prompt)],
            parent: Some(thread),
            sender: None,
            artifact: None,
            title: Some(task.title),
            notes: ExtensionMetadata::new(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source: None,
        };
        let ask = worker_rpc::Start {
            start: Box::new(new),
            from: None,
            parcel: None,
        };
        self.ask_with_retry(ask).await.map_err(error_string)?;
        Ok(id)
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
            subthread: false,
        };
        assert_eq!(to_do_here(&suggestion), "Fix the footer\n\nFix it");
        suggestion.project = Some(OtherProject {
            id: ProjectId::made_at(1),
            name: "web".into(),
        });
        assert!(to_do_here(&suggestion).contains("work in the project web, not in this one"));
    }
}
