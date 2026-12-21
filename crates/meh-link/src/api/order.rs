use super::{
    BlobReply, ConnectorUse, ForThread, FoundAccount, Lent, StartThread, WorkerCommand,
    parcels::Parcel,
};
use crate::{
    answer::{Answer, requests, sent},
    pairing::Bytes,
    search, shared,
};
use meh_proto::{
    event::Event,
    id::{BlobId, ConnectorId, DeviceId, ParcelId, ProjectId, ThreadId, WaitId},
    known::Known,
    outline,
    pr::PrDetail,
    profile::Account,
    thread,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub id: u64,
    pub device: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
    #[serde(flatten)]
    pub what: What,
}

impl What {
    pub fn method(&self) -> String {
        let what: &'static str = self.into();
        match self {
            Self::Thread(thread) => thread.command.method(),
            Self::Worker(worker) => worker.command.method(),
            _ => what.to_owned(),
        }
    }
}

requests! {
    #[serde(tag = "what", rename_all = "snake_case")]
    pub enum What {
        State { state: Box<shared::State> } => ();
        Release { release: String } => ();
        Notice { notice: String } => ();
        NewestAgents { newest: BTreeMap<String, String> } => ();
        Lend { lent: Lent } => ();
        TryChatGpt { account: Account, lent: Lent } => FoundAccount;
        LookAtConnector { connector: ConnectorId, lent: Lent } => ConnectorUse;
        DescribeConnector { connector: ConnectorId } => super::tools::ConnectorTools;
        FileOfSkill {
            connector: ConnectorId,
            uri: String,
            sum: String,
            path: String,
            lent: Lent,
        } => String;
        CallsOfConnector { connector: ConnectorId, most: usize } => Vec<super::calls::Call>;
        LookAtFolder { path: String } => super::SeenFolder;
        MakeProject {
            project: ProjectId,
            name: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            path: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            commit: Option<String>,
        } => super::MadeProject;
        SecretsOfFound { found: String } => BTreeMap<String, String>;
        TakeOver { to: Box<super::Moved>, size: u64 } => ();
        Moved { to: Box<super::Moved> } => ();
        Pr {
            pr: Box<Known<PrDetail>>,
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            looked_for: BTreeMap<ThreadId, Vec<WaitId>>,
        } => ();
        Others {
            thread: ThreadId,
            waits: Vec<WaitId>,
            are: BTreeMap<ThreadId, Option<super::Listed>>,
        } => ();
        FoundPr { thread: ThreadId, pr: Box<Known<PrDetail>> } => ();
        Skills { packs: BTreeMap<String, String> } => ();
        Start {
            start: Box<StartThread>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            from: Option<super::Commits>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            extension: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            parcel: Option<Parcel>,
        } => ThreadId;
        StartInSandbox { start: Start } => ThreadId;
        Thread {
            thread: ThreadId,
            command: ForThread,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            parcel: Option<Parcel>,
        };
        Worker { command: WorkerCommand };
        ShowScreen { screen: super::screen::FollowScreen, to: String } => ();
        Read {
            thread: ThreadId,
            after: u64,
            limit: usize,
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            brief: bool,
        } => Vec<Event>;
        Turns {
            thread: ThreadId,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            before: Option<u64>,
            limit: usize,
        } => super::TurnPage;
        Turn { thread: ThreadId, at: u64 } => Option<outline::Turn>;
        Trail { thread: ThreadId } => thread::Trail;
        Blob { thread: ThreadId, blob: BlobId } => BlobReply;
        Watch { thread: ThreadId, watch: bool } => ();
        Answered {
            ask: u64,
            #[serde(flatten, with = "sent")]
            result: Answer,
        } => ();
        Describe {
            thread: ThreadId,
            limit: usize,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            at: Option<u64>,
        } => String;
        Search { search: super::threads::SearchThreads } => Vec<search::Hit>;
        Commits { thread: ThreadId } => super::Commits;
        ParcelPart { thread: ThreadId, parcel: ParcelId, file: usize, at: u64 } => Bytes;
        Finished { finished: super::Finished } => ();
        ArchiveWithParent { thread: ThreadId } => ();
    }
}

impl Thread {
    pub fn new(thread: ThreadId, command: impl Into<ForThread>) -> Self {
        Self {
            thread,
            command: command.into(),
            parcel: None,
        }
    }
}
