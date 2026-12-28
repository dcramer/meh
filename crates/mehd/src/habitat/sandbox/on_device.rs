use super::{
    egress_proxy::{EgressProxyConfig, ProxyHost},
    layout::{SandboxLayout, list_sandbox_threads},
    starting::{Grounds, SandboxLauncher},
};
use crate::{
    adapter::Reply,
    habitat::{LivesIn, Worktree, measured},
    runner::multi_runtime::{SandboxHandle, SandboxProvider},
};
use meh_link::habitat::WhyNot;
use meh_proto::id::ThreadId;
use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub trait Lodgers: Send + Sync {
    fn lives_in(&self, thread: ThreadId) -> Result<Option<(Worktree, LivesIn)>, String>;
}

pub trait Landlord: ProxyHost {
    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String>;

    fn read_by_extensions(&self) -> Vec<PathBuf> {
        vec![]
    }
}

pub struct OnDevice {
    grounds: Arc<Grounds>,
    lodgers: Arc<dyn Lodgers>,
    known: Mutex<HashMap<ThreadId, Option<Arc<SandboxLauncher>>>>,
}

impl OnDevice {
    pub fn new(grounds: Grounds, lodgers: Arc<dyn Lodgers>) -> Self {
        Self {
            grounds: Arc::new(grounds),
            lodgers,
            known: Mutex::default(),
        }
    }

    fn place_of(&self, thread: ThreadId) -> Result<Option<Arc<SandboxLauncher>>, String> {
        if let Some(known) = self.known.lock().unwrap().get(&thread) {
            return Ok(known.clone());
        }
        let Some((tree, lives_in)) = self.lodgers.lives_in(thread)? else {
            return match SandboxLayout::for_thread(&self.grounds.home.rooms(), thread).exists() {
                true => Err("a sandbox has no thread".to_owned()),
                false => Ok(None),
            };
        };
        let place = match lives_in {
            LivesIn::Host | LivesIn::Folder | LivesIn::Space => None,
            LivesIn::Sandbox(instance) => {
                let (grounds, work) = (self.grounds.clone(), measured(&tree));
                Some(Arc::new(SandboxLauncher::new(
                    grounds, thread, instance, work,
                )))
            }
        };
        let mut known = self.known.lock().unwrap();
        Ok(known.entry(thread).or_insert(place).clone())
    }
}

impl SandboxProvider for OnDevice {
    fn check_available(&self) -> Reply<'_, (), WhyNot> {
        self.grounds.isolation.check_available()
    }

    fn existing_threads(&self) -> BTreeSet<ThreadId> {
        list_sandbox_threads(&self.grounds.home.rooms())
    }

    fn sandbox_for(&self, thread: ThreadId) -> Result<Option<Arc<dyn SandboxHandle>>, String> {
        let place = self.place_of(thread)?;
        Ok(place.map(|sandbox| sandbox as Arc<dyn SandboxHandle>))
    }

    fn forget_thread(&self, thread: ThreadId) {
        self.known.lock().unwrap().remove(&thread);
    }
}
