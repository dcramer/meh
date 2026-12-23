pub mod agents;
pub mod title;

pub use crate::mcp::Refusal;
use crate::{
    harness::on_device,
    install::{self, Program},
    processes::{self, Environment},
    runner::{PlanSpec, ProgramMatch, SignInSpec, StartSession},
};
pub use meh_harness::{
    Asks, Inspected, ItsSkills, Known, Looks, NotStarted, Output, Reply, Work, new_uuid, retrying,
    runs_nothing_in_the_background, says_its_limits_as_it_works, sessions, skills, terms,
};
use meh_link::release::Version;
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{ProfileId, ThreadId},
    profile::Harness,
    quota::Reading,
    skills::Skill,
    tally::Tally,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub fn settings_folder(of: Harness, sign_in: &SignInSpec) -> PathBuf {
    sign_in.folder(&*on_device(of))
}

pub struct Launch {
    pub thread: ThreadId,
    pub title: Option<String>,
    pub profile: ProfileId,
    pub folder: PathBuf,
    pub resume: Option<String>,
    pub counted: Tally,
    pub has_no_plans: bool,
    pub choice: ModelChoice,
    pub port: Option<u16>,
}

pub enum Prepared {
    Ready {
        spec: Box<StartSession>,
        program_match: Option<ProgramMatch>,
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
    fn set_profile(&self, id: ProfileId, harness: Harness, sign_in: SignInSpec);
    fn expect_sign_in(&self, _: ProfileId, _: Harness, _: Option<PathBuf>) {}
    fn forget_keys(&self, _: &BTreeSet<ProfileId>) {}
    fn inspect<'a>(&'a self, harness: Harness, sign_in: &'a SignInSpec) -> Reply<'a, Inspected>;
    fn skills<'a>(&'a self, _: &'a Looks) -> Reply<'a, Vec<Skill>> {
        Box::pin(async { Ok(vec![]) })
    }
    fn check_key<'a>(&'a self, _: Harness, _: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn limits(&self, _: ProfileId) -> Reply<'_, Option<Vec<Reading>>> {
        says_its_limits_as_it_works()
    }
    fn title<'a>(&'a self, _: (ThreadId, ProfileId), _: &'a str, _: &'a str) -> Reply<'a, String> {
        Box::pin(async { Err("this agent can't write titles".to_owned()) })
    }
    fn environment(&self, thread: ThreadId, port: Option<u16>) -> Environment {
        processes::environment(thread, port)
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
    fn install(&self, _: Harness) -> Reply<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn hear_newest(&self, _: BTreeMap<String, String>) {}
    fn adapters_are_made_for(&self, _: BTreeMap<Harness, Version>) {}
    fn update(&self, _: Harness) -> Result<(), String> {
        Ok(())
    }
    fn node(&self) -> Reply<'_, PathBuf> {
        Box::pin(async { Ok("node".into()) })
    }
    fn forget<'a>(&'a self, _: ProfileId, _session: &'a str) -> Reply<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn sign_in(&self, harness: Harness, home: Option<&Path>) -> Result<Command, String>;
    fn sign_in_words(&self, _: ThreadId, _: ProfileId, _device: &str) -> String {
        "Sign in again".to_owned()
    }
    fn sign_out(&self, _: Harness, _home: Option<&Path>) -> Option<String> {
        None
    }
}

pub type Command = (Vec<String>, Environment);
