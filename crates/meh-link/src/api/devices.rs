use super::{
    CloneFolders, Diagnosis, Index, News,
    agents::AgentsThere,
    connectors::ConnectorsThere,
    endpoint::{BeforeV2, Live, endpoint},
    extensions::ExtensionsThere,
    projects::ProjectsThere,
    threads::{Held, There, ThreadsThere},
    updates::UpdateThere,
};
use crate::load::LoadReport;
use meh_proto::{
    id::{DeviceId, ThreadId},
    profile::Harness,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetIndex {}

endpoint!(GetIndex: GET "/v2/index" (), Member => Index {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::read_at("/v1/index"))
    }
});

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FollowNews {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirms_repositories: bool,
}

endpoint!(FollowNews: GET "/v2/news" (), Read => Live<News> {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::read_at("/v1/news"))
    }
});

fn asked_before_v2(device: DeviceId, command: serde_json::Value) -> BeforeV2 {
    BeforeV2::sent_to(&format!("/v1/workers/{device}"), command)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetLoad {
    pub device: DeviceId,
}

endpoint!(GetLoad: GET "/v2/devices/{device}/load" (device), Admin => LoadReport {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(BeforeV2::read_at(&format!("/v1/workers/{}/load", self.device)))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetReport {
    pub device: DeviceId,
}

endpoint!(GetReport: GET "/v2/devices/{device}/report" (device), Admin => Diagnosis {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(asked_before_v2(self.device, json!({"do": "diagnose"})))
    }
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetDebugReport {}

endpoint!(GetDebugReport: GET "/v2/debug-report" (), Admin => String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetCloneFolders {
    pub device: DeviceId,
}

endpoint!(GetCloneFolders:
    GET "/v2/devices/{device}/clone-folders" (device), Admin => CloneFolders {
    fn before_v2(&self) -> Option<BeforeV2> {
        Some(asked_before_v2(self.device, json!({"do": "known_clone_folders"})))
    }
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseCloneFolder {
    pub device: DeviceId,
    #[serde(default)]
    pub folder: Option<String>,
}

endpoint!(UseCloneFolder: PUT "/v2/devices/{device}/clone-folder" (device), Admin => String {
    fn before_v2(&self) -> Option<BeforeV2> {
        let command = json!({"do": "clone_to", "folder": self.folder});
        Some(asked_before_v2(self.device, command))
    }
});

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkerInfo {
    pub online: bool,
    pub gone_ms: Option<u64>,
    pub system: String,
    pub tags: BTreeSet<String>,
    pub machine: Option<String>,
    pub wsl: Option<InWsl>,
    pub to_stay_on: Option<String>,
    pub problems: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<DeviceId>,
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
}

impl WorkerInfo {
    pub fn takes_messages(&self) -> bool {
        self.online || self.update.is_restarting
    }

    pub fn is_away(&self) -> bool {
        !self.online && !self.update.is_restarting
    }

    pub fn has(&self, thread: ThreadId) -> There {
        let mut unsaved = self.threads.unsaved.iter();
        There {
            held: self.keeps_waiting(thread),
            is_stale: self.online && self.threads.stale.contains(&thread),
            unsaved: unsaved.find(|it| it.thread == thread).cloned(),
        }
    }

    fn keeps_waiting(&self, thread: ThreadId) -> Option<Held> {
        let line = self.threads.line.as_ref()?;
        let ahead = line.threads.iter().position(|it| *it == thread)?;
        Some(match self.is_away() {
            true => Held::Away,
            false => Held::Limit {
                most: line.most,
                ahead,
            },
        })
    }

    pub fn agent_failure(&self, harness: Harness) -> Option<String> {
        let failure = self.agents.failed_agents.as_ref()?.get(harness.name())?;
        Some(failure.words(harness.name()))
    }

    pub fn agent_failures(&self) -> impl Iterator<Item = String> {
        let failed = self.agents.failed_agents.iter().flatten();
        failed.map(|(name, failure)| failure.words(name))
    }

    pub fn device_problems(&self) -> impl Iterator<Item = &String> {
        self.problems.iter().skip(self.agents.problems_about_agents)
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
    pub system: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Line;
    use meh_proto::id::{ConnectorId, ProfileId, ProjectId};
    use serde_json::{Value, json};

    fn as_its_sent() -> Value {
        let (thread, project) = (ThreadId::made_at(1), ProjectId::made_at(2));
        let (profile, connector) = (ProfileId::made_at(3), ConnectorId::made_at(4));
        let named = |id: &dyn ToString, value: Value| json!({ id.to_string(): value });
        json!({
            "online": true,
            "gone_ms": 7,
            "release": "0.41.0",
            "system": "Ubuntu 26.04",
            "tags": ["linux"],
            "projects": [project],
            "remotes": named(&project, json!("git@github.com:acme/api.git")),
            "profiles": [profile],
            "agents": ["codex"],
            "installing": ["claude"],
            "problems": ["the disk is nearly full"],
            "failed_agents": { "claude": { "why": "no network", "is_outdated": false } },
            "problems_about_agents": 0,
            "stale": [thread],
            "unsaved": [{ "thread": thread, "uncommitted": true, "unpushed": 2 }],
            "disk_bytes": 9,
            "update": {
                "version": "0.42.0", "problem": null, "was_sent": false,
                "sum": "abc", "rolled_back": null, "failed_ms": null, "again_ms": null
            },
            "line": null,
            "is_restarting": false,
            "is_proving": true,
            "branches": named(&thread, json!("fix")),
            "connectors": named(&connector, json!({})),
            "machine": "m",
            "versions": { "codex": {} },
            "sign_outs": named(&profile, json!("it was refused")),
            "own_sign_ins": { "codex": "nobody" },
            "build": null,
            "clones_to": "~/src",
            "wsl": { "pc": "DESK", "system": "Windows 11", "is_shut_in": false },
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
        let thread = ThreadId::made_at(1);
        let with_old_hold: WorkerInfo = serde_json::from_value(json!({
            "update": { "version": "0.42.0", "by_ms": 1 },
            "hold": { "until_ms": 1, "running": 1, "threads": [thread], "can_start_anyway": true }
        }))
        .unwrap();
        assert_eq!(with_old_hold.has(thread).held, None);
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
        assert_eq!(info.has(first).held, limit(0));
        assert_eq!(info.has(second).held, limit(1));
        assert_eq!(info.has(running).held, None);
        (info.online, info.update.is_restarting) = (false, true);
        assert_eq!(info.has(first).held, limit(0), "it's back in a moment");
        info.update.is_restarting = false;
        assert_eq!(info.has(first).held, Some(Held::Away));
    }
}
