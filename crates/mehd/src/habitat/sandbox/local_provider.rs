use super::{
    egress_proxy::{EgressProxyConfig, ProxyHost},
    layout::{SandboxLayout, list_sandbox_threads},
    starting::{SandboxLauncher, SandboxRuntimeConfig},
};
use crate::{
    adapter::Reply,
    habitat::{LivesIn, Worktree, measured},
    runner::multi_runtime::{SandboxHandle, SandboxProvider},
};
use meh_link::habitat::SandboxUnavailable;
use meh_proto::id::ThreadId;
use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub trait SandboxLookup: Send + Sync {
    fn lives_in(&self, thread: ThreadId) -> Result<Option<(Worktree, LivesIn)>, String>;
}

pub trait SandboxContext: ProxyHost {
    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String>;

    fn read_by_extensions(&self) -> Vec<PathBuf> {
        vec![]
    }
}

pub struct LocalSandboxProvider {
    config: Arc<SandboxRuntimeConfig>,
    lookup: Arc<dyn SandboxLookup>,
    known: Mutex<HashMap<ThreadId, Option<Arc<SandboxLauncher>>>>,
}

impl LocalSandboxProvider {
    pub fn new(config: SandboxRuntimeConfig, lookup: Arc<dyn SandboxLookup>) -> Self {
        Self {
            config: Arc::new(config),
            lookup,
            known: Mutex::default(),
        }
    }

    fn place_of(&self, thread: ThreadId) -> Result<Option<Arc<SandboxLauncher>>, String> {
        if let Some(known) = self.known.lock().unwrap().get(&thread) {
            return Ok(known.clone());
        }
        let Some((tree, lives_in)) = self.lookup.lives_in(thread)? else {
            return match SandboxLayout::for_thread(&self.config.home.sandboxes(), thread).exists() {
                true => Err("a sandbox has no thread".to_owned()),
                false => Ok(None),
            };
        };
        let place = match lives_in {
            LivesIn::Host | LivesIn::Folder | LivesIn::Space => None,
            LivesIn::Sandbox(instance) => {
                let (config, work) = (self.config.clone(), measured(&tree));
                Some(Arc::new(SandboxLauncher::new(
                    config, thread, instance, work,
                )))
            }
        };
        let mut known = self.known.lock().unwrap();
        Ok(known.entry(thread).or_insert(place).clone())
    }
}

impl SandboxProvider for LocalSandboxProvider {
    fn check_available(&self) -> Reply<'_, (), SandboxUnavailable> {
        self.config.isolation.check_available()
    }

    fn existing_threads(&self) -> BTreeSet<ThreadId> {
        list_sandbox_threads(&self.config.home.sandboxes())
    }

    fn sandbox_for(&self, thread: ThreadId) -> Result<Option<Arc<dyn SandboxHandle>>, String> {
        let place = self.place_of(thread)?;
        Ok(place.map(|sandbox| sandbox as Arc<dyn SandboxHandle>))
    }

    fn forget_thread(&self, thread: ThreadId) {
        self.known.lock().unwrap().remove(&thread);
    }
}
