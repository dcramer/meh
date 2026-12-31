use super::RetryBackoff;
use crate::{local_device::LocalDevice, log_error, store::sessions::Left, worker::WorkerError};
use meh_daemon_common::update::rollback::is_on_trial;
use meh_proto::id::ProfileId;
use std::{collections::BTreeMap, time::Instant};

const MOST_AT_ONCE: usize = 20;

impl LocalDevice {
    pub(super) async fn forget_sessions(
        &self,
        backoff: &mut RetryBackoff<Left>,
    ) -> Result<(), WorkerError> {
        let mut of = BTreeMap::<ProfileId, Vec<Left>>::new();
        for (profile, left) in self.worker().look_up(|reads| reads.sessions_left())? {
            if !backoff.is_backing_off(&left, Instant::now()) {
                of.entry(profile).or_default().push(left);
            }
        }
        if of.is_empty() || is_on_trial(self.home()) {
            return Ok(());
        }
        for (profile, mut left) in of {
            let place = self.session_place(profile);
            left.sort_by_key(|its| backoff.has_failed(its));
            let now = &left[..left.len().min(MOST_AT_ONCE)];
            let gone = self.worker().forget_sessions_at(profile, place, now).await;
            let gone = log_error("couldn't delete agents' sessions", gone);
            if gone.is_some() {
                left.truncate(MOST_AT_ONCE);
            }
            let gone = gone.unwrap_or_default();
            if !gone.is_empty() {
                self.measures_soon();
            }
            for its in left {
                match gone.contains(&its) {
                    true => backoff.clear(&its),
                    false => backoff.record_failure(its, Instant::now()),
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        adapter::agents::{Agents, Programs},
        agent_socket::AgentSocket,
        habitat::HabitatLocation,
        install::Installer,
        local_device::LocalDevice,
        store::{Local, Store},
        test_worker::StubRuntime,
        tools::Tools,
        worker::Worker,
    };
    use meh_daemon_common::{home::Home, secrets::account_name};
    use meh_link::shared::{Profile, State};
    use meh_proto::{
        event::{Archived, EventKind},
        id::{DeviceId, ProfileId, ProjectId, ThreadId},
        profile::{Account, Harness},
    };
    use std::{path::Path, sync::Arc};

    const SESSION: &str = "019da681-1ae0-76b0-9d70-bf5ca4ed5d74";
    const OTHER: &str = "019d9c14-2b09-7e83-af9d-ee0eebf26090";
    const SHARED: &str = "019d7c7a-60a3-7a1f-a6f6-6e2e4f8a3b1c";

    fn account() -> Account {
        Account::key("sk-one-4f2a")
    }

    fn profile(_id: ProfileId, account: Account) -> Profile {
        Profile {
            name: "Claude".to_owned(),
            harness: Harness::ClaudeCode,
            account,
            group: None,
        }
    }

    fn state_with(profiles: impl IntoIterator<Item = (ProfileId, Profile)>) -> State {
        let mut state = State::default();
        state.profiles.extend(profiles);
        state
    }

    fn add_thread(store: &mut Store, thread: ThreadId, profile: ProfileId, session: &str) {
        let local = Local {
            session: Some(session.to_owned()),
            lives_in: HabitatLocation::Host,
            ..Local::default()
        };
        store
            .create(
                thread,
                ProjectId::made_at(1),
                1,
                vec![meh_testing::created_event("Thread", profile)],
                &local,
            )
            .unwrap();
    }

    fn left_store(folder: &meh_testing::TestDir, profile: ProfileId, session: &str) -> Store {
        let mut store = Store::open(&folder.join("threads.db")).unwrap();
        let thread = ThreadId::made_at(1);
        add_thread(&mut store, thread, profile, session);
        store.delete(thread, 2).unwrap();
        store
    }

    fn start(
        folder: &meh_testing::TestDir,
        store: Store,
    ) -> (LocalDevice, Arc<Agents>, Arc<StubRuntime>) {
        let home = Home(folder.join("meh"));
        let tools = Tools::new();
        let host = Arc::new(tools);
        let runtime = Arc::new(StubRuntime::default());
        let installer = Arc::new(Installer::new(folder.join("agents"), folder.join("node")));
        let programs = Programs {
            openai: String::new(),
            installer,
        };
        let agents = Arc::new(Agents::new(
            programs,
            host,
            AgentSocket::new(&folder.join("run"), folder.join("mehd")),
            runtime.clone(),
        ));
        let worker = Worker::start(store, agents.clone(), runtime.clone()).unwrap();
        let device = LocalDevice::new(
            DeviceId::made_at(1),
            home,
            folder.join("user"),
            worker,
            agents.clone(),
            runtime.clone(),
        )
        .unwrap();
        (device, agents, runtime)
    }

    fn restart(
        device: &LocalDevice,
        agents: Arc<Agents>,
        runtime: Arc<StubRuntime>,
    ) -> LocalDevice {
        LocalDevice::new(
            device.own(),
            device.home().clone(),
            device.user().to_owned(),
            device.worker().clone(),
            agents,
            runtime,
        )
        .unwrap()
    }

    fn session_file(folder: &Path, session: &str) -> std::path::PathBuf {
        let projects = folder.join("projects/-home-dana-api");
        std::fs::create_dir_all(&projects).unwrap();
        let file = projects.join(format!("{session}.jsonl"));
        std::fs::write(&file, "{}").unwrap();
        file
    }

    fn folder_for(folder: &meh_testing::TestDir, profile: &Profile) -> std::path::PathBuf {
        folder
            .join("meh/accounts")
            .join(account_name(profile).unwrap())
    }

    async fn clean(device: &LocalDevice) {
        let mut backoff = RetryBackoff::default();
        device.forget_sessions(&mut backoff).await.unwrap();
    }

    #[tokio::test]
    async fn a_session_goes_without_its_key_or_gateway_after_a_restart() {
        let folder = meh_testing::TestDir::new();
        let id = ProfileId::made_at(1);
        let profile = profile(id, account());
        let store = left_store(&folder, id, SESSION);
        let (device, agents, runtime) = start(&folder, store);
        device.set_state(state_with([(id, profile.clone())]));
        let file = session_file(&folder_for(&folder, &profile), SESSION);
        let left = || {
            device
                .worker()
                .look_up(|reads| reads.sessions_left())
                .unwrap()
        };
        assert_eq!(left().len(), 1);
        let restarted = restart(&device, agents, runtime);
        clean(&restarted).await;
        assert!(!file.exists());
        assert_eq!(
            restarted
                .worker()
                .look_up(|reads| reads.sessions_left())
                .unwrap(),
            []
        );
    }

    #[tokio::test]
    async fn a_session_goes_after_its_profile_is_removed() {
        let folder = meh_testing::TestDir::new();
        let id = ProfileId::made_at(1);
        let profile = profile(id, account());
        let store = left_store(&folder, id, SESSION);
        let (device, agents, runtime) = start(&folder, store);
        device.set_state(state_with([(id, profile.clone())]));
        device.set_state(State::default());
        let file = session_file(&folder_for(&folder, &profile), SESSION);

        let restarted = restart(&device, agents, runtime);
        clean(&restarted).await;
        assert!(!file.exists());
        assert_eq!(
            restarted
                .worker()
                .look_up(|reads| reads.sessions_left())
                .unwrap(),
            []
        );
    }

    #[tokio::test]
    async fn a_session_whose_removed_profiles_folder_is_gone_is_forgotten() {
        let folder = meh_testing::TestDir::new();
        let id = ProfileId::made_at(1);
        let profile = profile(id, account());
        let store = left_store(&folder, id, SESSION);
        let (device, _agents, _runtime) = start(&folder, store);
        device.set_state(state_with([(id, profile.clone())]));
        device.set_state(State::default());
        let directory = folder_for(&folder, &profile);
        if directory.exists() {
            std::fs::remove_dir_all(&directory).unwrap();
        }
        assert!(!directory.exists());
        clean(&device).await;
        assert_eq!(
            device
                .worker()
                .look_up(|reads| reads.sessions_left())
                .unwrap(),
            []
        );
    }

    #[tokio::test]
    async fn a_session_already_gone_is_forgotten() {
        let folder = meh_testing::TestDir::new();
        let id = ProfileId::made_at(1);
        let profile = profile(id, account());
        let store = left_store(&folder, id, SESSION);
        let (device, _agents, _runtime) = start(&folder, store);
        device.set_state(state_with([(id, profile)]));
        clean(&device).await;
        assert_eq!(
            device
                .worker()
                .look_up(|reads| reads.sessions_left())
                .unwrap(),
            []
        );
    }

    #[tokio::test]
    async fn another_threads_or_profiles_session_stays() {
        let folder = meh_testing::TestDir::new();
        let (first, second) = (ProfileId::made_at(1), ProfileId::made_at(2));
        let one = profile(first, account());
        let two = profile(second, account());
        let directory = folder_for(&folder, &one);
        let mut store = Store::open(&folder.join("threads.db")).unwrap();

        let deleted = ThreadId::made_at(1);
        add_thread(&mut store, deleted, first, SESSION);
        store.delete(deleted, 2).unwrap();

        let other_profile = ThreadId::made_at(2);
        add_thread(&mut store, other_profile, second, OTHER);

        let archived = ThreadId::made_at(3);
        add_thread(&mut store, archived, first, SHARED);
        store
            .append(archived, 3, EventKind::archived(Archived::ByHand))
            .unwrap();
        let also_deleted = ThreadId::made_at(4);
        add_thread(&mut store, also_deleted, second, SHARED);
        store.delete(also_deleted, 4).unwrap();

        let (device, _agents, _runtime) = start(&folder, store);
        device.set_state(state_with([(first, one), (second, two)]));
        let deleted_file = session_file(&directory, SESSION);
        let other_file = session_file(&directory, OTHER);
        let shared_file = session_file(&directory, SHARED);

        let before = device
            .worker()
            .look_up(|reads| reads.sessions_left())
            .unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].1.session, SESSION);

        clean(&device).await;
        assert!(!deleted_file.exists());
        assert!(other_file.exists(), "another profile's session stays");
        assert!(shared_file.exists(), "an archived thread's session stays");
    }
}
