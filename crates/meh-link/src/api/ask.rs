use super::{
    Listed, StartThread, ThreadCommand, UsableProfile,
    order::{Commits, Describe, Finished},
    usage::{self, TurnUsed},
};
use crate::{
    answer::{Request, requests},
    load::{Load, Moment},
    place::Computer,
    search,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    known::Known,
    pr::{NewPr, PrChange, PrDetail, PrId},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownComputer {
    #[serde(flatten)]
    pub its: Computer,
    #[serde(default)]
    pub gone_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownThread {
    #[serde(flatten)]
    pub listed: Listed,
    #[serde(default)]
    pub branch: Option<String>,
}

requests! {
    #[serde(tag = "ask", rename_all = "snake_case")]
    pub enum Ask {
        Computers { project: ProjectId } => Vec<KnownComputer>;
        Profiles {
            project: ProjectId,
            #[serde(default)]
            only: Option<ProfileId>,
        } => Vec<UsableProfile>;
        Threads { project: ProjectId } => BTreeMap<ThreadId, KnownThread>;
        Start { start: Box<StartThread>, from: super::Commits } => DeviceId;
        Thread { thread: ThreadId, command: ThreadCommand } => <ThreadCommand as Request>::Reply;
        Search { search: search::Search } => search::Searched;
        Pr { pr: PrId, at_most_ms: u64 } => Known<PrDetail>;
        OpenPr { new: Box<NewPr> } => Known<PrDetail>;
        ChangePr { pr: PrId, change: PrChange } => Known<PrDetail>;
        #[serde(rename = "github_token")]
        GitHubToken {} => ();
        TurnsUsed {
            ledger: String,
            turns: Vec<TurnUsed>,
        } => u64;
        ThreadUsed { thread: ThreadId } => usage::ThreadUsed;
        Measured {
            load: Load,
            moments: Vec<Moment>,
            memory: BTreeMap<ThreadId, u64>,
            #[serde(default)]
            disk: Option<BTreeMap<ThreadId, u64>>,
        } => ();
        Describe;
        Commits;
        Finished;
    }
}
