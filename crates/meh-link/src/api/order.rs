use super::{BlobReply, ConnectorUse, ForThread, FoundAccount, Lent, StartThread, WorkerCommand};
use crate::{
    answer::{Answer, requests, sent},
    pairing::Bytes,
    search, shared,
};
use meh_proto::{
    event::Event,
    id::{BlobId, ConnectorId, DeviceId, ThreadId},
    known::Known,
    outline,
    pr::PrDetail,
    profile::Account,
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
        let command: &'static str = match self {
            Self::Thread(thread) => thread.command.name(),
            Self::Worker(worker) => (&worker.command).into(),
            _ => return what.to_owned(),
        };
        format!("{what}/{command}")
    }
}

requests! {
    #[serde(tag = "what", rename_all = "snake_case")]
    pub enum What {
        State { state: Box<shared::State> } => ();
        Release { release: String } => ();
        Notice { notice: String } => ();
        Lend { lent: Lent } => ();
        TryChatGpt { account: Account, lent: Lent } => FoundAccount;
        LookAtConnector { connector: ConnectorId, lent: Lent } => ConnectorUse;
        SecretsOfFound { found: String } => BTreeMap<String, String>;
        TakeOver { to: Box<super::Moved>, database: Bytes, secrets: Lent } => ();
        Moved { to: Box<super::Moved> } => ();
        Pr { pr: Box<Known<PrDetail>> } => ();
        Start {
            start: Box<StartThread>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            from: Option<super::Commits>,
        } => ThreadId;
        Thread { thread: ThreadId, command: ForThread };
        Worker { command: WorkerCommand };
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
        Search { search: search::Search } => Vec<search::Hit>;
        Commits { thread: ThreadId } => super::Commits;
        Finished { finished: super::Finished } => ();
        ArchiveWithParent { thread: ThreadId } => ();
    }
}
