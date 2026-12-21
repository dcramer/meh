use crate::models;
use meh_client::{
    compose::{self, Start},
    now_ms,
};
use meh_link::{
    api::{Index, agents},
    place,
    shared::Where,
};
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

    pub fn use_model(&mut self, profile: ProfileId, choice: ModelChoice) {
        self.start.pick_profile(profile);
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
        let on = &self.start.on;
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
                    "about": place.refused.as_ref().unwrap_or(&place.about),
                    "refused": place.refused.is_some(),
                    "chosen": on.as_ref() == Some(&place.on),
                })
            })
            .collect();
        json!({
            "heard": "start",
            "project": project,
            "runsOn": (places.len() > 1).then(|| runs_on(index, on.as_ref())),
            "places": places,
            "models": self.models(index, project),
            "notice": compose::notice(index, project, &self.start),
        })
    }

    fn models(&self, index: &Index, project: ProjectId) -> Option<Value> {
        let profile = self.start.profile?;
        let choice = self.start.choice(index, project)?;
        let on = self.start.on.as_ref();
        let (profiles, _) = compose::candidates(index, project, on, now_ms());
        let suits = profiles
            .into_iter()
            .filter(|it| place::suits(&index.state, project, it.profile));
        let on = on.unwrap_or(&Where::Anywhere);
        let all = suits.map(|its| models::Of {
            profile: its.profile,
            name: Some(its.name),
            refused: (!its.signed_in).then_some("Not signed in there"),
            offered: agents::offered(index, project, its.profile, on),
            usual: agents::usual(index, project, its.profile, on),
        });
        Some(models::menu(index, profile, &choice, all.collect()))
    }
}

fn runs_on(index: &Index, on: Option<&Where>) -> String {
    match on {
        Some(Where::Anywhere) => "anywhere".to_owned(),
        Some(on) => format!("on {}", compose::where_name(index, on)),
        None => "Choose a device".to_owned(),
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
        assert_eq!(said["runsOn"], "on workstation");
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
        assert_eq!(said["runsOn"], "anywhere");
    }

    #[test]
    fn a_model_is_kept_while_you_start_and_says_which_device_has_it() {
        let mut bench = bench();
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it's new");
        assert_eq!(said["models"]["name"], "Default model");
        let unlisted = &front(&said, 0)[0];
        assert_eq!(unlisted["about"], NOT_LISTED_YET);
        assert_eq!(unlisted["chosen"], true);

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
        assert_eq!(said["models"]["name"], "Opus");
        let early = &front(&said, 0)[1];
        assert_eq!(early["about"], WORKSTATION);

        starting.use_model(bench.profile, choice(early));
        starting.go_to(&bench.index, bench.project);
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(said["models"]["name"], "Early");
    }

    fn front(said: &Value, section: usize) -> &Vec<Value> {
        let front = &said["models"]["sections"][section]["front"];
        front.as_array().expect("models")
    }

    fn choice(of: &Value) -> ModelChoice {
        serde_json::from_value(of["choice"].clone()).expect("a choice")
    }

    fn with_two_profiles() -> (Bench, ProfileId) {
        let mut bench = bench();
        let codex = ProfileId::made_at(2);
        let second = Profile {
            name: "Codex".into(),
            harness: Harness::Codex,
            ..bench.index.state.profiles[&bench.profile].clone()
        };
        bench.index.state.profiles.insert(codex, second);
        let here = bench.index.workers.get_mut(&bench.laptop).unwrap();
        here.agents.profiles.insert(codex);
        let model = |id: &str, efforts: &[&str]| Offered {
            model: serde_json::from_value(json!({
                "id": id, "name": id, "description": "", "efforts": efforts,
                "default_effort": "low", "is_default": false,
            }))
            .expect("a model"),
            only_on: None,
        };
        let all = [
            (
                bench.profile,
                vec![model("Both", &["low", "high"]), model("Opus", &["low"])],
            ),
            (
                codex,
                vec![model("Both", &["low", "high"]), model("GPT", &["low"])],
            ),
        ];
        for (profile, all) in all {
            let said_by = [bench.laptop, bench.workstation].into();
            let its = ModelsOf { said_by, all };
            bench.index.models.insert(profile, its);
        }
        (bench, codex)
    }

    fn sections(said: &Value) -> Vec<(&str, Vec<(&str, bool)>)> {
        let all = said["models"]["sections"].as_array().expect("sections");
        all.iter()
            .map(|it| {
                let front = it["front"].as_array().expect("models").iter();
                let front = front.map(|it| (it["name"].as_str().unwrap(), it["chosen"] == true));
                (it["name"].as_str().expect("a name"), front.collect())
            })
            .collect()
    }

    #[test]
    fn another_profiles_model_picks_that_profile_in_one_step() {
        let (bench, codex) = with_two_profiles();
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        starting.run_on(Some(bench.laptop));
        let said = starting.news(&bench.index).expect("it's new");
        let before = [
            ("Claude", vec![("Both", true), ("Opus", false)]),
            ("Codex", vec![("Both", false), ("GPT", false)]),
        ];
        assert_eq!(sections(&said), before);
        let high = said["models"]["efforts"][1].clone();
        starting.use_model(bench.profile, choice(&high));
        let said = starting.news(&bench.index).expect("it changed");
        assert_eq!(said["models"]["effort"], "High");
        assert_eq!(front(&said, 1)[1]["about"], "No high effort");

        starting.use_model(codex, choice(&front(&said, 1)[0]));
        let start = starting.in_project(&bench.index, bench.project);
        assert_eq!(start.profile, Some(codex));
        let said = starting.news(&bench.index).expect("one change says both");
        let after = [
            ("Claude", vec![("Both", false), ("Opus", false)]),
            ("Codex", vec![("Both", true), ("GPT", false)]),
        ];
        assert_eq!(sections(&said), after);
        assert_eq!(said["models"]["profile"], json!(codex));
        assert_eq!(said["models"]["said"], "Both, high effort");
        assert_eq!(starting.news(&bench.index), None, "and it's done");
    }

    #[test]
    fn a_profile_that_isnt_signed_in_there_says_so_instead_of_its_models() {
        let (bench, _) = with_two_profiles();
        let mut starting = Starting::default();
        starting.go_to(&bench.index, bench.project);
        starting.run_on(Some(bench.workstation));
        let said = starting.news(&bench.index).expect("it's new");
        let refused = said["models"]["sections"].as_array().unwrap().iter();
        let refused: Vec<_> = refused.map(|it| it["refused"].as_str()).collect();
        assert_eq!(refused, [None, Some("Not signed in there")]);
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
