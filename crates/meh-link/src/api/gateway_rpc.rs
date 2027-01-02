use super::{
    ConnectorUse, FoundAccount, Lent, StartThread, ThreadRequest, WorkerCommand,
    file_transfer::FileBundle,
    files::{About, Had, Wanted},
    spaces::{SpaceInputs, StartSpace},
};
use crate::{
    rpc::{RpcResult, requests, sent},
    search,
    shared::{self, SkillOrigin},
};
use meh_proto::{
    artifact::ArtifactDiagnostic,
    cached::Cached,
    ci_watch::BuildStatus,
    compact_events,
    event::Event,
    extension::OfferedModel,
    id::{ArtifactId, ConnectorId, DeviceId, ProjectId, SpaceId, ThreadId, WaitId},
    pr::PrDetail,
    profile::Account,
    shown_item::ShownItemRef,
    thread,
};
use serde::{Deserialize, Deserializer, Serialize, de::Error};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GatewayEnvelope {
    pub id: u64,
    pub device: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
    #[serde(flatten)]
    pub what: GatewayRequest,
}

impl GatewayRequest {
    pub fn method(&self) -> String {
        let what: &'static str = self.into();
        match self {
            Self::Thread(thread) => thread.command.method(),
            Self::Worker(worker) => worker.command.method(),
            _ => what.to_owned(),
        }
    }
}

impl Lend {
    pub fn nothing() -> Self {
        Self {
            lent: Lent::default(),
            signed_in_ms: BTreeMap::new(),
            offers: BTreeMap::new(),
            expiries_ms: BTreeMap::new(),
        }
    }
}

requests! {
    #[serde(tag = "what", rename_all = "snake_case")]
    pub enum GatewayRequest {
        State { state: Box<shared::State> } => ();
        Notice { notice: String } => ();
        NewestAgents { newest: BTreeMap<String, String> } => ();
        Lend {
            lent: Lent,
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            signed_in_ms: BTreeMap<ConnectorId, u64>,
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            offers: BTreeMap<String, Vec<OfferedModel>>,
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            expiries_ms: BTreeMap<String, u64>,
        } => ();
        TryChatGpt { account: Account, lent: Lent } => FoundAccount;
        LookAtConnector { connector: ConnectorId, lent: Lent } => ConnectorUse;
        CancelElicitation {
            thread: ThreadId,
            call: meh_proto::id::QuestionId,
            sequence: u64,
        } => ();
        Elicit {
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sequence: Option<u64>,
            thread: ThreadId,
            call: meh_proto::id::QuestionId,
            params: serde_json::Value,
        } => serde_json::Value;
        DescribeConnector { connector: ConnectorId } => super::tools::ConnectorTools;
        CopyOfSkill {
            connector: ConnectorId,
            uri: String,
            sum: String,
            lent: Lent,
        } => String;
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
            pr: Box<Cached<PrDetail>>,
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            looked_for: BTreeMap<ThreadId, Vec<WaitId>>,
        } => ();
        Prs { each: Vec<super::HeardPr> } => ();
        Checked { at_ms: u64, is: Box<BuildStatus> } => ();
        Others {
            thread: ThreadId,
            waits: Vec<WaitId>,
            are: BTreeMap<ThreadId, Option<super::Listed>>,
        } => ();
        FoundPr { thread: ThreadId, pr: Box<Cached<PrDetail>> } => ();
        Skills {
            #[serde(default, deserialize_with = "none_as_it_was_before")]
            skills: Vec<GivenSkill>,
        } => ();
        Start {
            start: Box<StartThread>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            from: Option<super::Commits>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            extension: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            parcel: Option<FileBundle>,
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            in_another_project: bool,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            automation: Option<super::automations::AutomationRunContext>,
        } => ThreadId;
        StartInSandbox { start: Start } => ThreadId;
        Thread {
            thread: ThreadId,
            command: ThreadRequest,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            parcel: Option<FileBundle>,
        };
        Worker { command: WorkerCommand };
        ShowScreen { screen: super::screen::FollowScreen, to: String } => ();
        ConnectToPort { thread: ThreadId, port: u16, to: String } => ();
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
        Turn { thread: ThreadId, at: u64 } => Option<compact_events::Turn>;
        WidgetSteps {
            thread: ThreadId,
            first: u64,
            last: u64,
            #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
            tools: BTreeMap<String, Vec<String>>,
            limit: usize,
        } => WidgetStepsReply;
        Trail { thread: ThreadId } => thread::ActivityLog;
        Things {
            thread: ThreadId,
            #[serde(default, skip_serializing_if = "String::is_empty")]
            words: String,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            before: Option<ShownItemRef>,
            limit: usize,
        } => super::threads::ThingPage;
        FindInThread {
            thread: ThreadId,
            words: String,
            #[serde(default)]
            after: u64,
        } => super::threads::FoundInThread;
        SendFile {
            file: Wanted,
            #[serde(default)]
            had: Had,
            to: String,
        } => About;
        Watch { thread: ThreadId, watch: bool } => ();
        Answered {
            ask: u64,
            #[serde(flatten, with = "sent")]
            result: RpcResult,
        } => ();
        Describe {
            thread: ThreadId,
            limit: usize,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            at: Option<u64>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            text_offset: Option<usize>,
        } => String;
        Search {
            search: super::threads::SearchThreads,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            targets: Option<Vec<thread::ThreadTarget>>,
        } => Vec<search::Hit>;
        Commits { thread: ThreadId } => super::Commits;
        Finished { finished: super::Finished } => ();
        ArchiveWithParent { thread: ThreadId } => ();
        Spaces { spaces: BTreeMap<SpaceId, SpaceInputs> } => ();
        StartSpace => ThreadId;
        SurfaceArtifactDiagnostic {
            thread: ThreadId,
            artifact: ArtifactId,
            name: String,
            version: u64,
            diagnostic: ArtifactDiagnostic,
        } => ();
    }
}

impl Thread {
    pub fn new(thread: ThreadId, command: impl Into<ThreadRequest>) -> Self {
        Self {
            thread,
            command: command.into(),
            parcel: None,
        }
    }
}

fn none_as_it_was_before<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<GivenSkill>, D::Error> {
    let its = serde_json::Value::deserialize(from)?;
    match its.is_object() {
        true => Ok(vec![]),
        false => Vec::deserialize(its).map_err(D::Error::custom),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WidgetStepsReply {
    #[serde(default)]
    pub events: Vec<Event>,
    #[serde(default)]
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GivenSkill {
    pub from: SkillOrigin,
    pub id: String,
    pub name: String,
    pub about: String,
    pub sum: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};

    #[test]
    fn a_gateway_from_before_gives_no_skills_instead_of_leaving_the_old_ones_on() {
        let given = json!({"from": SkillOrigin::Repository("acme/skills".into()),
            "id": "ship", "name": "ship", "about": "", "sum": "1"});
        for (skills, many) in [
            (json!({"packs": {"acme/skills": "1"}}), 0),
            (json!({"packs": {}, "skills": {"linear": {"ship": "1"}}}), 0),
            (json!({"skills": [given]}), 1),
        ] {
            let read: Skills = from_value(skills).unwrap();
            assert_eq!(read.skills.len(), many);
        }
    }
}
