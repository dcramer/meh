use crate::{
    adapter::{Catalog, Command, Inspected, Launch, NotStarted, Prepared, Reply},
    home::Home,
    outpost::Outpost,
    runner::{
        ProgramMatch, RunningScript, Runtime, SignInSpec, StartResult, StartScript, StartSession,
        Uses,
    },
    store::Store,
    worker::Worker,
};
use meh_link::api::ScreenRef;
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    profile::Harness,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

#[derive(Default)]
pub struct NoAgents {
    open: Mutex<BTreeMap<ThreadId, BTreeSet<ScreenRef>>>,
    said: watch::Sender<()>,
}

impl NoAgents {
    pub fn has_open(&self, thread: ThreadId, all: impl IntoIterator<Item = ScreenRef>) {
        self.open
            .lock()
            .unwrap()
            .insert(thread, all.into_iter().collect());
        self.said.send_replace(());
    }
}

impl Catalog for NoAgents {
    fn prepare(&self, _: Launch) -> Reply<'_, Prepared, NotStarted> {
        unreachable!()
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
    fn inspect<'a>(&'a self, _: Harness, _: &'a SignInSpec) -> Reply<'a, Inspected> {
        Box::pin(async { Err("there are no agents".to_owned()) })
    }
    fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<Command, String> {
        unreachable!()
    }
}

impl Runtime for NoAgents {
    fn start_session(&self, _: StartSession, _: Option<ProgramMatch>) -> Reply<'_, StartResult> {
        unreachable!()
    }
    fn start_script(&self, _: StartScript) -> Reply<'_, RunningScript> {
        unreachable!()
    }
    fn stop_processes<'a>(&'a self, _: &'a [ThreadId], _: Option<ProgramMatch>) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn runners(&self) -> Vec<u32> {
        vec![]
    }

    fn uses(&self) -> Reply<'_, Uses> {
        Box::pin(async { Ok(Uses::default()) })
    }

    fn all_screens(&self) -> BTreeMap<ThreadId, BTreeSet<ScreenRef>> {
        self.open.lock().unwrap().clone()
    }

    fn screens_change(&self) -> Option<watch::Receiver<()>> {
        Some(self.said.subscribe())
    }
}

pub fn worker() -> Worker {
    let none = Arc::new(NoAgents::default());
    Worker::start(Store::in_memory().unwrap(), none.clone(), none).unwrap()
}

pub fn outpost(folder: &Path) -> Outpost {
    outpost_with(folder, Arc::new(NoAgents::default()))
}

pub fn outpost_with(folder: &Path, catalog: Arc<dyn Catalog>) -> Outpost {
    outpost_on(folder, catalog, Arc::new(NoAgents::default()))
}

pub fn outpost_on(folder: &Path, catalog: Arc<dyn Catalog>, runtime: Arc<NoAgents>) -> Outpost {
    let (home, user) = (Home(folder.join("home")), folder.join("user"));
    std::fs::create_dir_all(&user).unwrap();
    Outpost::new(DeviceId::made_at(1), home, user, worker(), catalog, runtime).unwrap()
}

pub fn after_a_restart(before: &Outpost) -> Outpost {
    after_a_restart_on(before, Arc::new(NoAgents::default()))
}

pub fn after_a_restart_on(before: &Outpost, runtime: Arc<NoAgents>) -> Outpost {
    let (home, worker) = (before.home().clone(), before.worker().clone());
    let user = home.0.with_file_name("user");
    Outpost::new(before.own(), home, user, worker, runtime.clone(), runtime).unwrap()
}
