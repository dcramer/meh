use crate::{models, view};
use meh_client::{
    compose::{self, Start},
    now_ms,
};
use meh_link::{api::Index, place, shared::Where};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId},
};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Starting {
    project: Option<ProjectId>,
    start: Start,
    told: Value,
}

impl Starting {
    pub fn go_to(&mut self, index: &Index, project: ProjectId) {
        self.start = self.start.for_project(index, project, None);
        self.project = Some(project);
        self.told = Value::Null;
    }

    pub fn again(&mut self, project: ProjectId, start: Start) {
        self.start = start;
        self.project = Some(project);
        self.told = Value::Null;
    }

    pub fn run_on(&mut self, device: Option<DeviceId>) {
        let on = device.map_or(Where::Anywhere, |id| Where::Computer { id });
        self.start.pick_place(on);
    }

    pub fn run_as(&mut self, profile: ProfileId) {
        self.start.pick_profile(profile);
    }

    pub fn use_model(&mut self, choice: ModelChoice) {
        self.start.pick_model(choice);
    }

    pub fn in_project(&self, index: &Index, project: ProjectId) -> Start {
        match self.project == Some(project) {
            true => self.start.clone(),
            false => Start::usual(index, project, None),
        }
    }

    pub fn news(&mut self, index: &Index) -> Option<Value> {
        let project = self.project?;
        self.start.complete(index, project, None);
        let said = self.view(index, project);
        if self.told == said {
            return None;
        }
        self.told.clone_from(&said);
        Some(said)
    }

    fn view(&self, index: &Index, project: ProjectId) -> Value {
        let Start { on, profile, .. } = &self.start;
        let [anywhere, _, devices] = compose::places(index, project, None);
        let device = |on: &Where| match on {
            Where::Computer { id } => Some(*id),
            Where::Anywhere | Where::Tag { .. } => None,
        };
        let places: Vec<Value> = devices
            .into_iter()
            .chain(anywhere)
            .map(|place| {
                json!({
                    "device": device(&place.on),
                    "name": place.name,
                    "icon": view::place_icon(index, &place.on),
                    "about": place.refused.as_ref().unwrap_or(&place.about),
                    "refused": place.refused.is_some(),
                    "chosen": on.as_ref() == Some(&place.on),
                })
            })
            .collect();
        let (profiles, _) = compose::candidates(index, project, on.as_ref(), now_ms());
        let profiles: Vec<Value> = profiles
            .into_iter()
            .filter(|it| place::suits(&index.state, project, it.profile))
            .map(|candidate| {
                let about = match candidate.signed_in {
                    true => candidate.account,
                    false => "Not signed in there".to_owned(),
                };
                json!({
                    "id": candidate.profile,
                    "name": candidate.name,
                    "about": about,
                    "refused": !candidate.signed_in,
                    "chosen": *profile == Some(candidate.profile),
                })
            })
            .collect();
        let choice = self.start.choice(index, project);
        let model = profile.zip(choice).map(|(profile, choice)| {
            let offered = self.start.offered(index, project);
            models::menu(index, offered, profile, &choice)
        });
        json!({
            "heard": "start",
            "project": project,
            "places": places,
            "profiles": profiles,
            "model": model,
            "notice": compose::notice(index, project, &self.start),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::models::NOT_LISTED_YET;
    use meh_link::{
        api::{
            AgentsThere, WorkerInfo,
            agents::{ModelsOf, Offered},
        },
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile, Project},
    };
    use meh_proto::profile::{Account, Harness};

    const LAPTOP: &str = "DF7";
    const WORKSTATION: &str = "workstation";

    struct Bench {
        index: Index,
        project: ProjectId,
        laptop: DeviceId,
        workstation: DeviceId,
        profile: ProfileId,
    }

    fn bench() -> Bench {
        let (laptop, workstation) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
        let mut index = Index::default();
        for (id, name) in [(laptop, LAPTOP), (workstation, WORKSTATION)] {
            let device: Device = serde_json::from_value(json!({
                "name": name, "kind": DeviceKind::Computer,
                "key": DeviceKey::generate().public(),
            }))
            .expect("a device");
            index.state.devices.insert(id, device);
            let info = WorkerInfo {
                online: true,
                agents: AgentsThere {
                    profiles: [profile].into(),
                    ..AgentsThere::default()
                },
                ..WorkerInfo::default()
            };
            index.workers.insert(id, info);
        }
        let shared = Project {
            name: "chop".into(),
            remote: Some("git@x:y.git".into()),
            ..Project::default()
        };
        index.state.projects.insert(project, shared);
        let claude = Profile {
            name: "Claude".into(),
            harness: Harness::ClaudeCode,
            account: Account::Subscription {
                email: None,
                plan: None,
            },
            group: None,
        };
        index.state.profiles.insert(profile, claude);
        Bench {
            index,
            project,
            laptop,
            workstation,
            profile,
        }
    }

    fn chosen(said: &Value) -> Vec<&str> {
        let places = said["places"].as_array().expect("places");
        let chosen = places.iter().filter(|place| place["chosen"] == true);
        chosen.filter_map(|place| place["name"].as_str()).collect()
    }

    #[test]
    fn it_offers_every_device_and_runs_on_the_one_you_pick() {
        let mut bench = bench();
        let mut starting = Starting::default();
        assert_eq!(starting.news(&bench.index), None, "no project yet");
        let there = bench.index.workers.get_mut(&bench.workstation).unwrap();
        there.projects.has.insert(bench.project);
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it's new");
        assert_eq!(chosen(&said), [WORKSTATION], "it has the folder");
        assert_eq!(said["notice"], Value::Null);
        let names: Vec<_> = said["places"].as_array().unwrap().iter().collect();
        let names: Vec<_> = names.iter().map(|it| it["name"].as_str()).collect();
        assert_eq!(names, [Some(WORKSTATION), Some(LAPTOP), Some("Anywhere")]);
        assert_eq!(starting.news(&bench.index), None, "nothing changed");

        starting.run_on(Some(bench.laptop));
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(chosen(&said), [LAPTOP]);
        let notice = said["notice"].as_str().expect("it says it clones");
        assert!(notice.contains("clone it there first"), "{notice}");
        let start = starting.in_project(&bench.index, bench.project);
        assert_eq!(start.on, Some(Where::Computer { id: bench.laptop }));
        assert_eq!(start.profile, Some(bench.profile));

        starting.run_on(None);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(chosen(&said), ["Anywhere"]);
    }

    #[test]
    fn a_model_is_kept_while_you_start_and_says_which_device_has_it() {
        let mut bench = bench();
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it's new");
        assert_eq!(said["model"]["name"], "Default model");
        assert_eq!(said["model"]["note"], NOT_LISTED_YET);

        let model = |id: &str, name: &str, only_on: Option<DeviceId>| Offered {
            model: serde_json::from_value(json!({
                "id": id, "name": name, "description": "", "efforts": [],
                "default_effort": null, "is_default": only_on.is_none(),
            }))
            .expect("a model"),
            only_on: only_on.map(|id| [id].into()),
        };
        let models = ModelsOf {
            said_by: [bench.laptop, bench.workstation].into(),
            all: vec![
                model("opus", "Opus", None),
                model("early", "Early", Some(bench.workstation)),
            ],
        };
        bench.index.models.insert(bench.profile, models);
        starting.run_on(None);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(said["model"]["name"], "Opus");
        let early = &said["model"]["front"][1];
        assert_eq!(early["about"], WORKSTATION);

        starting.use_model(serde_json::from_value(early["choice"].clone()).expect("a choice"));
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(said["model"]["name"], "Early");
        starting.run_as(ProfileId::made_at(9));
        starting.run_as(bench.profile);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(said["model"]["name"], "Opus", "it went with its profile");
    }

    #[test]
    fn a_device_that_is_off_says_so_and_another_project_starts_afresh() {
        let mut bench = bench();
        bench.index.workers.get_mut(&bench.laptop).unwrap().online = false;
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it's new");
        let places = said["places"].as_array().unwrap();
        let off = places.iter().find(|it| it["name"] == LAPTOP).unwrap();
        assert_eq!(
            (&off["refused"], &off["about"]),
            (&json!(true), &json!("Offline"))
        );
        let other = ProjectId::made_at(9);
        assert_eq!(
            starting.in_project(&bench.index, other),
            Start::usual(&bench.index, other, None)
        );
    }
}
