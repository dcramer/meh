use crate::{
    adapter::{Catalog, Command, Inspected, Launch, NotStarted, Prepared, Reply},
    desk::Desk,
    home::Home,
    runner::{
        ProgramMatch, RunningScript, Runtime, SignInSpec, StartResult, StartScript, StartSession,
        Uses,
    },
    store::Store,
    worker::Worker,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    profile::Harness,
};
use std::{path::Path, sync::Arc};

struct NoAgents;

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
}

pub fn worker() -> Worker {
    let none = Arc::new(NoAgents);
    Worker::start(Store::in_memory().unwrap(), none.clone(), none).unwrap()
}

pub fn desk(folder: &Path) -> Desk {
    desk_with(folder, Arc::new(NoAgents))
}

pub fn desk_with(folder: &Path, catalog: Arc<dyn Catalog>) -> Desk {
    let (home, user) = (Home(folder.join("home")), folder.join("user"));
    std::fs::create_dir_all(&user).unwrap();
    Desk::new(
        DeviceId::made_at(1),
        home,
        user,
        worker(),
        catalog,
        Arc::new(NoAgents),
    )
    .unwrap()
}

pub fn after_a_restart(before: &Desk) -> Desk {
    let none = Arc::new(NoAgents);
    let (home, worker) = (before.home().clone(), before.worker().clone());
    let user = home.0.with_file_name("user");
    Desk::new(before.own(), home, user, worker, none.clone(), none).unwrap()
}
