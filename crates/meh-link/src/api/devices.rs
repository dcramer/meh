mod state;
mod tags;

pub use state::{DeviceIs, DeviceState};
pub use tags::TagState;

use super::{
    CloneFolders, Diagnosis, Index, News,
    agents::AgentsThere,
    artifacts::ArtifactsThere,
    connectors::ConnectorsThere,
    endpoint::{Live, endpoint},
    extensions::ExtensionsThere,
    projects::ProjectsThere,
    spaces::SpacesThere,
    threads::{Held, ThreadsThere},
    updates::UpdateThere,
};
use crate::{
    habitat::WorkerHabitats, hardware::Hardware, release::BuildNumber, system_load::LoadReport,
};
use meh_proto::{
    extension::API,
    id::{DeviceId, ThreadId},
    profile::Harness,
    system::System,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const BEFORE_CLIENTS_SAID: u32 = 8;

const MOST_PROBLEMS: usize = 50;
const LONGEST_PROBLEM: usize = 4 * 1024;

pub(super) fn before_clients_said() -> u32 {
    BEFORE_CLIENTS_SAID
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetIndex {
    #[serde(default)]
    pub asks_for_views: bool,
    #[serde(default)]
    pub asks_for_facts: bool,
    #[serde(default = "before_clients_said")]
    pub knows_extensions: u32,
    #[serde(default)]
    pub knows_spaces: bool,
    #[serde(default)]
    pub knows_chats: bool,
    #[serde(default)]
    pub knows_artifacts: bool,
    #[serde(default)]
    pub knows_global_artifacts: bool,
    #[serde(default)]
    pub knows_automations: bool,
    #[serde(default)]
    pub knows_client_scopes: bool,
}

impl GetIndex {
    pub const OURS: Self = Self {
        asks_for_views: true,
        asks_for_facts: true,
        knows_extensions: API,
        knows_spaces: true,
        knows_chats: true,
        knows_artifacts: true,
        knows_global_artifacts: true,
        knows_automations: true,
        knows_client_scopes: true,
    };
}

endpoint!(GetIndex: GET "/v2/index" (), Member => Index);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowNews {
    #[serde(default)]
    pub asks_for_views: bool,
    #[serde(default)]
    pub asks_for_facts: bool,
    #[serde(default = "before_clients_said")]
    pub knows_extensions: u32,
    #[serde(default)]
    pub knows_spaces: bool,
    #[serde(default)]
    pub knows_chats: bool,
    #[serde(default)]
    pub knows_artifacts: bool,
    #[serde(default)]
    pub knows_global_artifacts: bool,
    #[serde(default)]
    pub knows_automations: bool,
    #[serde(default)]
    pub knows_client_scopes: bool,
}

impl FollowNews {
    pub const OURS: Self = Self {
        asks_for_views: true,
        asks_for_facts: true,
        knows_extensions: API,
        knows_spaces: true,
        knows_chats: true,
        knows_artifacts: true,
        knows_global_artifacts: true,
        knows_automations: true,
        knows_client_scopes: true,
    };
}

endpoint!(FollowNews: GET "/v2/news" (), Read => Live<News> {
    const GOES_ON_IN_A_MOVE: bool = true;
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetLoad {
    pub device: DeviceId,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_spaces: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub knows_chats: bool,
}

endpoint!(GetLoad: GET "/v2/devices/{device}/load" (device), Read => LoadReport);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetReport {
    pub device: DeviceId,
}

endpoint!(GetReport: GET "/v2/devices/{device}/report" (device), Admin => Diagnosis);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetDebugReport {}

endpoint!(GetDebugReport: GET "/v2/debug-report" (), Admin => String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetCloneFolders {
    pub device: DeviceId,
}

endpoint!(GetCloneFolders:
    GET "/v2/devices/{device}/clone-folders" (device), Admin => CloneFolders);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseCloneFolder {
    pub device: DeviceId,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub move_repos: bool,
}

endpoint!(UseCloneFolder: PUT "/v2/devices/{device}/clone-folder" (device), Admin => String);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerInfo {
    pub online: bool,
    pub gone_ms: Option<u64>,
    pub system: String,
    pub tags: BTreeSet<String>,
    pub machine: Option<String>,
    pub wsl: Option<InWsl>,
    pub hardware: Option<Hardware>,
    pub to_stay_on: Option<String>,
    pub problems: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<DeviceId>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_getting_ready: bool,
    #[serde(flatten)]
    pub agents: AgentsThere,
    #[serde(flatten)]
    pub connectors: ConnectorsThere,
    #[serde(flatten)]
    pub extensions: ExtensionsThere,
    #[serde(flatten)]
    pub projects: ProjectsThere,
    #[serde(flatten)]
    pub threads: ThreadsThere,
    #[serde(flatten)]
    pub update: UpdateThere,
    #[serde(flatten)]
    pub habitats: WorkerHabitats,
    #[serde(flatten)]
    pub spaces: SpacesThere,
    #[serde(flatten)]
    pub artifacts: ArtifactsThere,
}

impl WorkerInfo {
    pub fn in_short(mut self) -> Self {
        self.problems.truncate(MOST_PROBLEMS);
        for problem in &mut self.problems {
            problem.truncate(problem.floor_char_boundary(LONGEST_PROBLEM));
        }
        self.hardware = self.hardware.map(Hardware::in_short);
        self
    }

    pub fn keep_until_it_is_ready(&mut self, before: &Self) {
        if !self.is_getting_ready {
            return;
        }
        let (agents, projects) = (&before.agents, &before.projects);
        self.agents.profiles.clone_from(&agents.profiles);
        self.agents.refused.clone_from(&agents.refused);
        self.projects.has.clone_from(&projects.has);
        self.projects.remotes.clone_from(&projects.remotes);
        self.projects.folders.clone_from(&projects.folders);
        let inside = &before.habitats.signed_in_for_sandboxes;
        self.habitats.signed_in_for_sandboxes.clone_from(inside);
        self.spaces.folders.clone_from(&before.spaces.folders);
        self.artifacts.ids.clone_from(&before.artifacts.ids);
        self.artifacts
            .summaries
            .clone_from(&before.artifacts.summaries);
    }

    pub fn takes_messages(&self) -> bool {
        self.online || self.update.is_restarting
    }

    pub fn is_away(&self) -> bool {
        !self.online && !self.update.is_restarting
    }

    pub(super) fn keeps_waiting(&self, thread: ThreadId) -> Option<Held> {
        let held = self.threads.line.as_ref()?.holds(thread)?;
        Some(if self.is_away() { Held::Away } else { held })
    }

    pub fn system(&self) -> Option<System> {
        System::that_runs(&self.update.build.as_ref()?.file)
    }

    pub fn agent_failure(&self, harness: Harness) -> Option<String> {
        let failure = self
            .agents
            .failed_agents
            .as_ref()?
            .get(harness.reported_as())?;
        Some(failure.words(harness.name()))
    }

    pub fn agent_failures(&self) -> impl Iterator<Item = String> {
        let failed = self.agents.failed_agents.iter().flatten();
        failed.map(|(name, failure)| {
            let of = Harness::reported(name).map_or(&**name, |of| of.name());
            failure.words(of)
        })
    }

    pub fn device_problems(&self) -> impl Iterator<Item = &String> {
        self.problems.iter()
    }

    pub fn all_problems(&self) -> impl Iterator<Item = String> {
        self.agent_failures().chain(self.device_problems().cloned())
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
pub struct AppInfo {
    pub online: bool,
    pub seen_ms: u64,
    pub release: String,
    pub number: Option<BuildNumber>,
    pub system: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Line;
    use meh_proto::id::{ConnectorId, ProfileId, ProjectId};
    use serde_json::{Value, json};

    fn hardware_as_its_sent() -> Value {
        json!({
            "system": "Ubuntu 26.04 LTS",
            "cpu": "AMD Ryzen 9 7950X",
            "gpus": [{
                "maker": "nvidia",
                "name": "GeForce RTX 3080 Ti",
                "memory_gb": 12,
                "shares_system_memory": false,
                "driver": null,
                "driver_runs_on": "windows",
                "compute": "cuda",
                "threads_can_use_it_for": ["compute"]
            }]
        })
    }

    fn as_its_sent() -> Value {
        let project = ProjectId::made_at(2);
        let (profile, connector) = (ProfileId::made_at(3), ConnectorId::made_at(4));
        let named = |id: &dyn ToString, value: Value| json!({ id.to_string(): value });
        json!({
            "online": true,
            "gone_ms": 7,
            "release": "0.41.0",
            "number": 1500,
            "system": "Ubuntu 26.04",
            "tags": ["linux"],
            "projects": [project],
            "remotes": named(&project, json!("git@github.com:acme/api.git")),
            "profiles": [profile],
            "agents": ["codex"],
            "installing": ["claude"],
            "problems": ["the disk is nearly full"],
            "failed_agents": { "claude": { "why": "no network", "is_outdated": false } },
            "disk_bytes": 9,
            "update": {
                "version": "0.42.0", "problem": null,
                "sum": "abc", "rolled_back": null, "failed_ms": null, "again_ms": null,
                "never_ran": false
            },
            "line": null,
            "is_restarting": false,
            "is_proving": true,
            "connectors": named(&connector, json!({})),
            "machine": "m",
            "versions": { "codex": {} },
            "sign_outs": named(&profile, json!("it was refused")),
            "own_sign_ins": { "codex": "nobody" },
            "build": null,
            "clones_to": "~/src",
            "wsl": { "pc": "DESK", "system": "Windows 11", "is_shut_in": false },
            "hardware": hardware_as_its_sent(),
            "to_stay_on": "sudo loginctl enable-linger"
        })
    }

    #[test]
    fn what_a_device_says_is_read_and_sent_as_before_it_had_owners() {
        let sent = as_its_sent();
        let read: WorkerInfo = serde_json::from_value(sent.clone()).unwrap();
        let again = serde_json::to_value(&read).unwrap();
        assert_eq!(
            serde_json::from_value::<WorkerInfo>(again.clone()).unwrap(),
            read
        );
        let without_defaults = |mut all: Value| {
            all["connectors"] = Value::Null;
            all["versions"] = Value::Null;
            all
        };
        assert_eq!(without_defaults(again), without_defaults(sent));
        let empty: WorkerInfo = serde_json::from_value(json!({})).unwrap();
        assert_eq!(empty, WorkerInfo::default(), "an older one says less");
    }

    #[test]
    fn a_thread_in_line_says_how_many_start_before_it() {
        let [first, second, running] = [1, 2, 3].map(ThreadId::made_at);
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        info.threads.line = Some(Line {
            most: 1,
            threads: vec![first, second],
        });
        let limit = |ahead| Some(Held::Limit { most: 1, ahead });
        assert_eq!(info.keeps_waiting(first), limit(0));
        assert_eq!(info.keeps_waiting(second), limit(1));
        assert_eq!(info.keeps_waiting(running), None);
        (info.online, info.update.is_restarting) = (false, true);
        assert_eq!(info.keeps_waiting(first), limit(0), "it's back in a moment");
        info.update.is_restarting = false;
        assert_eq!(info.keeps_waiting(first), Some(Held::Away));
    }
}
