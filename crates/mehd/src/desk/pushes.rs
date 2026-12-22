use super::Desk;
use crate::{
    log_error, repository,
    store::ends_a_turn,
    worker::{Update, WorkerError},
};
use meh_link::api::Pushed;
use meh_proto::{
    event::{Awaited, EventKind, StepStatus},
    id::ThreadId,
    pr::PrDetail,
    remote::github_repository,
    watched::{Built, Watched},
};
use meh_thread::Fact;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::{sync::broadcast::error::RecvError, time::Instant};

const TOGETHER: Duration = Duration::from_secs(15);

enum When {
    Now,
    Soon,
}

fn when(kind: &EventKind) -> Option<When> {
    match kind {
        EventKind::PrChanged { .. } | EventKind::Restored => Some(When::Now),
        EventKind::Step(step) if step.status != StepStatus::Running => Some(When::Soon),
        kind => ends_a_turn(kind).then_some(When::Now),
    }
}

impl Desk {
    pub async fn notice_pushes(self) {
        let mut updates = self.worker().updates();
        self.look_everywhere_for_pushes().await;
        let mut soon = BTreeSet::new();
        let mut looks_at = Instant::now();
        loop {
            tokio::select! {
                update = updates.recv() => match update {
                    Ok(Update::Event { thread, event, .. }) => match when(&event.kind) {
                        Some(When::Now) => {
                            soon.remove(&thread);
                            self.look_for_pushes(vec![thread]).await;
                        }
                        Some(When::Soon) => {
                            if soon.is_empty() {
                                looks_at = Instant::now() + TOGETHER;
                            }
                            soon.insert(thread);
                        }
                        None => {}
                    },
                    Ok(Update::Gone { thread }) => self.look_for_pushes(vec![thread]).await,
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => self.look_everywhere_for_pushes().await,
                    Err(RecvError::Closed) => return,
                },
                () = tokio::time::sleep_until(looks_at), if !soon.is_empty() => {
                    let threads = std::mem::take(&mut soon).into_iter().collect();
                    self.look_for_pushes(threads).await;
                }
            }
        }
    }

    async fn look_everywhere_for_pushes(&self) {
        let open = self.worker().look_up(|reads| reads.open());
        if let Some(mut threads) = log_error("couldn't list threads", open) {
            threads.extend(self.folders_that(|there| there.pushed.is_some()));
            self.look_for_pushes(threads.into_iter().collect()).await;
        }
    }

    pub async fn look_for_pushes(&self, threads: Vec<ThreadId>) {
        let desk = self.clone();
        let look = move || {
            let look = |thread| (thread, desk.pushed(thread).ok().flatten());
            threads.into_iter().map(look).collect::<BTreeMap<_, _>>()
        };
        let looked = meh_telemetry::blocking(look).await;
        let looked = log_error("couldn't look for pushes", looked).unwrap_or_default();
        self.set_folders(|folders| {
            for (thread, pushed) in looked {
                folders.entry(thread).or_default().pushed = pushed;
            }
        });
    }

    pub async fn hears_of_a_push(self, thread: ThreadId) {
        let habitat = self.worker().habitat(thread);
        let known = match habitat {
            Ok(habitat) => habitat.was_pushed(self.way()).await,
            Err(error) => Err(error),
        };
        log_error("couldn't look at what a sandbox pushed", known);
        self.look_for_pushes(vec![thread]).await;
    }

    fn pushed(&self, thread: ThreadId) -> Result<Option<Pushed>, WorkerError> {
        let worker = self.worker();
        let has_one = self
            .known_pr(thread)
            .as_ref()
            .is_some_and(PrDetail::is_open);
        if has_one || worker.summary(thread)?.archived.is_some() {
            return Ok(None);
        }
        let local = worker.local(thread)?;
        if local.is_chat || local.worktree.branch.is_empty() {
            return Ok(None);
        }
        let turn = worker.last_turn_ended_at(thread)?;
        let commit = repository::pushed(&local.repo, &local.worktree.branch);
        Ok(commit.map(|commit| Pushed { commit, turn }))
    }

    pub fn last_push(&self, thread: ThreadId) -> Result<Option<Watched>, WorkerError> {
        let worker = self.worker();
        let local = worker.local(thread)?;
        if local.is_chat {
            return Ok(None);
        }
        let pr = self.known_pr(thread);
        let (tree, branch) = (worker.habitat(thread)?.runs_in(), &local.worktree.branch);
        let push = repository::last_push(&local.repo, &tree, branch);
        let push = push.filter(|push| pr.is_none_or(|pr| pr.head != *push));
        let origin = repository::remote_called(&local.repo, "origin");
        let origin = origin.as_deref().and_then(github_repository);
        let push = push.zip(origin);
        Ok(push.and_then(|(push, origin)| Watched::commit(&origin, &push)))
    }

    pub async fn hears_of_a_build(&self, at_ms: u64, is: Box<Built>) -> Result<(), WorkerError> {
        let what = Awaited::Build { of: is.of.clone() };
        let mut told = Ok(());
        for open in self.worker().look_up(|reads| reads.open_threads())? {
            if open.summary.waits.iter().any(|wait| wait.what == what) {
                let is = is.clone();
                let fact = Fact::Built { at_ms, is };
                told = told.and(self.worker().know(open.id, fact).await);
            }
        }
        told
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        git::git,
        now_ms,
        repository::fixture::{commit, give_identity},
    };
    use meh_link::{
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Project},
    };
    use meh_proto::{
        event::Archived,
        id::ProjectId,
        pr::{Check, CheckState},
    };
    use serde_json::json;

    #[tokio::test]
    async fn looking_everywhere_also_clears_what_an_archived_thread_pushed() {
        let folder = meh_testing::Folder::new();
        let desk = crate::no_agents::desk(&folder);
        let thread = crate::desk::tests::with_a_thread(&desk, &folder).await;
        desk.worker()
            .archive(thread, Archived::ByHand)
            .await
            .unwrap();
        desk.set_folders(|all| {
            let commit = "a".repeat(40);
            all.entry(thread).or_default().pushed = Some(Pushed { commit, turn: 1 });
        });
        desk.look_everywhere_for_pushes().await;
        assert_eq!(desk.folder_of(thread).pushed, None);
    }

    #[tokio::test]
    async fn a_wait_for_checks_without_a_pull_request_is_for_the_last_push() {
        let folder = meh_testing::Folder::new();
        let desk = crate::no_agents::desk(&folder);
        let thread = crate::desk::tests::with_a_thread(&desk, &folder).await;
        let worker = desk.worker();
        let mut state = desk.state();
        let project = Project {
            remote: Some("https://github.com/acme/api.git".into()),
            ..Project::default()
        };
        let id = worker.project(thread).unwrap();
        state.projects.insert(id, project);
        desk.set_state(state);
        let local = worker.local(thread).unwrap();
        let tree = local.worktree.folder().to_owned();
        let origin = "https://github.com/acme/api.git";
        git(&tree, ["remote", "add", "origin", origin]).unwrap();
        give_identity(&tree);
        let pushes = |name: &str| {
            commit(&tree, name);
            let main = "refs/remotes/origin/main";
            git(
                &tree,
                ["update-ref", "-m", repository::PUSHED, main, "HEAD"],
            )
            .unwrap();
            let commit = git(&tree, ["rev-parse", "HEAD"]).unwrap();
            Watched::commit("acme/api", &commit).unwrap()
        };
        let fails = async |of: &Watched| {
            let check = Check {
                name: "build".into(),
                state: CheckState::Failed,
                url: None,
                took_ms: None,
            };
            let built = Built {
                of: of.clone(),
                name: String::new(),
                checks: vec![check],
                cancelled: vec![],
                ended: None,
            };
            let told = desk.hears_of_a_build(now_ms(), Box::new(built)).await;
            told.unwrap();
        };
        let notes = |of: &Watched| {
            let log = worker.after(thread, 0, 1000).unwrap().into_iter();
            let is_it = |text: &str| text == format!("{of} failed: build.");
            log.filter(|event| match &event.kind {
                EventKind::Note { text, .. } | EventKind::WaitOver { note: text, .. } => {
                    is_it(text)
                }
                _ => false,
            })
            .count()
        };
        let tools = crate::tools::Tools::new();
        tools.connect(desk.clone());
        let waits = async |on: &str| tools.run(thread, "wait", json!({"on": [on]})).await;

        let why = waits("checks").await.unwrap_err().to_string();
        assert!(why.contains("hasn't pushed"), "{why}");
        let first = pushes("one.txt");
        let said = waits("checks").await.unwrap();
        assert!(said.contains(&format!("checks on {first}")), "{said}");
        fails(&first).await;
        assert_eq!(worker.summary(thread).unwrap().waits, []);
        assert_eq!(notes(&first), 1);

        let second = pushes("two.txt");
        fails(&second).await;
        assert_eq!(notes(&second), 0, "nobody waits for it");

        for elsewhere in ["somebody/else", "dana/api"] {
            let run = format!("https://github.com/{elsewhere}/actions/runs/7");
            let why = waits(&run).await.unwrap_err().to_string();
            assert!(why.contains("only watches acme/api"), "{why}");
        }
        let fork = "https://github.com/dana/api.git";
        git(&tree, ["remote", "set-url", "origin", fork]).unwrap();
        pushes("three.txt");
        let why = waits("checks").await.unwrap_err().to_string();
        assert!(why.contains("and not dana/api"), "{why}");

        let mut state = desk.state();
        let project = Project {
            remote: Some(fork.into()),
            ..Project::default()
        };
        state.projects.insert(ProjectId::made_at(2), project);
        let key = DeviceKey::generate().public();
        let device = Device::new("atlas".into(), DeviceKind::Computer, key);
        state.devices.insert(desk.own(), device);
        desk.set_state(state);
        let said = waits("checks").await.unwrap();
        assert!(said.contains("checks on"), "it's another project's: {said}");

        let run = json!({
            "on": ["https://github.com/acme/api/actions/runs/7"], "why": "the release build.",
        });
        let said = tools.run(thread, "wait", run).await.unwrap();
        assert!(
            said.starts_with("Waiting for the release build. "),
            "{said}"
        );
    }
}
