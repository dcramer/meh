use crate::{
    adapter::{Command, Inspected, Launch, Launcher, NotStarted, Reply, Running, SignIn},
    desk::Desk,
    home::Home,
    store::Store,
    worker::Worker,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::Harness,
};
use std::{path::Path, sync::Arc};

struct NoAgents;

impl Launcher for NoAgents {
    fn launch(&self, _: Launch) -> Reply<'_, Running, NotStarted> {
        unreachable!()
    }
    fn set_profile(&self, _: ProfileId, _: Harness, _: SignIn) {}
    fn inspect<'a>(&'a self, _: Harness, _: &'a SignIn) -> Reply<'a, Inspected> {
        unreachable!()
    }
    fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<Command, String> {
        unreachable!()
    }
}

pub fn worker() -> Worker {
    Worker::start(Store::in_memory().unwrap(), Arc::new(NoAgents)).unwrap()
}

pub fn desk(folder: &Path) -> Desk {
    let (home, user) = (Home(folder.join("home")), folder.join("user"));
    std::fs::create_dir_all(&user).unwrap();
    Desk::new(
        DeviceId::made_at(1),
        home,
        user,
        worker(),
        Arc::new(NoAgents),
    )
    .unwrap()
}
