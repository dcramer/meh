use super::{
    super::{Cleaned, Cleanup, Result, Update},
    Actor,
};
use crate::{
    git::GitError,
    now_ms, repository,
    runner::{AttachedScript, ScriptId, ScriptKind, StartScript},
    search_path,
    store::{
        Change,
        inbox::{Body, Id, ItemChange, NewItem},
    },
    worker::WorkerError,
    worktree::{self, Leaving, OnUnsaved, Worktree},
};
use meh_proto::{
    content::Block,
    event::{EventKind, SETUP_STEP, Step, StepKind, StepStatus},
    thread::{Doing, OnItsDevice, Status},
};
use std::{future::Future, path::Path, pin::Pin, time::Duration};
use tokio::sync::oneshot;
use tracing::Instrument as _;

pub(in crate::worker) const SETUP_LIMIT: Duration = Duration::from_secs(30 * 60);
pub(in crate::worker) const CLEANUP_LIMIT: Duration = Duration::from_secs(5 * 60);
const CLEAN_AGAIN_MS: u64 = 24 * 60 * 60 * 1000;

type Beside<T> = Pin<Box<dyn Future<Output = T> + Send>>;
pub(super) type SettingUp = Beside<(Option<ScriptId>, std::result::Result<(), String>)>;
pub(super) type CleaningRun = Beside<(Option<ScriptId>, std::result::Result<(), String>)>;
pub(super) type Unpacking = Beside<Result<Unpacked>>;

pub(super) enum Unpacked {
    AsItWas,
    StartedOver(Worktree),
}

pub(super) struct Cleaning {
    script: Option<String>,
    pub(super) running: CleaningRun,
    how: Cleaned,
    done: Option<oneshot::Sender<Result<Cleanup>>>,
}

impl Actor {
    pub(super) async fn forget_folder(&mut self, now_ms: u64) -> Result<()> {
        let is_saved = self.local.removed && !self.local.forgotten && !self.local.is_wanted_back;
        if is_saved && self.unpacking.is_none() && self.may_let_go(now_ms)? {
            let (shared, thread) = (self.shared.clone(), self.thread);
            let tree = self.local.worktree.clone();
            let forget = move || shared.in_repo(thread, |repo| worktree::forget(repo, &tree));
            meh_telemetry::blocking(forget).await???;
            let mut local = self.next_local();
            local.forgotten = true;
            self.commit(Change {
                local: Some(local),
                ..Change::default()
            })?;
        }
        Ok(())
    }

    fn may_let_go(&self, now_ms: u64) -> Result<bool> {
        let store = &self.shared.store;
        Ok(store.with(|store| store.may_go(self.thread, &self.summary, now_ms))?)
    }

    pub(super) async fn let_go_of_some(&mut self) -> Result<bool> {
        let is_coming_back = self.unpacking.is_some();
        if is_coming_back {
            return Ok(false);
        }
        let (shared, thread) = (self.shared.clone(), self.thread);
        let work = move || {
            let store = &shared.store;
            store.with(|store| store.let_go_of_some(thread, now_ms()))
        };
        Ok(meh_telemetry::blocking(work).await??)
    }

    pub(in crate::worker) fn attach_cleanup_script(&mut self, attached: AttachedScript) {
        let script_id = attached.script_id;
        let script = (!attached.script.is_empty()).then_some(attached.script);
        let mut running = attached.running;
        self.cleaning = Some(Cleaning {
            script,
            running: Box::pin(async move {
                let done = (&mut running.done).await;
                running.disarm();
                (Some(script_id), done)
            }),
            how: Cleaned {
                merged_at: None,
                on_unsaved: OnUnsaved::Keep,
                also_if_open: true,
            },
            done: None,
        });
    }

    pub(super) async fn clean(
        &mut self,
        cleanup: Option<String>,
        how: Cleaned,
        done: oneshot::Sender<Result<Cleanup>>,
    ) {
        if let Some(cleaning) = self.cleaning.as_mut()
            && cleaning.done.is_none()
        {
            cleaning.script = cleanup.or_else(|| cleaning.script.take());
            cleaning.how = how;
            cleaning.done = Some(done);
            return;
        }
        match self.can_clean(cleanup.as_deref(), &how).await {
            Ok(None) => {}
            Ok(Some(cleanup)) => return drop(done.send(Ok(cleanup))),
            Err(error) => return drop(done.send(Err(error))),
        }
        self.halt().await;
        self.happened(self.what_it_leaves(None));
        let can_run = self.local.worktree.path.is_dir();
        let Some(script) = cleanup.filter(|_| can_run) else {
            return self.remove_folder(how, Some(done)).await;
        };
        let (folder, thread, port) = (
            self.local.worktree.path.clone(),
            self.thread,
            self.local.port,
        );
        let runs = script.clone();
        let runtime = self.shared.runtime.clone();
        self.cleaning = Some(Cleaning {
            script: Some(script),
            running: Box::pin(async move {
                let path = search_path::to_start(thread).await.map(|(_, value)| value);
                let mut running = match runtime
                    .start_script(StartScript {
                        thread,
                        kind: ScriptKind::Cleanup,
                        script: runs,
                        folder,
                        port,
                        path,
                        limit_ms: CLEANUP_LIMIT.as_millis() as u64,
                    })
                    .await
                {
                    Ok(running) => running,
                    Err(error) => return (None, Err(error)),
                };
                let id = running.id.clone();
                let done = (&mut running.done).await;
                running.disarm();
                (id, done)
            }),
            how,
            done: Some(done),
        });
    }

    async fn can_clean(&mut self, cleanup: Option<&str>, how: &Cleaned) -> Result<Option<Cleanup>> {
        let is_coming_back = self.unpacking.is_some();
        if self.local.removed && !is_coming_back {
            return Ok(Some(Cleanup::Removed));
        }
        let ran = [&self.local.cleanup_failed, &self.local.cleaned_in_vain];
        let just_failed = ran.into_iter().flatten().any(|(at_ms, script)| {
            cleanup == Some(script) && now_ms().saturating_sub(*at_ms) < CLEAN_AGAIN_MS
        });
        if just_failed || self.is_used(how) || is_coming_back || self.cleaning.is_some() {
            return Ok(Some(Cleanup::Kept));
        }
        if self.is_dropped() {
            return Ok(None);
        }
        let (shared, thread) = (self.shared.clone(), self.thread);
        let (tree, is_chat) = (self.local.worktree.clone(), self.local.is_chat);
        let look = move || shared.in_repo(thread, |repo| worktree::look(repo, &tree));
        let look = meh_telemetry::blocking(look).await???;
        Ok((!look.may_go(how.on_unsaved, is_chat)).then_some(Cleanup::Kept))
    }

    pub(super) async fn cleaned_up(
        &mut self,
        (script_id, result): (Option<ScriptId>, std::result::Result<(), String>),
    ) {
        let Some(cleaning) = self.cleaning.take() else {
            return;
        };
        if let Some(script_id) = script_id {
            self.shared.runtime.ack_script(&script_id);
        }
        let _ = self
            .shared
            .runtime
            .stop_processes(&[self.thread], None)
            .await;
        let Err(error) = result else {
            let is_used = self.is_used(&cleaning.how);
            let mut local = self.next_local();
            local.cleanup_failed = None;
            let ran = cleaning.script.filter(|_| !is_used);
            local.cleaned_in_vain = ran.map(|script| (now_ms(), script));
            self.keep(local);
            if !is_used {
                self.remove_folder(cleaning.how, cleaning.done).await;
            } else if let Some(done) = cleaning.done {
                let _ = done.send(Ok(Cleanup::Kept));
            }
            return;
        };
        let mut local = self.next_local();
        let before = local.cleanup_failed.take();
        let mut change = Change::default();
        let should_note = match &cleaning.script {
            Some(script) => {
                let changed = before.is_none_or(|(_, prev)| prev != *script);
                local.cleanup_failed = Some((now_ms(), script.clone()));
                changed
            }
            None => {
                local.cleanup_failed = before;
                local.cleanup_failed.is_none()
            }
        };
        if should_note {
            change.events.push(EventKind::note(format!(
                "The project's cleanup script failed, so this thread's worktree is still here. \
                     meh tries again once a day.\n{error}"
            )));
        }
        change.local = Some(local);
        self.happened(change);
        if let Some(done) = cleaning.done {
            let _ = done.send(Ok(Cleanup::Kept));
        }
    }

    pub(super) async fn stop_cleaning(&mut self) {
        if let Some(cleaning) = self.cleaning.take() {
            drop(cleaning.running);
            let _ = self
                .shared
                .runtime
                .stop_processes(&[self.thread], None)
                .await;
            if let Some(done) = cleaning.done {
                let _ = done.send(Ok(Cleanup::Kept));
            }
        }
    }

    pub(super) fn drop_folder(&mut self) {
        if let Some(at_ms) = self.summary.archived_at_ms {
            let mut local = self.next_local();
            local.dropped_when_archived_at = Some(at_ms);
            (local.cleanup_failed, local.cleaned_in_vain) = (None, None);
            self.keep(local);
        }
    }

    fn is_dropped(&self) -> bool {
        self.local.is_dropped(&self.summary)
    }

    pub(super) fn is_over(&self) -> bool {
        let status = Status::of(&self.summary, OnItsDevice::default());
        self.summary.now().doing == Doing::Over
            && !self.summary.pinned
            && status.needs.is_none()
            && self.setup.is_none()
            && !self.process.is_starting()
            && self.would_rest()
    }

    fn is_used(&self, how: &Cleaned) -> bool {
        let is_archived = self.summary.archived.is_some();
        self.summary.as_stored().running || !(is_archived || how.also_if_open && self.is_over())
    }

    async fn remove_folder(
        &mut self,
        how: Cleaned,
        done: Option<oneshot::Sender<Result<Cleanup>>>,
    ) {
        let put_away = self.put_away(how).await;
        if matches!(put_away, Ok(Some(_))) {
            let mut local = self.next_local();
            local.removed = true;
            local.cleaned_in_vain = None;
            self.keep(local);
        }
        let deletes = async move {
            let cleanup = match put_away {
                Ok(Some(leaving)) => {
                    match meh_telemetry::blocking(move || leaving.delete()).await {
                        Ok(Ok(())) => Ok(Cleanup::Removed),
                        Ok(Err(error)) => Ok(Cleanup::RemovedInPart(error.to_string())),
                        Err(error) => Err(error.into()),
                    }
                }
                Ok(None) => Ok(Cleanup::Kept),
                Err(error) => Err(error),
            };
            if let Some(done) = done {
                let _ = done.send(cleanup);
            }
        };
        tokio::spawn(deletes.in_current_span());
    }

    async fn put_away(&mut self, how: Cleaned) -> Result<Option<Leaving>> {
        let (shared, thread) = (self.shared.clone(), self.thread);
        let (tree, is_chat) = (self.local.worktree.clone(), self.local.is_chat);
        let on_unsaved = match self.is_dropped() {
            true => OnUnsaved::Lose,
            false => how.on_unsaved,
        };
        let put_away = move |repo: &Path| {
            let leaving = worktree::put_away(repo, &tree, on_unsaved, is_chat)?;
            if leaving.is_some()
                && let Some(commit) = how.merged_at
                && let Err(error) = worktree::drop_branch_merged_at(repo, &tree, &commit)
            {
                tracing::warn!("exception.message" = %error, "couldn't delete a merged branch");
            }
            Ok::<_, GitError>(leaving)
        };
        Ok(meh_telemetry::blocking(move || shared.in_repo(thread, put_away)).await???)
    }

    pub(super) async fn name_branch(&mut self) {
        let has_to_wait = self.unsaved.is_some() || self.unpacking.is_some();
        if !self.local.names_its_branch || has_to_wait {
            return;
        }
        let mut local = self.next_local();
        local.names_its_branch = false;
        match self.branch_for_its_title().await {
            Ok(Some(branch)) => local.worktree.branch = branch,
            Ok(None) => return self.keep(local),
            Err(error) => {
                tracing::warn!("exception.message" = %error, "couldn't name a thread's branch");
                return self.keep(local);
            }
        }
        self.keep(local);
        let _ = self.shared.updates.send(Update::BranchNamed);
    }

    async fn branch_for_its_title(&mut self) -> Result<Option<String>> {
        let (shared, thread) = (self.shared.clone(), self.thread);
        let has_subthreads = shared.store.with(|store| store.has_subthreads(thread))?;
        if self.local.removed || self.summary.parent.is_some() || has_subthreads {
            return Ok(None);
        }
        let (tree, title) = (self.local.worktree.clone(), self.summary.title.clone());
        let name = move |repo: &Path| worktree::name_branch(repo, &tree, &title);
        Ok(meh_telemetry::blocking(move || shared.in_repo(thread, name)).await???)
    }

    pub(super) fn unpack(&mut self) {
        let mut local = self.next_local();
        local.is_wanted_back = true;
        self.keep(local);
        let (shared, tree) = (self.shared.clone(), self.local.worktree.clone());
        let (thread, is_chat) = (self.thread, self.local.is_chat);
        self.unpacking = Some(Box::pin(async move {
            search_path::to_start(thread).await;
            let unpack = move |repo: &Path| {
                if is_chat && !repo.exists() {
                    return worktree::start_chat_over(repo, &tree).map(Unpacked::StartedOver);
                }
                worktree::restore(repo, &tree).map(|()| Unpacked::AsItWas)
            };
            Ok(meh_telemetry::blocking(move || shared.in_repo(thread, unpack)).await???)
        }));
    }

    pub(super) async fn finish_unpacking(&mut self) {
        if let Some(unpacking) = self.unpacking.take() {
            let result = unpacking.await;
            self.unpacked(result);
        }
    }

    pub(super) fn unpacked(&mut self, result: Result<Unpacked>) {
        self.unpacking = None;
        let restores = std::mem::take(&mut self.restores);
        let unpacked = match result {
            Ok(unpacked) => unpacked,
            Err(error) => {
                let error = error.to_string();
                if !self.would_rest() {
                    self.couldnt_start(&error);
                }
                for done in restores {
                    let _ = done.send(Err(WorkerError::Agent(error.clone())));
                }
                return;
            }
        };
        let mut local = self.next_local();
        let mut items = vec![];
        if let Unpacked::StartedOver(worktree) = unpacked {
            local.worktree = worktree;
            let item = NewItem {
                id: Id::NextOf("emptied".to_owned()),
                body: Body::Emptied,
                starts: false,
            };
            let shown_by = None;
            items.push(ItemChange::Put { item, shown_by });
        }
        (local.removed, local.forgotten) = (false, false);
        local.is_wanted_back = false;
        local.setup = local.setup.take().or_else(|| local.made_with.clone());
        self.happened(Change {
            items,
            local: Some(local),
            ..Change::default()
        });
        for done in restores {
            self.restore(done);
        }
    }

    pub(super) fn restore(&mut self, done: oneshot::Sender<Result<()>>) {
        let is_archived = self.summary.archived.is_some();
        if is_archived && self.next_local().removed {
            self.restores.push(done);
            if self.unpacking.is_none() {
                self.unpack();
            }
            return;
        }
        let restored = is_archived.then(|| {
            let mut local = self.next_local();
            local.hold.is_restored(&self.known_items());
            self.commit(Change {
                events: vec![EventKind::Restored],
                local: Some(local),
                ..Change::default()
            })
        });
        let _ = done.send(restored.unwrap_or(Ok(())));
    }

    pub(super) fn attach_setup(&mut self, attached: AttachedScript) {
        let thread = self.thread;
        let script_id = attached.script_id;
        let mut running = attached.running;
        self.setup = Some(Box::pin(async move {
            let done = (&mut running.done).await;
            running.disarm();
            search_path::may_have_changed(thread);
            (Some(script_id), done)
        }));
    }

    pub(super) fn begin_setup(&mut self) -> bool {
        if self.setup.is_some() {
            return true;
        }
        let Some(setup) = self.local.setup.clone() else {
            return false;
        };
        if !self.summary.as_stored().running {
            let script = setup.script.as_ref();
            let runs = script.map(|script| setup_step(script, StepStatus::Running, None));
            let events = [EventKind::TurnStarted].into_iter().chain(runs).collect();
            self.happened(Change {
                events,
                ..Change::default()
            });
            if self.unsaved.is_some() {
                return true;
            }
        }
        let (shared, tree) = (self.shared.clone(), self.local.worktree.clone());
        let (thread, port) = (self.thread, self.local.port);
        let runtime = self.shared.runtime.clone();
        self.setup = Some(Box::pin(async move {
            let (folder, files) = (tree.path.clone(), setup.copy);
            let copy =
                move || shared.in_repo(thread, |repo| repository::copy(repo, &tree.path, &files));
            if let Err(error) = meh_telemetry::blocking(copy)
                .await
                .map_err(|e| e.to_string())
                .and_then(|copied| copied.map_err(|e| e.to_string()))
                .and_then(|copied| {
                    copied.map_err(|e| format!("couldn't copy the project's files: {e}"))
                })
            {
                return (None, Err(error));
            }
            match setup.script {
                Some(script) => {
                    let path = search_path::to_start(thread).await.map(|(_, value)| value);
                    let mut running = match runtime
                        .start_script(StartScript {
                            thread,
                            kind: ScriptKind::Setup,
                            script,
                            folder,
                            port,
                            path,
                            limit_ms: SETUP_LIMIT.as_millis() as u64,
                        })
                        .await
                    {
                        Ok(running) => running,
                        Err(error) => return (None, Err(error)),
                    };
                    let id = running.id.clone();
                    let done = (&mut running.done).await;
                    running.disarm();
                    search_path::may_have_changed(thread);
                    (id, done)
                }
                None => (None, Ok(())),
            }
        }));
        true
    }

    pub(super) fn set_up(
        &mut self,
        (script_id, result): (Option<ScriptId>, std::result::Result<(), String>),
    ) {
        self.setup = None;
        if let Some(script_id) = script_id {
            self.pending_script_acks.push(script_id);
        }
        let mut local = self.next_local();
        local.made_with = local.setup.take();
        let made_with = local.made_with.as_ref();
        let script = made_with.and_then(|setup| setup.script.clone());
        let status = if result.is_ok() {
            StepStatus::Done
        } else {
            StepStatus::Failed
        };
        let error = result.err();
        let ran = script.map(|script| setup_step(&script, status, error.clone()));
        let said = error.map(|error| ItemChange::Put {
            item: NewItem {
                id: Id::OfItsLine("setup"),
                body: Body::Setup { error },
                starts: false,
            },
            shown_by: Some(0),
        });
        self.happened(Change {
            events: ran.into_iter().collect(),
            items: said.into_iter().collect(),
            local: Some(local),
            ..Change::default()
        });
    }
}

pub(super) async fn finished<T>(beside: Option<&mut Beside<T>>) -> T {
    match beside {
        Some(beside) => beside.await,
        None => std::future::pending().await,
    }
}

fn setup_step(script: &str, status: StepStatus, error: Option<String>) -> EventKind {
    EventKind::Step(Step {
        id: SETUP_STEP.to_owned(),
        kind: StepKind::Run,
        subject: script.to_owned(),
        status,
        files: vec![],
        result: error.map(Block::text).into_iter().collect(),
        helper: None,
        tool: Some("setup".to_owned()),
        brief: None,
        about: None,
    })
}
