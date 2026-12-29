use super::{LocalDevice, prs::open_from};
use crate::{
    log_error, repository,
    store::ends_a_turn,
    worker::{Update, WorkerError},
};
use meh_link::api::{AlsoPushed, MOST_ALSO_PUSHED, Pushed};
use meh_proto::{
    ci_watch::{BuildStatus, WatchTarget},
    event::{Awaited, EventKind, StepStatus},
    id::ThreadId,
    remote::github_repository,
};
use meh_thread::ExternalUpdate;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::{sync::broadcast::error::RecvError, time::Instant};

const TOGETHER: Duration = Duration::from_secs(15);

type AllPushed = (Option<Pushed>, Vec<AlsoPushed>);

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

impl LocalDevice {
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
            threads.extend(
                self.folders_that(|there| there.pushed.is_some() || !there.also_pushed.is_empty()),
            );
            self.look_for_pushes(threads.into_iter().collect()).await;
        }
    }

    pub async fn look_for_pushes(&self, threads: Vec<ThreadId>) {
        let local_device = self.clone();
        let look = move || {
            let look = |thread| (thread, local_device.pushed(thread).unwrap_or_default());
            threads.into_iter().map(look).collect::<BTreeMap<_, _>>()
        };
        let looked = meh_telemetry::blocking(look).await;
        let looked = log_error("couldn't look for pushes", looked).unwrap_or_default();
        for (thread, (pushed, also)) in looked {
            self.knows_there(thread, pushed, |there| &mut there.pushed);
            self.knows_there(thread, also, |there| &mut there.also_pushed);
        }
    }

    pub async fn hears_of_a_push(self, thread: ThreadId) {
        let habitat = self.worker().habitat(thread);
        let known = match habitat {
            Ok(habitat) => habitat.sync_after_push(self.gateway_client()).await,
            Err(error) => Err(error),
        };
        log_error("couldn't look at what a sandbox pushed", known);
        self.look_for_pushes(vec![thread]).await;
    }

    fn pushed(&self, thread: ThreadId) -> Result<AllPushed, WorkerError> {
        let worker = self.worker();
        let local = worker.local(thread)?;
        let own = &local.worktree.branch;
        if worker.summary(thread)?.archived.is_some() || local.is_chat || own.is_empty() {
            return Ok(AllPushed::default());
        }
        let turn = worker.last_turn_ended_at(thread)?;
        let known = self.known_prs(thread);
        let has_open = |branch: &str| open_from(&known, branch).is_some();
        let pushed = (!has_open(own))
            .then(|| repository::pushed(&local.repo, own))
            .flatten();
        let pushed = pushed.map(|commit| Pushed { commit, turn });
        if worker.is_sandboxed(thread)? {
            return Ok((pushed, vec![]));
        }
        let is_told = |commit: &str| known.iter().any(|pr| pr.head == commit);
        let tree = worker.habitat(thread)?.runs_in();
        let mut all = repository::pushed_branches(&local.repo, &tree);
        all.retain(|(branch, _)| branch != own && !has_open(branch));
        if !all.is_empty() {
            let mut others = worker.look_up(|reads| reads.branches())?;
            others.remove(&thread);
            all.retain(|(branch, _)| !others.values().any(|its| its == branch));
        }
        all.sort_by_key(|(_, commit)| is_told(commit));
        let also = all.into_iter().take(MOST_ALSO_PUSHED);
        let also = also.map(|(branch, commit)| AlsoPushed {
            branch,
            is: Pushed { commit, turn },
        });
        Ok((pushed, also.collect()))
    }

    pub fn last_push(&self, thread: ThreadId) -> Result<Option<WatchTarget>, WorkerError> {
        let worker = self.worker();
        let local = worker.local(thread)?;
        if local.is_chat {
            return Ok(None);
        }
        let known = self.known_prs(thread);
        let (tree, branch) = (worker.habitat(thread)?.runs_in(), &local.worktree.branch);
        let push = repository::last_push(&local.repo, &tree, branch);
        let push = push.filter(|push| !known.iter().any(|pr| pr.head == *push));
        let origin = repository::remote_called(&local.repo, "origin");
        let origin = origin.as_deref().and_then(github_repository);
        let push = push.zip(origin);
        Ok(push.and_then(|(push, origin)| WatchTarget::commit(&origin, &push)))
    }

    pub async fn hears_of_a_build(
        &self,
        at_ms: u64,
        is: Box<BuildStatus>,
    ) -> Result<(), WorkerError> {
        let what = Awaited::Build { of: is.of.clone() };
        let mut told = Ok(());
        for open in self.worker().look_up(|reads| reads.open_threads())? {
            if open.summary.waits.iter().any(|wait| wait.what == what) {
                let is = is.clone();
                let fact = ExternalUpdate::Built { at_ms, is };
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
        cached::Cached,
        ci_watch::BuildOutcome,
        event::{Archived, PrState},
        id::ProjectId,
        pr::{Check, CheckState, PrDetail},
    };
    use serde_json::json;

    #[tokio::test]
    async fn looking_everywhere_also_clears_what_an_archived_thread_pushed() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        local_device
            .worker()
            .archive(thread, Archived::ByHand)
            .await
            .unwrap();
        let commit = "a".repeat(40);
        let pushed = Some(Pushed { commit, turn: 1 });
        local_device.knows_there(thread, pushed, |there| &mut there.pushed);
        local_device.look_everywhere_for_pushes().await;
        assert_eq!(local_device.folder_of(thread).pushed, None);
    }

    #[tokio::test]
    async fn a_branch_is_told_again_once_its_pull_request_is_over_but_never_another_threads() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let other = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let worker = local_device.worker();
        let its = |thread| worker.local(thread).unwrap().worktree;
        let tree = its(thread).folder().to_owned();
        give_identity(&tree);
        commit(&tree, "one.txt");
        for branch in ["second", its(other).branch.as_str()] {
            let there = format!("refs/remotes/origin/{branch}");
            let pushes = ["update-ref", "-m", repository::PUSHED, &there, "HEAD"];
            git(&tree, pushes).unwrap();
        }
        let head = git(&tree, ["rev-parse", "HEAD"]).unwrap();
        let tells = || {
            let (_, also) = local_device.pushed(thread).unwrap();
            also.into_iter().map(|its| its.branch).collect::<Vec<_>>()
        };
        assert_eq!(tells(), ["second"]);
        for (at, state, told) in [
            (1, PrState::Open, vec![]),
            (2, PrState::Closed, vec!["second"]),
        ] {
            let pr = PrDetail {
                branch: "second".into(),
                head: head.trim().to_owned(),
                state,
                ..crate::simulation::pull_requests::sample_open_pr()
            };
            let pr = Cached {
                is: pr,
                as_of_ms: at,
                trouble: None,
            };
            local_device.take_pr(thread, &pr).await.unwrap();
            assert_eq!(tells(), told, "{state:?}");
        }
    }

    #[tokio::test]
    async fn a_thread_that_waits_for_a_run_again_isnt_told_of_the_same_approval() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let worker = local_device.worker();
        let mut state = local_device.state();
        let project = Project {
            remote: Some("https://github.com/acme/api.git".into()),
            ..Project::default()
        };
        let id = worker.project(thread).unwrap();
        state.projects.insert(id, project);
        local_device.set_state(state);
        let link = "https://github.com/acme/api/actions/runs/7";
        let tools = crate::tools::Tools::new();
        tools.connect(local_device.clone());
        let waits = async || {
            let run = json!({"on": [link]});
            tools.run(thread, "wait", run).await.unwrap();
        };
        let hears = async |approval: Option<&str>, ended| {
            let built = BuildStatus {
                of: WatchTarget::of_url(link).unwrap(),
                name: "Release v0.3.0".into(),
                checks: vec![],
                ended,
                approval: approval.map(|one| vec![one.to_owned()]),
                attempt: 1,
            };
            let told = local_device
                .hears_of_a_build(now_ms(), Box::new(built))
                .await;
            told.unwrap();
            let log = worker.after(thread, 0, 1000).unwrap().into_iter();
            let mut notes = log.filter_map(|event| match event.kind {
                EventKind::WaitOver { note, .. } => Some(note),
                _ => None,
            });
            (
                worker.summary(thread).unwrap().waits.len(),
                notes.next_back(),
            )
        };
        let asks = |environment: &str| {
            let asks = format!("Release v0.3.0 waits for an approval: {environment}.");
            (0, Some(asks))
        };
        waits().await;
        assert_eq!(hears(None, None).await, (1, None));
        assert_eq!(hears(Some("release"), None).await, asks("release"));
        hears(Some("site"), None).await;
        waits().await;
        let still_waits = (1, asks("release").1);
        assert_eq!(hears(Some("release"), None).await, still_waits);
        assert_eq!(hears(Some("site"), None).await, asks("site"));
        waits().await;
        assert_eq!(hears(None, None).await.0, 1);
        assert_eq!(hears(Some("site"), None).await.0, 0);
        waits().await;
        assert_eq!(hears(Some("site"), None).await.0, 1);
        let passed = (0, Some("Release v0.3.0 passed.".to_owned()));
        assert_eq!(hears(None, Some(BuildOutcome::Passed)).await, passed);
    }

    #[tokio::test]
    async fn a_wait_for_checks_without_a_pull_request_is_for_the_last_push() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let worker = local_device.worker();
        let mut state = local_device.state();
        let project = Project {
            remote: Some("https://github.com/acme/api.git".into()),
            ..Project::default()
        };
        let id = worker.project(thread).unwrap();
        state.projects.insert(id, project);
        local_device.set_state(state);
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
            WatchTarget::commit("acme/api", &commit).unwrap()
        };
        let fails = async |of: &WatchTarget| {
            let check = Check {
                name: "build".into(),
                state: CheckState::Failed,
                url: None,
                took_ms: None,
                was_cancelled: false,
            };
            let built = BuildStatus {
                of: of.clone(),
                name: String::new(),
                checks: vec![check],
                ended: None,
                approval: None,
                attempt: 1,
            };
            let told = local_device
                .hears_of_a_build(now_ms(), Box::new(built))
                .await;
            told.unwrap();
        };
        let notes = |of: &WatchTarget| {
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
        tools.connect(local_device.clone());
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

        let mut state = local_device.state();
        let project = Project {
            remote: Some(fork.into()),
            ..Project::default()
        };
        state.projects.insert(ProjectId::made_at(2), project);
        let key = DeviceKey::generate().public();
        let device = Device::new("atlas".into(), DeviceKind::Computer, key);
        state.devices.insert(local_device.own(), device);
        local_device.set_state(state);
        let said = waits("checks").await.unwrap();
        assert!(said.contains("checks on"), "it's another project's: {said}");

        let run = json!({
            "on": ["https://github.com/acme/api/actions/runs/7"], "why": "the release build.",
        });
        let said: serde_json::Value =
            serde_json::from_str(&tools.run(thread, "wait", run).await.unwrap()).unwrap();
        assert_eq!(said["waiting_for"], json!(["the release build"]));
    }
}
