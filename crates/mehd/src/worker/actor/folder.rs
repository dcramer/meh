use super::{
    super::{Cleanup, OnUnsaved, Result},
    Actor,
};
use crate::{
    now_ms, processes, search_path,
    store::{
        Change,
        inbox::{Body, Id, ItemChange, NewItem},
    },
    worker::WorkerError,
    worktree::{self, Unsaved, Worktree},
};
use meh_proto::{
    content::Block,
    event::{EventKind, PrState, SETUP_STEP, Step, StepKind, StepStatus},
    id::ThreadId,
};
use meh_thread::may_let_go;
use std::{
    future::Future,
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    sync::oneshot,
};

pub(in crate::worker) const SETUP_LIMIT: Duration = Duration::from_secs(30 * 60);
pub(in crate::worker) const CLEANUP_LIMIT: Duration = Duration::from_secs(5 * 60);
const CLEAN_AGAIN_MS: u64 = 24 * 60 * 60 * 1000;
const LAST_WORDS: Duration = Duration::from_secs(1);
const MOST_SAID: usize = 64 * 1024;

type Beside<T> = Pin<Box<dyn Future<Output = T> + Send>>;
pub(super) type SettingUp = Beside<std::result::Result<(), String>>;
pub(super) type Unpacking = Beside<Result<Unpacked>>;

pub(super) enum Unpacked {
    AsItWas,
    StartedOver(Worktree),
}

pub(super) struct Cleaning {
    script: String,
    pub(super) running: SettingUp,
    merged_at: Option<String>,
    on_unsaved: OnUnsaved,
    done: oneshot::Sender<Result<Cleanup>>,
}

impl Actor {
    pub(super) async fn forget_folder(&mut self, now_ms: u64) -> Result<()> {
        let is_saved = self.local.removed && !self.local.forgotten;
        if is_saved && self.unpacking.is_none() && may_let_go(&self.summary, now_ms) {
            let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
            meh_telemetry::blocking(move || worktree::forget(&repo, &tree)).await??;
            let mut local = self.next_local();
            local.forgotten = true;
            self.commit(Change {
                local: Some(local),
                ..Change::default()
            })?;
        }
        Ok(())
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

    pub(super) async fn clean(
        &mut self,
        cleanup: Option<String>,
        merged_at: Option<String>,
        on_unsaved: OnUnsaved,
        done: oneshot::Sender<Result<Cleanup>>,
    ) {
        match self.can_clean(cleanup.as_deref(), on_unsaved).await {
            Ok(None) => {}
            Ok(Some(cleanup)) => return drop(done.send(Ok(cleanup))),
            Err(error) => return drop(done.send(Err(error))),
        }
        self.halt().await;
        self.happened(self.what_it_leaves(None));
        let Some(script) = cleanup else {
            return drop(done.send(self.remove_folder(merged_at, on_unsaved).await));
        };
        let (folder, thread, port) = (
            self.local.worktree.path.clone(),
            self.thread,
            self.local.port,
        );
        let runs = script.clone();
        self.cleaning = Some(Cleaning {
            script,
            running: Box::pin(async move {
                run_script(&runs, &folder, thread, port, CLEANUP_LIMIT).await
            }),
            merged_at,
            on_unsaved,
            done,
        });
    }

    async fn can_clean(
        &mut self,
        cleanup: Option<&str>,
        on_unsaved: OnUnsaved,
    ) -> Result<Option<Cleanup>> {
        let is_coming_back = self.unpacking.is_some();
        if self.local.removed && !is_coming_back {
            return Ok(Some(Cleanup::Removed));
        }
        let failed = self.local.cleanup_failed.as_ref();
        let just_failed = failed.is_some_and(|(at_ms, script)| {
            cleanup == Some(script) && now_ms().saturating_sub(*at_ms) < CLEAN_AGAIN_MS
        });
        let is_used = self.summary.archived.is_none() || self.summary.as_stored().running;
        if just_failed || is_used || is_coming_back || self.cleaning.is_some() {
            return Ok(Some(Cleanup::Kept));
        }
        if self.is_dropped() {
            return Ok(None);
        }
        let (tree, merged) = (self.local.worktree.clone(), self.is_merged());
        let can_go = meh_telemetry::blocking(move || {
            Ok::<_, worktree::GitError>(
                nothing_lost(&worktree::unsaved(&tree)?, merged)
                    || (on_unsaved == OnUnsaved::Save && worktree::can_be_saved(&tree)?),
            )
        });
        Ok((!can_go.await??).then_some(Cleanup::Kept))
    }

    pub(super) async fn cleaned_up(&mut self, result: std::result::Result<(), String>) {
        let Some(cleaning) = self.cleaning.take() else {
            return;
        };
        processes::stop_soon(self.thread).await;
        let Err(error) = result else {
            let mut local = self.next_local();
            local.cleanup_failed = None;
            self.keep(local);
            let removed = self
                .remove_folder(cleaning.merged_at, cleaning.on_unsaved)
                .await;
            return drop(cleaning.done.send(removed));
        };
        let mut local = self.next_local();
        let before = local.cleanup_failed.take();
        let mut change = Change::default();
        if before.is_none_or(|(_, script)| script != cleaning.script) {
            change.events.push(EventKind::note(format!(
                "The project's cleanup script failed, so this thread's worktree is still here. \
                     meh tries again once a day.\n{error}"
            )));
        }
        local.cleanup_failed = Some((now_ms(), cleaning.script));
        change.local = Some(local);
        self.happened(change);
        let _ = cleaning.done.send(Ok(Cleanup::Kept));
    }

    pub(super) async fn stop_cleaning(&mut self) {
        if let Some(cleaning) = self.cleaning.take() {
            drop(cleaning.running);
            processes::stop_soon(self.thread).await;
            let _ = cleaning.done.send(Ok(Cleanup::Kept));
        }
    }

    pub(super) fn drop_folder(&mut self) {
        if let Some(at_ms) = self.summary.archived_at_ms {
            let mut local = self.next_local();
            local.dropped_when_archived_at = Some(at_ms);
            self.keep(local);
        }
    }

    fn is_dropped(&self) -> bool {
        self.local.is_dropped(&self.summary)
    }

    fn is_merged(&self) -> bool {
        let pr = self.summary.pr.as_ref();
        pr.is_some_and(|pr| pr.state == PrState::Merged)
    }

    async fn remove_folder(
        &mut self,
        merged_at: Option<String>,
        on_unsaved: OnUnsaved,
    ) -> Result<Cleanup> {
        let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
        let (merged, dropped) = (self.is_merged(), self.is_dropped());
        meh_telemetry::blocking(move || {
            if dropped {
                worktree::remove_with_unsaved(&repo, &tree)?;
            } else if nothing_lost(&worktree::unsaved(&tree)?, merged) {
                worktree::remove(&repo, &tree)?;
            } else if on_unsaved == OnUnsaved::Save && worktree::can_be_saved(&tree)? {
                worktree::remove_and_save(&repo, &tree)?;
            } else {
                return Ok::<_, worktree::GitError>(Cleanup::Kept);
            }
            if let Some(commit) = merged_at
                && let Err(error) = worktree::drop_branch_merged_at(&repo, &tree, &commit)
            {
                tracing::warn!("exception.message" = %error, "couldn't delete a merged branch");
            }
            Ok(Cleanup::Removed)
        })
        .await?
        .inspect(|cleanup| {
            if *cleanup == Cleanup::Removed {
                let mut local = self.next_local();
                local.removed = true;
                self.keep(local);
            }
        })
        .map_err(Into::into)
    }

    pub(super) fn unpack(&mut self) {
        let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
        let (thread, is_chat) = (self.thread, self.local.is_chat);
        self.unpacking = Some(Box::pin(async move {
            search_path::to_start(thread).await;
            let unpack = move || {
                if is_chat && !repo.exists() {
                    return worktree::start_chat_over(&repo, &tree).map(Unpacked::StartedOver);
                }
                worktree::restore(&repo, &tree).map(|()| Unpacked::AsItWas)
            };
            Ok(meh_telemetry::blocking(unpack).await??)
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
        local.setup.clone_from(&local.made_with);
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
        let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
        let (thread, port) = (self.thread, self.local.port);
        self.setup = Some(Box::pin(async move {
            let (folder, files) = (tree.path.clone(), setup.copy);
            meh_telemetry::blocking(move || worktree::copy(&repo, &tree, &files))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("couldn't copy the project's files: {e}"))?;
            match setup.script {
                Some(script) => {
                    let done = run_script(&script, &folder, thread, port, SETUP_LIMIT).await;
                    search_path::may_have_changed(thread);
                    done
                }
                None => Ok(()),
            }
        }));
        true
    }

    pub(super) fn set_up(&mut self, result: std::result::Result<(), String>) {
        self.setup = None;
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
        });
    }
}

pub(in crate::worker) fn nothing_lost(unsaved: &Unsaved, merged: bool) -> bool {
    !unsaved.uncommitted && (unsaved.unpushed == 0 || merged)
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
    })
}

async fn run_script(
    script: &str,
    folder: &Path,
    thread: ThreadId,
    port: Option<u16>,
    limit: Duration,
) -> std::result::Result<(), String> {
    let environment = processes::environment(thread, port);
    let mut command = tokio::process::Command::new("sh");
    command
        .args(["-c", &format!("exec 2>&1\n{script}")])
        .current_dir(folder)
        .envs(search_path::to_start(thread).await)
        .envs(&environment)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut running = command.spawn().map_err(|e| e.to_string())?;
    processes::started(running.id(), &environment);
    let said = Arc::<Mutex<Vec<u8>>>::default();
    let listening = running
        .stdout
        .take()
        .map(|output| tokio::spawn(listen(output, said.clone())));
    let ended = tokio::time::timeout(limit, running.wait()).await;
    let (why, was_stopped) = match ended {
        Ok(Ok(status)) if status.success() => return Ok(()),
        Ok(Ok(status)) => {
            if let Some(listening) = listening {
                let _ = tokio::time::timeout(LAST_WORDS, listening).await;
            }
            (status.to_string(), false)
        }
        Ok(Err(error)) => return Err(error.to_string()),
        Err(_) => {
            processes::stop_soon(thread).await;
            let minutes = limit.as_secs() / 60;
            let why = format!("It wasn't done after {minutes} minutes, so meh stopped it.");
            (why, true)
        }
    };
    let said = said.lock().unwrap().clone();
    let text = String::from_utf8_lossy(&said);
    let lines = text.lines().collect::<Vec<_>>();
    let end = lines[lines.len().saturating_sub(40)..].join("\n");
    Err(if end.trim().is_empty() {
        why
    } else if was_stopped {
        format!("{why} The end of what it said:\n{end}")
    } else {
        end
    })
}

async fn listen(mut output: impl AsyncRead + Unpin, said: Arc<Mutex<Vec<u8>>>) {
    let mut heard = [0; 8 * 1024];
    while let Ok(read @ 1..) = output.read(&mut heard).await {
        let mut said = said.lock().unwrap();
        said.extend_from_slice(&heard[..read]);
        let extra = said.len().saturating_sub(MOST_SAID);
        said.drain(..extra);
    }
}
