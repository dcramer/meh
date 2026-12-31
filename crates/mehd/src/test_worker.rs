use crate::{
    adapter::{Catalog, Command, Inspected, Launch, NotStarted, Prepared, Reply},
    local_device::LocalDevice,
    runner::{
        ProgramMatch, RunningScript, Runtime, SignInSpec, StartResult, StartScript, StartSession,
        TelemetryConfig, Uses,
    },
    store::Store,
    worker::Worker,
};
use meh_daemon_common::home::Home;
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
pub struct StubRuntime {
    screens: Mutex<BTreeMap<ThreadId, BTreeSet<ScreenRef>>>,
    screens_changed: watch::Sender<()>,
    telemetry: Mutex<Vec<TelemetryConfig>>,
}

impl StubRuntime {
    pub fn set_open_screens(&self, thread: ThreadId, all: impl IntoIterator<Item = ScreenRef>) {
        self.screens
            .lock()
            .unwrap()
            .insert(thread, all.into_iter().collect());
        self.screens_changed.send_replace(());
    }

    pub fn telemetry_updates(&self) -> Vec<TelemetryConfig> {
        self.telemetry.lock().unwrap().clone()
    }
}

impl Catalog for StubRuntime {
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

impl Runtime for StubRuntime {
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
        self.screens.lock().unwrap().clone()
    }

    fn screens_change(&self) -> Option<watch::Receiver<()>> {
        Some(self.screens_changed.subscribe())
    }

    fn set_telemetry(&self, telemetry: TelemetryConfig) {
        self.telemetry.lock().unwrap().push(telemetry);
    }
}

pub fn worker() -> Worker {
    let runtime = Arc::new(StubRuntime::default());
    Worker::start(Store::in_memory().unwrap(), runtime.clone(), runtime).unwrap()
}

pub fn local_device(folder: &Path) -> LocalDevice {
    local_device_with_catalog(folder, Arc::new(StubRuntime::default()))
}

pub fn local_device_with_catalog(folder: &Path, catalog: Arc<dyn Catalog>) -> LocalDevice {
    local_device_with_runtime(folder, catalog, Arc::new(StubRuntime::default()))
}

pub fn local_device_with_runtime(
    folder: &Path,
    catalog: Arc<dyn Catalog>,
    runtime: Arc<StubRuntime>,
) -> LocalDevice {
    let (home, user) = (Home(folder.join("home")), folder.join("user"));
    std::fs::create_dir_all(&user).unwrap();
    LocalDevice::new(DeviceId::made_at(1), home, user, worker(), catalog, runtime).unwrap()
}

pub fn restart_local_device(before: &LocalDevice) -> LocalDevice {
    restart_local_device_with_runtime(before, Arc::new(StubRuntime::default()))
}

pub fn restart_local_device_with_runtime(
    before: &LocalDevice,
    runtime: Arc<StubRuntime>,
) -> LocalDevice {
    let (home, worker) = (before.home().clone(), before.worker().clone());
    let user = home.0.with_file_name("user");
    LocalDevice::new(before.own(), home, user, worker, runtime.clone(), runtime).unwrap()
}
