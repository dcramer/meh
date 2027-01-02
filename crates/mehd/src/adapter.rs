pub mod agents;
pub mod title;

use crate::{
    harness::Described,
    install::{self, Program},
    local_device::SessionPlace,
    processes::Environment,
    runner::{PlanSpec, SignInSpec, StartSession},
};
pub use meh_daemon_common::mcp::Refusal;
pub use meh_harness::{
    Asks, Inspected, Known, NotStarted, Output, Reply, Work, new_uuid, param_allowlist,
    runs_nothing_in_the_background, says_its_limits_as_it_works, sessions, skills,
};
use meh_link::release::Version;
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{ProfileId, ThreadId},
    profile::Harness,
    quota::Reading,
    usage_totals::UsageTotals,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub struct Launch {
    pub thread: ThreadId,
    pub title: Option<String>,
    pub profile: ProfileId,
    pub folder: PathBuf,
    pub resume: Option<String>,
    pub counted: UsageTotals,
    pub has_no_plans: bool,
    pub choice: ModelChoice,
    pub port: Option<u16>,
}

pub enum Prepared {
    Ready {
        spec: Box<StartSession>,
        hold: Option<Program>,
    },
    NotSignedIn,
}

pub trait Catalog: Send + Sync {
    fn prepare(&self, launch: Launch) -> Reply<'_, Prepared, NotStarted>;
    fn why_session_gone(
        &self,
        _thread: ThreadId,
        _profile: ProfileId,
        _session: String,
    ) -> Reply<'_, NotStarted> {
        Box::pin(async { Ok(NotStarted::SessionGone) })
    }
    fn is_outdated(&self, _harness: Harness, _running: Option<Version>) -> bool {
        false
    }
    fn paid_with(&self, _: ProfileId) -> Option<String> {
        None
    }
    fn env_hash(&self, _: ProfileId) -> Option<String> {
        None
    }
    fn ask<'a>(&'a self, _: &'a Asks) -> Reply<'a, Known> {
        Box::pin(async { Err("this agent can't say what it heard".to_owned()) })
    }
    fn about_skills(&self, _: ThreadId, _: &[Block]) -> Option<String> {
        None
    }
    fn harness(&self, _: ProfileId) -> Option<Harness> {
        None
    }
    fn is_ready(&self, _: ProfileId) -> bool {
        true
    }
    fn has_model(&self, _: ProfileId, _: &ModelChoice) -> Reply<'_, bool> {
        Box::pin(async { Ok(true) })
    }
    fn set_profile(&self, id: ProfileId, harness: Harness, sign_in: SignInSpec);
    fn expect_sign_in(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
    fn forget_keys(&self, _: &BTreeSet<ProfileId>) {}
    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignInSpec) -> Reply<'a, Inspected>;
    fn check_key<'a>(&'a self, _: Harness, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn limits(&self, _: ProfileId) -> Reply<'_, Option<Vec<Reading>>> {
        says_its_limits_as_it_works()
    }
    fn title<'a>(&'a self, _: (ThreadId, ProfileId), _: &'a str, _: &'a str) -> Reply<'a, String> {
        Box::pin(async { Err("this agent can't write titles".to_owned()) })
    }
    fn suggest_title<'a>(
        &'a self,
        of: (ThreadId, ProfileId),
        model: &'a str,
        asked: &'a str,
        _avoid: Option<&'a str>,
    ) -> Reply<'a, String> {
        self.title(of, model, asked)
    }
    fn plan(&self, _name: &str) -> PlanSpec {
        PlanSpec::default()
    }
    fn agents(&self) -> Option<install::Agents> {
        None
    }
    fn stop(&self) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn prepare_install(&self, _: Harness) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn install(&self, _: Harness) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn set_managed(&self, _: Harness, _: bool) {}
    fn set_managed_all(&self, _: BTreeSet<Harness>) {}
    fn managed_agents(&self) -> BTreeSet<Harness> {
        BTreeSet::new()
    }
    fn notify_search_path_changed(&self) {}
    fn tries_again(&self, _: Harness) {}
    fn hear_newest(&self, _: BTreeMap<String, String>) {}
    fn hears_of_agents(&self, _: Described) {}
    fn update(&self, _: Harness) -> Result<(), String> {
        Ok(())
    }
    fn node(&self) -> Reply<'_, PathBuf> {
        Box::pin(async { Ok("node".into()) })
    }
    fn forget<'a>(&'a self, _: ProfileId, sessions: &'a [String]) -> Reply<'a, Vec<String>> {
        Box::pin(async { Ok(sessions.to_vec()) })
    }
    fn forget_at<'a>(
        &'a self,
        profile: ProfileId,
        _: Option<&'a SessionPlace>,
        sessions: &'a [String],
    ) -> Reply<'a, Vec<String>> {
        self.forget(profile, sessions)
    }
    fn sign_in(&self, harness: Harness, home: Option<&Path>) -> Result<Command, String>;
    fn cleared_env(&self, _: Harness) -> Vec<String> {
        vec![]
    }
    fn sign_in_words(&self, _: ThreadId, _: ProfileId, _device: &str) -> String {
        "Sign in again".to_owned()
    }
    fn sign_out(&self, _: Harness, _home: Option<&Path>) -> Option<String> {
        None
    }
}

pub type Command = (Vec<String>, Environment);
