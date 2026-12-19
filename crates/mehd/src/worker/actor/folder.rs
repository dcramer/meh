use super::{
    super::{Cleanup, OnUnsaved, Result},
    Actor,
};
use crate::{
    now_ms, processes, search_path,
    worktree::{self, Unsaved},
};
use meh_proto::{
    content::Block,
    event::{EventKind, PrState, SETUP_STEP, Step, StepKind, StepStatus, TurnEnd},
    id::ThreadId,
};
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
const EMPTIED: &str = "This chat was archived more than 30 days ago, so meh deleted what was in \
its folder. The folder is there again, but it's empty.";
const MOST_SAID: usize = 64 * 1024;

pub(super) type SettingUp = Pin<Box<dyn Future<Output = std::result::Result<(), String>> + Send>>;

pub(super) struct Cleaning {
    script: String,
    pub(super) running: SettingUp,
    merged_at: Option<String>,
    on_unsaved: OnUnsaved,
    done: oneshot::Sender<Result<Cleanup>>,
}

impl Actor {
    pub(super) async fn forget_folder(&mut self) -> Result<()> {
        if self.local.removed && !self.local.forgotten {
            let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
            meh_telemetry::blocking(move || worktree::forget(&repo, &tree)).await??;
            self.local.forgotten = true;
            self.save();
        }
        Ok(())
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
        self.stop(TurnEnd::Interrupted).await;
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
        if self.local.removed {
            return Ok(Some(Cleanup::Removed));
        }
        let failed = self.local.cleanup_failed.as_ref();
        let just_failed = failed.is_some_and(|(at_ms, script)| {
            cleanup == Some(script) && now_ms().saturating_sub(*at_ms) < CLEAN_AGAIN_MS
        });
        let is_used = self.summary.archived.is_none() || self.summary.as_stored().running;
        if just_failed || is_used || self.cleaning.is_some() {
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
            self.local.cleanup_failed = None;
            let removed = self
                .remove_folder(cleaning.merged_at, cleaning.on_unsaved)
                .await;
            return drop(cleaning.done.send(removed));
        };
        let before = self.local.cleanup_failed.take();
        if before.is_none_or(|(_, script)| script != cleaning.script) {
            self.record(EventKind::note(format!(
                "The project's cleanup script failed, so this thread's worktree is still here. \
                     meh tries again once a day.\n{error}"
            )));
        }
        self.local.cleanup_failed = Some((now_ms(), cleaning.script));
        self.save();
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
            self.local.dropped_when_archived_at = Some(at_ms);
            self.save();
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
                self.local.removed = true;
                self.save();
            }
        })
        .map_err(Into::into)
    }

    pub(super) async fn unpack(&mut self) -> Result<()> {
        if self.local.removed {
            let (repo, tree) = (self.local.repo.clone(), self.local.worktree.clone());
            search_path::to_start(self.thread).await;
            if self.local.is_chat && !repo.exists() {
                let over = move || worktree::start_chat_over(&repo, &tree);
                self.local.worktree = meh_telemetry::blocking(over).await??;
                self.local.notes.push(EMPTIED.to_owned());
            } else {
                meh_telemetry::blocking(move || worktree::restore(&repo, &tree)).await??;
            }
            (self.local.removed, self.local.forgotten) = (false, false);
            self.local.setup = self.local.made_with.clone();
            self.save();
        }
        Ok(())
    }

    pub(super) fn begin_setup(&mut self) -> bool {
        if self.setup.is_some() {
            return true;
        }
        let Some(setup) = self.local.setup.clone() else {
            return false;
        };
        self.record(EventKind::TurnStarted);
        if let Some(script) = &setup.script {
            self.record(setup_step(script, StepStatus::Running, None));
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
        self.local.made_with = self.local.setup.take();
        let made_with = self.local.made_with.as_ref();
        let script = made_with.and_then(|setup| setup.script.clone());
        let status = if result.is_ok() {
            StepStatus::Done
        } else {
            StepStatus::Failed
        };
        let error = result.err();
        if let Some(script) = script {
            self.record(setup_step(&script, status, error.clone()));
        }
        if let Some(error) = error {
            self.local
                .notes
                .push(format!("The project's setup script failed:\n{error}"));
        }
        self.save();
    }
}

pub(in crate::worker) fn nothing_lost(unsaved: &Unsaved, merged: bool) -> bool {
    !unsaved.uncommitted && (unsaved.unpushed == 0 || merged)
}

pub(super) async fn finished(script: Option<&mut SettingUp>) -> std::result::Result<(), String> {
    match script {
        Some(script) => script.await,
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
