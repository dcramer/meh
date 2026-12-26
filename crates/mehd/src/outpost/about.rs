use super::{Held, Outpost, tags};
use crate::{home::Home, host_environment, machine_id, service};
use meh_link::{
    api::{
        ProjectsThere, Report, ThreadsThere, UpdateThere, WorkerInfo,
        agents::AgentsThere,
        extensions::{ExtensionThere, ExtensionsThere},
    },
    habitat::{HabitatsThere, Sandboxes},
    hardware::Hardware,
};
use std::collections::BTreeMap;

pub(super) struct About(WorkerInfo);

impl About {
    pub(super) fn first(
        home: &Home,
        hardware: Hardware,
        clones_to: String,
        checked: BTreeMap<String, ExtensionThere>,
    ) -> Self {
        Self(WorkerInfo {
            is_getting_ready: true,
            agents: AgentsThere {
                knows_wanted: true,
                ..AgentsThere::default()
            },
            system: meh_link::pretend::system(),
            tags: tags::automatic(&hardware),
            extensions: ExtensionsThere {
                checked: Some(checked),
                ..ExtensionsThere::default()
            },
            machine: machine_id::read(home),
            wsl: host_environment::wsl_info(),
            hardware: Some(hardware),
            to_stay_on: service::to_stay_on(),
            habitats: HabitatsThere {
                sandboxes: Some(Sandboxes::Checking),
                ..HabitatsThere::default()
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
                knows_edits: true,
                hears_of_others: true,
                follows_several_prs: true,
                starts_in_others: true,
                sets_parents: true,
                keeps_goals: true,
                runs_goal_actions: true,
                pauses_goals: true,
                tells_of_each: true,
                ..ThreadsThere::default()
            },
            ..WorkerInfo::default()
        })
    }

    pub(super) fn now(&self) -> &WorkerInfo {
        &self.0
    }
}

impl Outpost {
    pub fn info(&self) -> WorkerInfo {
        self.0.held.lock().unwrap().about.0.clone()
    }

    pub fn set_info(&self, change: impl FnOnce(&mut WorkerInfo)) {
        let mut held = self.0.held.lock().unwrap();
        let mut info = held.about.0.clone();
        change(&mut info);
        self.says(&mut held, info);
    }

    pub(super) fn says(&self, held: &mut Held, info: WorkerInfo) {
        if info != held.about.0 {
            held.about.0 = info.clone();
            self.report(Report::Info { info });
        }
    }
}
