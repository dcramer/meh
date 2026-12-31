use super::{Held, LocalDevice, tags};
use crate::{service, space_folder};
use meh_daemon_common::{home::Home, host_environment, machine_id};
use meh_link::{
    api::{
        ProjectsThere, Report, ThreadsThere, UpdateThere, WorkerInfo,
        agents::AgentsThere,
        artifacts::ArtifactsThere,
        extensions::{ExtensionThere, ExtensionsThere},
        spaces::SpacesThere,
    },
    habitat::{SandboxAvailability, WorkerHabitats},
    hardware::Hardware,
};
use meh_proto::id::ArtifactId;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct DeviceInfo(WorkerInfo);

impl DeviceInfo {
    pub(super) fn initial(
        home: &Home,
        hardware: Hardware,
        clones_to: String,
        checked: BTreeMap<String, ExtensionThere>,
        artifact_generation: u64,
        artifact_ids: BTreeSet<ArtifactId>,
        artifact_summaries: BTreeMap<ArtifactId, meh_proto::artifact::ArtifactSummary>,
    ) -> Self {
        Self(WorkerInfo {
            is_getting_ready: true,
            agents: AgentsThere {
                knows_wanted: true,
                ..AgentsThere::default()
            },
            system: meh_link::dev_overrides::system(),
            tags: tags::automatic(&hardware),
            extensions: ExtensionsThere {
                checked: Some(checked),
                ..ExtensionsThere::default()
            },
            machine: machine_id::read(home),
            wsl: host_environment::wsl_info(),
            hardware: Some(hardware),
            to_stay_on: service::to_stay_on(),
            habitats: WorkerHabitats {
                sandboxes: Some(SandboxAvailability::Checking),
                ..WorkerHabitats::default()
            },
            projects: ProjectsThere {
                clones_to: Some(clones_to),
                ..ProjectsThere::default()
            },
            update: UpdateThere {
                release: meh_link::release::VERSION.to_owned(),
                number: Some(meh_link::release::BuildNumber::own()),
                ..UpdateThere::default()
            },
            threads: ThreadsThere {
                hears_once: true,
                streams_files: true,
                makes_previews: true,
                makes_light: true,
                streams_video: true,
                knows_edits: true,
                hears_of_others: true,
                follows_several_prs: true,
                starts_in_others: true,
                sets_parents: true,
                keeps_goals: true,
                runs_goal_actions: true,
                pauses_goals: true,
                tells_of_each: true,
                knows_chats: true,
                knows_replies: true,
                knows_artifact_messages: true,
                knows_artifact_starts: true,
                knows_artifact_diagnostics: true,
                knows_global_artifacts: true,
                runs_unattended: true,
                ..ThreadsThere::default()
            },
            spaces: SpacesThere {
                is_supported: true,
                folders: space_folder::existing(&home.spaces()).unwrap_or_default(),
            },
            artifacts: ArtifactsThere {
                is_supported: true,
                generation: artifact_generation,
                ids: artifact_ids,
                summaries: artifact_summaries,
            },
            ..WorkerInfo::default()
        })
    }

    pub(super) fn current(&self) -> &WorkerInfo {
        &self.0
    }
}

impl LocalDevice {
    pub fn info(&self) -> WorkerInfo {
        self.0.held.lock().unwrap().device_info.0.clone()
    }

    pub fn set_info(&self, change: impl FnOnce(&mut WorkerInfo)) {
        let mut held = self.0.held.lock().unwrap();
        let mut info = held.device_info.0.clone();
        change(&mut info);
        self.publish_info(&mut held, info);
    }

    pub(super) fn publish_info(&self, held: &mut Held, info: WorkerInfo) {
        if info != held.device_info.0 {
            held.device_info.0 = info.clone();
            self.report(Report::Info { info });
        }
    }
}
