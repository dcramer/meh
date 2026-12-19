pub mod agents;
pub mod ask;
pub mod calls;
pub mod connectors;
pub mod endpoint;
pub mod error;
pub mod extensions;
pub mod for_thread;
pub mod for_worker;
pub mod icons;
pub mod members;
pub mod order;
pub mod profiles;
pub mod projects;
pub mod scope;
pub mod screen;
pub mod settings;
pub mod skills;
pub mod threads;
pub mod tools;
pub mod usage;
pub mod work;

pub use ask::Ask;
pub use endpoint::Endpoint;
pub use error::{ErrorCode, Problem};
pub use for_thread::{ForThread, ThreadCommand};
pub use for_worker::WorkerCommand;
pub use order::{Order, What};
pub use scope::Scope;
pub use screen::{Held, Input, MouseButton, MouseIs, OnScreen, Open, Picture, Sight};

use crate::{
    answer::{Answer, sent},
    build::{Build, Running},
    icons::Icon,
    keys::PublicKey,
    load::Load,
    notification::{Notification, Notifications},
    pairing::{Bytes, DeviceKind, Introduction, Welcome},
    release::{Version, name as version_name},
    shared::{McpServer, Profile, State, Where},
};
use meh_proto::{
    content::Block,
    event::{Event, Live, ModelChoice, Sender, SubthreadEnd},
    extension::Notes,
    hlc::Stamp,
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    outline::Turn,
    pr::{PrCard, PrId},
    profile::{Account, Harness, Model},
    quota::Reading,
    skills::Skill,
    thread::{HeldBy, Summary, WaitsForYou},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const DEFAULT_PORT: u16 = 7433;
pub const OLDEST_API: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
pub struct PairStart {
    pub message: Bytes,
    #[serde(default)]
    pub own_code: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairStarted {
    pub attempt: String,
    pub message: Bytes,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairFinish {
    pub attempt: String,
    pub introduction: Introduction,
    pub confirmation: Bytes,
    #[serde(default)]
    pub machine: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PairFinished {
    pub welcome: Welcome,
    pub confirmation: Bytes,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WantCode {
    pub code: Option<String>,
    pub kind: Option<DeviceKind>,
}

#[derive(Serialize, Deserialize)]
pub struct NewCode {
    pub code: String,
    pub expires_ms: u64,
    pub addresses: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Challenge {
    pub challenge: Bytes,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SignIn {
    pub device: DeviceId,
    pub challenge: Bytes,
    pub signature: Bytes,
    #[serde(default)]
    pub receipt: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Token {
    pub token: String,
    pub expires_in_ms: u64,
    #[serde(default)]
    pub receipt: Option<String>,
}

pub fn proof_of_key(gateway: DeviceId, challenge: &Bytes) -> Vec<u8> {
    [gateway.to_string().as_bytes(), b"\0", &challenge.0].concat()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub gateway: DeviceId,
    pub key: PublicKey,
    pub name: String,
    pub addresses: Vec<String>,
    pub certificate: Bytes,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct MoveGateway {
    pub to: DeviceId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expect {
    pub from: DeviceId,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    pub to: Moved,
    pub release: String,
    pub ticket: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TakeIn {
    pub from: DeviceId,
    pub name: String,
    pub database: Bytes,
    pub secrets: Lent,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BecomeWorker {
    pub of: DeviceId,
    pub addresses: Vec<String>,
    pub code: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settle {
    pub stays: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub state: State,
    pub newest: Option<Stamp>,
    pub threads: Threads,
    pub workers: BTreeMap<DeviceId, WorkerInfo>,
    pub quotas: BTreeMap<ProfileId, Vec<Reading>>,
    #[serde(default)]
    pub sign_ins: BTreeMap<ConnectorId, ConnectorSignIn>,
    #[serde(default)]
    pub keys: ConnectorKeys,
    #[serde(default)]
    pub signed_out: BTreeSet<ConnectorId>,
    #[serde(default)]
    pub may_still_be_let_in: BTreeSet<ConnectorId>,
    #[serde(default)]
    pub apps: BTreeMap<DeviceId, AppInfo>,
    #[serde(default)]
    pub loads: BTreeMap<DeviceId, Load>,
    #[serde(default)]
    pub prs: BTreeMap<PrId, PrCard>,
    #[serde(default)]
    pub github: GitHub,
    #[serde(default)]
    pub skills: BTreeMap<String, KnownSkills>,
    #[serde(default)]
    pub handouts: Option<Handouts>,
    #[serde(default)]
    pub notifications: Notifications,
    #[serde(default)]
    pub newest_agents: NewestAgents,
    #[serde(default)]
    pub icons: BTreeMap<String, Icon>,
    #[serde(default)]
    pub models: agents::Models,
    #[serde(default)]
    pub connector_tools: BTreeMap<ConnectorId, String>,
    #[serde(default)]
    pub connectors: BTreeMap<ConnectorId, connectors::ConnectorState>,
    #[serde(default)]
    pub work: work::Work,
}

pub type NewestAgents = BTreeMap<String, NewestAgent>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewestAgent {
    pub version: String,
    pub as_of_ms: u64,
    pub trouble: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct WhichAgent {
    pub harness: Harness,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownSkills {
    pub name: String,
    pub commit: String,
    pub skills: Vec<KnownSkill>,
    pub changed: Vec<String>,
    pub newest: String,
    pub trouble: Option<String>,
    pub checked_ms: u64,
    pub updated_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownSkill {
    pub name: String,
    pub about: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "whose", rename_all = "snake_case")]
pub enum Whose {
    Thread {
        thread: ThreadId,
    },
    New {
        project: ProjectId,
        profile: ProfileId,
        on: Where,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WantSkills {
    #[serde(flatten)]
    pub of: Whose,
    #[serde(default)]
    pub wait: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillsThere {
    pub skills: Vec<Skill>,
    pub is_all: bool,
    pub is_looking: bool,
}

pub type Handouts = BTreeMap<DeviceId, Handout>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handout {
    pub version: String,
    pub step: Step,
    pub percent: u8,
    pub after: Option<DeviceId>,
    pub problem: Option<String>,
    pub again_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Arriving,
    Ready,
    Waiting,
    Sending,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferBuilds {
    pub builds: Vec<Build>,
    #[serde(default)]
    pub asked_for: Option<DeviceId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offered {
    pub wants: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildPart {
    pub at: u64,
    pub bytes: Bytes,
    #[serde(default)]
    pub packed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildTaken {
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDevices {
    pub devices: Vec<DeviceId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AskedUpdate {
    pub version: String,
    pub now: bool,
    pub after: Option<DeviceId>,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitHub {
    pub who: Option<String>,
    pub is_over: bool,
    pub cannot_sign_in: bool,
}

impl GitHub {
    pub fn is_signed_in(&self) -> bool {
        self.who.is_some() && !self.is_over
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppInfo {
    pub online: bool,
    pub seen_ms: u64,
    pub release: String,
    pub system: String,
}

pub type Threads = BTreeMap<ThreadId, Listed>;

pub fn family(all: &Threads, thread: ThreadId) -> Vec<ThreadId> {
    let mut found = vec![thread];
    let mut next = 0;
    while let Some(&parent) = found.get(next) {
        next += 1;
        found.extend(
            all.iter()
                .filter(|(_, l)| l.summary.parent == Some(parent))
                .map(|(id, _)| *id),
        );
    }
    found.remove(0);
    found
}

pub fn read_with(index: &Index, thread: ThreadId) -> Vec<(ThreadId, u64)> {
    let has_news = |id: &ThreadId| {
        let news = index.notifications.unread.get(id);
        news.is_some_and(|news| !news.what.needs_you())
    };
    let its = index.threads.iter().filter(|(id, listed)| {
        let summary = &listed.summary;
        let is_below = summary.parent == Some(thread) && summary.is_unread();
        let is_it = **id == thread && summary.unread.is_some();
        let is_near = **id == thread || summary.parent == Some(thread);
        is_it || is_below || (is_near && has_news(id))
    });
    its.map(|(id, listed)| (*id, listed.summary.unread.unwrap_or(listed.summary.seq)))
        .collect()
}

pub fn root(all: &Threads, thread: ThreadId) -> Option<&Listed> {
    let mut found = all.get(&thread)?;
    while let Some(parent) = found.summary.parent {
        found = all.get(&parent)?;
    }
    Some(found)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub worker: DeviceId,
    pub project: ProjectId,
    pub summary: Summary,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PutAway {
    pub unsaved: Vec<UnsavedFolder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waits_for_you: Option<WaitsForYou>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsavedFolder {
    pub thread: ThreadId,
    #[serde(default)]
    pub uncommitted: bool,
    #[serde(default)]
    pub unpushed: u32,
}

impl UnsavedFolder {
    pub fn loses_no_more_than(&self, agreed: &Self) -> bool {
        self.thread == agreed.thread && (agreed.uncommitted || !self.uncommitted)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerInfo {
    pub online: bool,
    #[serde(default)]
    pub gone_ms: Option<u64>,
    pub release: String,
    pub system: String,
    pub tags: BTreeSet<String>,
    pub projects: BTreeSet<ProjectId>,
    pub remotes: BTreeMap<ProjectId, String>,
    pub profiles: BTreeSet<ProfileId>,
    pub agents: Vec<String>,
    pub installing: Option<Vec<String>>,
    pub problems: Vec<String>,
    #[serde(default)]
    pub failed_agents: Option<BTreeMap<String, AgentFailure>>,
    #[serde(default)]
    pub problems_about_agents: usize,
    pub stale: BTreeSet<ThreadId>,
    pub unsaved: Vec<UnsavedFolder>,
    pub disk_bytes: u64,
    pub update: Option<NewVersion>,
    #[serde(default)]
    pub hold: Option<Hold>,
    #[serde(default)]
    pub line: Option<Line>,
    #[serde(default)]
    pub is_restarting: bool,
    #[serde(default)]
    pub is_proving: bool,
    #[serde(default)]
    pub branches: BTreeMap<ThreadId, String>,
    pub connectors: BTreeMap<ConnectorId, ConnectorUse>,
    pub machine: Option<String>,
    pub versions: BTreeMap<String, AgentVersion>,
    pub sign_outs: BTreeMap<ProfileId, String>,
    pub own_sign_ins: Option<BTreeMap<String, OwnSignIn>>,
    pub build: Option<Running>,
    pub clones_to: Option<String>,
    pub wsl: Option<InWsl>,
    pub to_stay_on: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnSignIn {
    Nobody,
    WithoutAProfile,
    WithAProfile,
    Refused,
    #[serde(other)]
    Unknown,
}

impl WorkerInfo {
    pub fn takes_messages(&self) -> bool {
        self.online || self.is_restarting
    }

    pub fn is_away(&self) -> bool {
        !self.online && !self.is_restarting
    }

    pub fn holds(&self, thread: ThreadId) -> Option<HeldBy> {
        let by_an_update = self.hold.as_ref();
        if by_an_update.is_some_and(|hold| hold.threads.contains(&thread)) {
            return Some(HeldBy::Update);
        }
        let line = self.line.as_ref();
        line.is_some_and(|line| line.threads.contains(&thread))
            .then_some(HeldBy::Limit)
    }

    pub fn agent_failure(&self, harness: Harness) -> Option<String> {
        let failure = self.failed_agents.as_ref()?.get(harness.name())?;
        Some(failure.words(harness.name()))
    }

    pub fn agent_failures(&self) -> impl Iterator<Item = String> {
        let failed = self.failed_agents.iter().flatten();
        failed.map(|(name, failure)| failure.words(name))
    }

    pub fn device_problems(&self) -> impl Iterator<Item = &String> {
        self.problems.iter().skip(self.problems_about_agents)
    }

    pub fn all_problems(&self) -> impl Iterator<Item = String> {
        self.agent_failures().chain(self.device_problems().cloned())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentFailure {
    pub why: String,
    pub is_outdated: bool,
}

impl AgentFailure {
    pub fn words(&self, agent: &str) -> String {
        let what = match self.is_outdated {
            true => "is too old",
            false => "isn't installed yet",
        };
        format!("{agent} {what}: {}. It keeps trying", self.why)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InWsl {
    pub pc: String,
    pub system: String,
    pub is_shut_in: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentVersion {
    pub version: String,
    pub next: Option<NextAgent>,
    pub is_given: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NextAgent {
    pub version: String,
    pub by_ms: Option<u64>,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorSignIn {
    pub who: Option<String>,
    pub is_over: bool,
    pub since_ms: Option<u64>,
    pub scopes: Vec<String>,
    pub can_sign_out: bool,
}

pub type ConnectorKeys = BTreeMap<ConnectorId, BTreeMap<String, ConnectorKey>>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorKey {
    pub since_ms: Option<u64>,
    pub from: Option<String>,
    pub on: Option<DeviceId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectorUse {
    pub tools: Vec<String>,
    pub tokens: u64,
    pub looked_ms: u64,
    pub calls_this_week: u64,
    pub problem: Option<String>,
    pub was_refused: bool,
    pub lacks_its_program: bool,
    #[serde(default)]
    pub worked_ms: Option<u64>,
    #[serde(default)]
    pub failed_ms: Option<u64>,
    #[serde(default)]
    pub printed: String,
    #[serde(default)]
    pub described: String,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub called_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub most: u32,
    pub threads: Vec<ThreadId>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hold {
    pub until_ms: u64,
    pub running: usize,
    pub threads: BTreeSet<ThreadId>,
    #[serde(default)]
    pub can_start_anyway: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewVersion {
    pub version: String,
    #[serde(default)]
    pub by_ms: Option<u64>,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub was_sent: bool,
    #[serde(default)]
    pub sum: String,
    #[serde(default)]
    pub rolled_back: Option<String>,
    #[serde(default)]
    pub failed_ms: Option<u64>,
    #[serde(default)]
    pub again_ms: Option<u64>,
}

impl NewVersion {
    pub fn went_wrong(&self) -> bool {
        self.rolled_back.is_some() || self.problem.is_some()
    }

    pub fn went_back(&self) -> bool {
        let was_never_tried = self.again_ms.is_some();
        self.rolled_back.is_some() || (self.was_sent && self.problem.is_some() && !was_never_tried)
    }

    pub fn is_given_up(&self) -> bool {
        self.was_sent && self.went_back()
    }

    pub fn went_back_from(&self, build: &Build) -> bool {
        self.went_back() && self.is(build)
    }

    pub fn brings(&self, build: &Build) -> bool {
        let couldnt_download = !self.was_sent
            && self.problem.is_some()
            && self.failed_ms.is_some()
            && self.again_ms.is_none();
        let is_newer = self.version.parse::<Version>().ok() > build.version();
        !self.went_back() && !couldnt_download && (is_newer || self.is(build))
    }

    fn is(&self, build: &Build) -> bool {
        match self.sum.is_empty() {
            true => self.version.parse::<Version>().ok() == build.version(),
            false => self.sum == build.sum,
        }
    }

    pub fn failed_at(&self) -> Option<u64> {
        self.went_wrong()
            .then(|| self.failed_ms.unwrap_or_default())
    }

    pub fn why_it_failed(&self) -> Option<String> {
        match &self.rolled_back {
            Some(did) => {
                let version = version_name(&self.version);
                Some(format!("{version} {did}, so meh rolled it back."))
            }
            None => self.problem.clone(),
        }
    }

    pub fn failure(&self, is_automatic: bool) -> Option<String> {
        let why = self.why_it_failed()?;
        let version = version_name(&self.version);
        let tries_again = is_automatic && !self.was_sent;
        Some(match (&self.rolled_back, self.is_given_up()) {
            (Some(_), _) if tries_again => format!("{why} It'll try again within a day."),
            (Some(_), _) => why,
            (None, true) => format!("{version} didn't work. {why}"),
            (None, false) if self.again_ms.is_some() && (tries_again || self.was_sent) => {
                format!("{version} is out. {why}. It'll try again within a day.")
            }
            (None, false) => format!("{version} is out. {why}"),
        })
    }
}

impl Index {
    pub fn apply(&mut self, news: News) {
        match news {
            News::All { index: all } => *self = *all,
            News::State { state, newest } => {
                self.state = *state;
                self.newest = self.newest.max(newest);
            }
            News::Thread { thread, listed } => drop(self.threads.insert(thread, *listed)),
            News::ThreadGone { thread } => drop(self.threads.remove(&thread)),
            News::Worker { worker, info } => {
                if !info.online {
                    self.loads.remove(&worker);
                }
                self.workers.insert(worker, *info);
            }
            News::Load { worker, load } => drop(self.loads.insert(worker, load)),
            News::App { app, info } => drop(self.apps.insert(app, info)),
            News::Quota { profile, readings } => drop(self.quotas.insert(profile, readings)),
            News::SignIns {
                sign_ins,
                keys,
                signed_out,
                may_still_be_let_in,
            } => {
                (self.sign_ins, self.keys) = (sign_ins, keys);
                (self.signed_out, self.may_still_be_let_in) = (signed_out, may_still_be_let_in);
            }
            News::Models { profile, models } => match models {
                Some(models) => drop(self.models.insert(profile, models)),
                None => drop(self.models.remove(&profile)),
            },
            News::Icons { icons } => self.icons = icons,
            News::ConnectorTools { connector, sum } => match sum {
                Some(sum) => drop(self.connector_tools.insert(connector, sum)),
                None => drop(self.connector_tools.remove(&connector)),
            },
            News::Connector { connector, state } => match state {
                Some(state) => drop(self.connectors.insert(connector, *state)),
                None => drop(self.connectors.remove(&connector)),
            },
            News::Pr { pr, card } => match card {
                Some(card) => drop(self.prs.insert(pr, *card)),
                None => drop(self.prs.remove(&pr)),
            },
            News::GitHub { github } => self.github = github,
            News::Skills { skills } => self.skills = skills,
            News::SkillsChecked { checked_ms } => {
                for (repository, at) in checked_ms {
                    if let Some(known) = self.skills.get_mut(&repository) {
                        known.checked_ms = at;
                    }
                }
            }
            News::Work { key, doing } => match doing {
                Some(doing) => drop(self.work.insert(key, doing)),
                None => drop(self.work.remove(&key)),
            },
            News::Handouts { handouts } => self.handouts = Some(handouts),
            News::NewestAgents { newest_agents } => self.newest_agents = newest_agents,
            News::Notified {
                thread,
                notification: Some(is),
            } => drop(self.notifications.unread.insert(thread, *is)),
            News::Notified { thread, .. } => drop(self.notifications.unread.remove(&thread)),
            News::NotificationsSeen { at_ms } => self.notifications.seen_ms = at_ms,
            News::NotificationsCleared { at_ms } => self.notifications.cleared_ms = at_ms,
            News::Alert { .. } | News::Moved { .. } => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "news", rename_all = "snake_case")]
pub enum News {
    All {
        index: Box<Index>,
    },
    State {
        state: Box<State>,
        newest: Option<Stamp>,
    },
    Thread {
        thread: ThreadId,
        listed: Box<Listed>,
    },
    ThreadGone {
        thread: ThreadId,
    },
    Worker {
        worker: DeviceId,
        info: Box<WorkerInfo>,
    },
    App {
        app: DeviceId,
        info: AppInfo,
    },
    Load {
        worker: DeviceId,
        load: Load,
    },
    Quota {
        profile: ProfileId,
        readings: Vec<Reading>,
    },
    Models {
        profile: ProfileId,
        models: Option<agents::ModelsOf>,
    },
    SignIns {
        sign_ins: BTreeMap<ConnectorId, ConnectorSignIn>,
        #[serde(default)]
        keys: ConnectorKeys,
        #[serde(default)]
        signed_out: BTreeSet<ConnectorId>,
        #[serde(default)]
        may_still_be_let_in: BTreeSet<ConnectorId>,
    },
    Icons {
        icons: BTreeMap<String, Icon>,
    },
    ConnectorTools {
        connector: ConnectorId,
        sum: Option<String>,
    },
    Connector {
        connector: ConnectorId,
        state: Option<Box<connectors::ConnectorState>>,
    },
    Pr {
        pr: PrId,
        card: Option<Box<PrCard>>,
    },
    #[serde(rename = "github")]
    GitHub {
        github: GitHub,
    },
    Skills {
        skills: BTreeMap<String, KnownSkills>,
    },
    SkillsChecked {
        checked_ms: BTreeMap<String, u64>,
    },
    Work {
        key: work::Key,
        doing: Option<work::Doing>,
    },
    Handouts {
        handouts: Handouts,
    },
    NewestAgents {
        newest_agents: NewestAgents,
    },
    Alert {
        thread: ThreadId,
        why: Why,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        threads: Vec<ThreadId>,
    },
    Notified {
        thread: ThreadId,
        notification: Option<Box<Notification>>,
    },
    NotificationsSeen {
        at_ms: u64,
    },
    NotificationsCleared {
        at_ms: u64,
    },
    Moved {
        to: Box<Moved>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    NeedsYou,
    Failed,
    Finished,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnosis {
    pub report: String,
    pub problems: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnPage {
    pub summary: Summary,
    pub turns: Vec<Turn>,
    pub before: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ThreadNews {
    Turns { page: Box<TurnPage> },
    Event { event: Event },
    Live { live: Live },
    CaughtUp,
    Offline,
    Gone,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartThread {
    pub id: ThreadId,
    pub on: Where,
    pub project: ProjectId,
    pub profile: ProfileId,
    pub choice: ModelChoice,
    pub content: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<Sender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Notes::is_empty")]
    pub notes: Notes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SuggestionAct {
    Start,
    Here,
    Dismiss,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TerminalAction {
    Read,
    Type { bytes: Bytes },
    Resize { rows: u16, columns: u16 },
    Close,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalChunk {
    pub at: u64,
    pub bytes: Bytes,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fetch {
    pub port: u16,
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default = "nothing")]
    pub body: Bytes,
}

fn nothing() -> Bytes {
    Bytes(vec![])
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fetched {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundAccount {
    pub harness: Harness,
    pub account: Account,
    pub models: Vec<Model>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundServer {
    pub id: String,
    pub name: String,
    pub server: McpServer,
    pub from: String,
    #[serde(default)]
    pub project: Option<ProjectId>,
    #[serde(default)]
    pub unset: BTreeSet<String>,
}

impl FoundServer {
    pub const IN_REPOSITORY: &str = ".mcp.json";

    pub fn settings_of(harness: Harness) -> String {
        format!("{}'s settings", harness.name())
    }

    pub fn program(from: &str) -> &str {
        from.strip_suffix("'s settings").unwrap_or(from)
    }

    pub fn is_from_own_settings(&self) -> bool {
        self.from != Self::IN_REPOSITORY
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FoundRepository {
    pub path: String,
    #[serde(default)]
    pub shown: String,
    pub name: String,
    pub remote: Option<String>,
    #[serde(default)]
    pub touched_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_for: Option<ProjectId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unstarted {
    pub path: String,
    #[serde(default)]
    pub shown: String,
    pub name: String,
    #[serde(default)]
    pub is_there: bool,
    #[serde(default)]
    pub files: Option<LooseFiles>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LooseFiles {
    pub count: usize,
    pub bytes: u64,
    #[serde(default)]
    pub worth_a_look: Vec<LooseFile>,
    #[serde(default)]
    pub mark: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LooseFile {
    pub path: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubRepository {
    pub name: String,
    pub remote: String,
    #[serde(default)]
    pub pushed_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloneFolders {
    pub own: String,
    pub found: Vec<CloneFolder>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneFolder {
    pub path: String,
    pub repositories: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsableProfile {
    pub id: ProfileId,
    pub name: String,
    pub harness: Harness,
    pub devices: Vec<String>,
    #[serde(default)]
    pub models: Vec<Model>,
    #[serde(default)]
    pub no_models_because: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Commits {
    pub branch: String,
    pub commit: String,
    pub bundle: Bytes,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finished {
    pub thread: ThreadId,
    pub parent: ThreadId,
    pub title: String,
    pub summary: String,
    #[serde(default)]
    pub end: SubthreadEnd,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waits_for_you: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownProject {
    pub name: String,
    #[serde(default)]
    pub remote: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_for_chats: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeenFolder {
    pub path: String,
    pub repository: KnownProject,
    #[serde(default)]
    pub used_for: Option<ProjectId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AddProject {
    pub id: ProjectId,
    pub from: ProjectSource,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProjectSource {
    Remote { remote: String },
    New(NewProject),
    Folder { worker: DeviceId, path: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewProject {
    pub worker: DeviceId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

impl NewProject {
    pub fn read_name(typed: &str) -> Result<String, String> {
        const LONGEST: usize = 80;
        let name = typed.trim();
        if name.is_empty() {
            return Err("Give it a name.".to_owned());
        }
        if name.contains(['/', '\\']) || name.contains(char::is_control) {
            return Err("A name can't have slashes.".to_owned());
        }
        if name.chars().count() > LONGEST {
            return Err(format!("A name can have {LONGEST} letters at most."));
        }
        Ok(name.to_owned())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AddProfiles {
    pub accounts: Vec<NewAccount>,
    #[serde(default)]
    pub group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewAccount {
    pub id: ProfileId,
    pub harness: Harness,
    pub account: Account,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "report", rename_all = "snake_case")]
pub enum Report {
    Hello {
        info: WorkerInfo,
        threads: BTreeMap<ThreadId, (ProjectId, Summary)>,
        #[serde(default)]
        projects: BTreeMap<ProjectId, KnownProject>,
        #[serde(default)]
        profiles: BTreeMap<ProfileId, Profile>,
    },
    Info {
        info: WorkerInfo,
    },
    Load {
        load: Load,
    },
    Answer {
        order: u64,
        #[serde(flatten, with = "sent")]
        result: Answer,
    },
    Thread {
        thread: ThreadId,
        project: ProjectId,
        summary: Box<Summary>,
    },
    ThreadGone {
        thread: ThreadId,
    },
    Event {
        thread: ThreadId,
        event: Event,
    },
    Live {
        thread: ThreadId,
        live: Live,
    },
    Quota {
        profile: ProfileId,
        readings: Vec<Reading>,
    },
    Models {
        models: BTreeMap<ProfileId, agents::ModelsSaid>,
    },
    Alert {
        thread: ThreadId,
        why: Why,
        text: String,
    },
    Terminal {
        terminal: String,
        chunk: TerminalChunk,
    },
    Ask {
        ask: u64,
        what: Ask,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Reports {
    pub link: u64,
    pub reports: Vec<Report>,
}

#[derive(Serialize, Deserialize)]
pub struct SetSecret {
    pub name: String,
    pub value: String,
}

#[derive(Serialize, Deserialize)]
pub struct TakeSecrets {
    pub worker: DeviceId,
    pub found: String,
    #[serde(default)]
    pub from: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub struct StartSignIn {
    pub redirect: String,
}

#[derive(Serialize, Deserialize)]
pub struct FinishSignIn {
    pub back: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SignInStarted {
    pub url: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SignedOut {
    pub may_still_be_let_in: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StartChatGpt {
    pub redirect: String,
    #[serde(default)]
    pub again: Option<ProfileId>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChatGptStarted {
    pub url: String,
}

#[derive(Serialize, Deserialize)]
pub struct FinishChatGpt {
    pub back: String,
    pub worker: DeviceId,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Hidden(pub String);

impl<'de> Deserialize<'de> for Hidden {
    fn deserialize<D: serde::Deserializer<'de>>(said: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(said)? {
            serde_json::Value::String(text) => Ok(Self(text)),
            _ => Err(serde::de::Error::custom("a key has to be text")),
        }
    }
}

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("…")
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Lent(pub BTreeMap<String, String>);

impl std::fmt::Debug for Lent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Lent ")?;
        f.debug_set().entries(self.0.keys()).finish()
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Linked {
    pub link: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BlobReply {
    pub mime: String,
    pub bytes: Bytes,
}

#[cfg(test)]
mod wire;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_command_leaves_goes_to_and_from_older_devices() {
        let read = |text: &str| serde_json::from_str::<Option<PutAway>>(text).unwrap();
        assert_eq!(read("null"), None);
        assert_eq!(read(r#"{"unsaved":[]}"#), Some(PutAway::default()));
        let newer = read(r#"{"unsaved":[],"waits_for_you":"a_reason_from_later"}"#);
        assert_eq!(newer.unwrap().waits_for_you, Some(WaitsForYou::Unknown));
        let archived = serde_json::to_string(&PutAway::default()).unwrap();
        assert_eq!(archived, r#"{"unsaved":[]}"#, "as it was");
    }

    #[test]
    fn news_goes_to_and_from_older_devices() {
        #[derive(Debug, PartialEq, Serialize, Deserialize)]
        struct Older {
            thread: ThreadId,
            parent: ThreadId,
            title: String,
            summary: String,
            #[serde(default)]
            end: SubthreadEnd,
        }
        let theirs = Older {
            thread: ThreadId::made_at(1),
            parent: ThreadId::made_at(2),
            title: "Tests".into(),
            summary: "Added 2 tests".into(),
            end: SubthreadEnd::Failed,
        };
        let read: Finished =
            serde_json::from_value(serde_json::to_value(&theirs).unwrap()).unwrap();
        assert_eq!((read.line, read.waits_for_you), (None, false));
        assert_eq!((read.thread, read.end), (theirs.thread, theirs.end));
        let ours = Finished {
            line: Some(12),
            waits_for_you: true,
            ..read
        };
        let read: Older = serde_json::from_value(serde_json::to_value(&ours).unwrap()).unwrap();
        assert_eq!(read, theirs);
    }

    #[test]
    fn an_agent_that_failed_says_why() {
        let failure = |is_outdated| AgentFailure {
            why: "no network".into(),
            is_outdated,
        };
        let missing = "Codex isn't installed yet: no network. It keeps trying";
        assert_eq!(failure(false).words("Codex"), missing);
        let outdated = "Codex is too old: no network. It keeps trying";
        assert_eq!(failure(true).words("Codex"), outdated);
    }

    #[test]
    fn a_version_that_was_rolled_back_says_why() {
        let mut new = NewVersion {
            version: "0.4.4".into(),
            rolled_back: Some("stopped 3 times".into()),
            ..NewVersion::default()
        };
        let why = "0.4.4 stopped 3 times, so meh rolled it back.";
        let again = format!("{why} It'll try again within a day.");
        assert_eq!(new.failure(true), Some(again));
        assert_eq!(new.failure(false).as_deref(), Some(why));
        new.was_sent = true;
        assert_eq!(new.failure(true).as_deref(), Some(why));
    }

    #[test]
    fn a_device_says_what_its_getting_and_what_didnt_work_there() {
        let build = |version: &str, sum: &str| Build {
            file: "mehd-linux-x64".into(),
            version: version.into(),
            sum: sum.into(),
            size: 7,
            proof: None,
        };
        let new = |sum: &str| NewVersion {
            version: "0.4.4".into(),
            was_sent: !sum.is_empty(),
            sum: sum.into(),
            ..NewVersion::default()
        };
        assert!(new("").brings(&build("0.4.4+abc", "a")));
        assert!(new("").brings(&build("0.4.3", "a")));
        assert!(!new("").brings(&build("0.4.5", "a")));
        assert!(new("a").brings(&build("0.4.4", "a")));
        assert!(!new("a").brings(&build("0.4.4", "another of that number")));

        let failed = |failed_ms, new: NewVersion| NewVersion {
            problem: Some("no network".into()),
            failed_ms,
            ..new
        };
        let offline = failed(Some(1), new(""));
        assert!(!offline.brings(&build("0.4.4", "a")), "an app's works too");
        assert!(!offline.went_back());
        let by_an_older_mehd = failed(None, new(""));
        assert!(
            by_an_older_mehd.brings(&build("0.4.4", "a")),
            "or it went back"
        );

        let crashed = |new: NewVersion| NewVersion {
            rolled_back: Some("crashed".into()),
            ..new
        };
        for new in [crashed(new("a")), failed(None, new("a"))] {
            assert!(!new.brings(&build("0.4.3", "b")));
            assert!(new.went_back_from(&build("0.4.4", "a")));
            assert!(!new.went_back_from(&build("0.4.4", "fixed")));
        }
        assert!(crashed(new("")).went_back_from(&build("0.4.4", "a")));

        for sum in ["", "a"] {
            let had_no_room = NewVersion {
                again_ms: Some(2),
                ..failed(Some(1), new(sum))
            };
            assert!(had_no_room.went_wrong());
            assert!(!had_no_room.went_back(), "it can still work");
            assert!(had_no_room.brings(&build("0.4.4", "a")), "it tries itself");
            let says = "0.4.4 is out. no network. It'll try again within a day.";
            assert_eq!(had_no_room.failure(true).as_deref(), Some(says));
        }
    }

    #[test]
    fn a_step_from_a_newer_gateway_is_still_a_handout() {
        let sent = r#"{"version": "0.4.4", "step": "resting", "later": 1}"#;
        let read: Handout = serde_json::from_str(sent).unwrap();
        assert_eq!((read.step, read.version.as_str()), (Step::Other, "0.4.4"));
        let older: Index = serde_json::from_value(serde_json::json!({
            "state": State::default(), "newest": null, "threads": {}, "workers": {}, "quotas": {},
        }))
        .unwrap();
        assert_eq!(older.handouts, None);
    }

    #[test]
    fn a_profile_only_a_newer_meh_knows_is_left_out_and_the_rest_is_read() {
        let key = serde_json::json!({"type": "api_key", "ends": "1234"});
        let profile = |harness: &str, account: &serde_json::Value| serde_json::json!({"name": harness, "harness": harness, "account": account});
        let known = ProfileId::made_at(1);
        let mut index = serde_json::to_value(Index::default()).unwrap();
        index["state"]["profiles"] = serde_json::json!({
            known.to_string(): profile("codex", &key),
            ProfileId::made_at(2).to_string(): profile("from_later", &key),
            ProfileId::made_at(3).to_string(): profile("codex", &serde_json::json!({"type": "from_later"})),
        });
        let read: Index = serde_json::from_value(index).unwrap();
        let left: Vec<_> = read.state.profiles.into_keys().collect();
        assert_eq!(left, [known]);
    }

    #[test]
    fn secrets_are_never_described_or_printed() {
        let bytes = Bytes(b"sk-ant-secret".into());
        let commands = [
            WorkerCommand::from(for_worker::SetKey {
                harness: Harness::Codex,
                key: Hidden("sk-ant-secret".into()),
            }),
            for_worker::Terminal {
                terminal: "t".into(),
                action: TerminalAction::Type { bytes },
            }
            .into(),
        ];
        for command in commands {
            let described = command.describe().unwrap();
            assert!(!described.contains("secret"), "{described}");
            let printed = format!("{command:?}");
            assert!(!printed.contains("sk-ant"), "{printed}");
            assert!(!printed.contains("115, 107"), "{printed}");
        }
        let sent = r#"{"do":"set_key","harness":"codex","key":"sk-1"}"#;
        let read: WorkerCommand = serde_json::from_str(sent).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), sent);
        let lent = Lent(BTreeMap::from([("a key".into(), "sk-ant-secret".into())]));
        assert_eq!(format!("{lent:?}"), r#"Lent {"a key"}"#);
    }

    #[test]
    fn an_older_apps_message_has_no_id() {
        let command: ThreadCommand = serde_json::from_str(r#"{"do":"send","content":[]}"#).unwrap();
        let content = vec![];
        assert_eq!(
            command,
            ThreadCommand::Send {
                id: None,
                content,
                from: None
            }
        );
    }

    #[test]
    fn a_newer_releases_extra_fields_are_ignored() {
        let json = r#"{"id":1,"device":null,"what":"worker","command":{"do":"find_accounts","new":1},"later":true}"#;
        assert!(serde_json::from_str::<Order>(json).is_ok());
    }
}
