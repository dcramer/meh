use super::Index;
use crate::{place, recent, shared::Where};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId},
    profile::Model,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const EVERY_DEVICE_TAKES: &str = "default";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelsSaid {
    pub agent: String,
    pub models: Vec<Model>,
}

pub type Models = BTreeMap<ProfileId, ModelsOf>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelsOf {
    pub said_by: BTreeSet<DeviceId>,
    pub all: Vec<Offered>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Offered {
    #[serde(flatten)]
    pub model: Model,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_on: Option<BTreeSet<DeviceId>>,
}

impl Offered {
    fn is_on(&self, device: DeviceId) -> bool {
        self.only_on.as_ref().is_none_or(|on| on.contains(&device))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Has {
    Yes,
    No,
    Unknown,
}

pub fn has(index: &Index, device: DeviceId, profile: ProfileId, model: &str) -> Has {
    if model == EVERY_DEVICE_TAKES {
        return Has::Yes;
    }
    let models = index.models.get(&profile);
    let Some(models) = models.filter(|its| its.said_by.contains(&device)) else {
        return Has::Unknown;
    };
    match models.all.iter().find(|its| its.model.id == model) {
        Some(its) if its.is_on(device) => Has::Yes,
        Some(_) => Has::No,
        None => Has::Unknown,
    }
}

pub fn name(index: &Index, profile: ProfileId, model: &str) -> String {
    let models = index.models.get(&profile);
    let its = models.and_then(|its| its.all.iter().find(|its| its.model.id == model));
    its.map_or(model, |its| &its.model.name).to_owned()
}

pub fn offered(index: &Index, project: ProjectId, profile: ProfileId, on: &Where) -> Vec<Offered> {
    let Some(models) = index.models.get(&profile) else {
        return vec![];
    };
    let could_run = place::may(index, project, on).unwrap_or_default();
    let could_run = could_run.into_iter();
    let could_run = could_run.filter(|id| place::can_have(index, *id, project).is_ok());
    let said_it: BTreeSet<_> = could_run.filter(|id| models.said_by.contains(id)).collect();
    if said_it.is_empty() {
        let whole = models.all.iter().map(|its| &its.model);
        let whole = whole.map(|model| Offered {
            model: model.clone(),
            only_on: None,
        });
        return whole.collect();
    }
    let there = models.all.iter().filter_map(|its| {
        let on: BTreeSet<_> = said_it
            .iter()
            .copied()
            .filter(|id| its.is_on(*id))
            .collect();
        (!on.is_empty()).then(|| Offered {
            model: its.model.clone(),
            only_on: (on != said_it).then_some(on),
        })
    });
    there.collect()
}

pub fn offered_on(index: &Index, device: DeviceId, profile: ProfileId) -> Vec<Offered> {
    let Some(models) = index.models.get(&profile) else {
        return vec![];
    };
    let has_said = models.said_by.contains(&device);
    let there = models.all.iter();
    let there = there.filter(|its| !has_said || its.is_on(device));
    let there = there.map(|its| Offered {
        model: its.model.clone(),
        only_on: None,
    });
    there.collect()
}

pub fn first_choice(offered: &[Offered], could_be: impl Fn(&Offered) -> bool) -> Option<&Offered> {
    let could_be = |its: &&Offered| could_be(its);
    let usual = || offered.iter().filter(|its| its.model.is_default);
    usual()
        .find(could_be)
        .or_else(|| offered.iter().find(could_be))
        .or_else(|| usual().next())
        .or_else(|| offered.first())
}

pub fn usual(index: &Index, project: ProjectId, profile: ProfileId, on: &Where) -> ModelChoice {
    let offered = offered(index, project, profile, on);
    let last = recent::choice(index, project, profile);
    let is_online = |id: &DeviceId| index.workers.get(id).is_some_and(|its| its.online);
    let said_by = index.models.get(&profile).map(|its| &its.said_by);
    let is_somewhere_online = |its: &Offered| {
        let on = its.only_on.as_ref().or(said_by);
        on.is_some_and(|on| on.iter().any(is_online))
    };
    let Some(first) = first_choice(&offered, is_somewhere_online) else {
        return last.unwrap_or_else(|| ModelChoice {
            model: EVERY_DEVICE_TAKES.to_owned(),
            effort: None,
        });
    };
    let again = last.and_then(|last| {
        let same = offered.iter().find(|its| its.model.id == last.model)?;
        Some((same, last.effort))
    });
    let (its, effort) = again.unwrap_or((first, None));
    let effort = effort.filter(|effort| its.model.efforts.contains(effort));
    ModelChoice {
        model: its.model.id.clone(),
        effort: effort.or_else(|| its.model.default_effort.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::{Listed, News, WorkerInfo},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::{Device, Profile, Project},
    };
    use meh_proto::{
        event::{Event, EventKind},
        id::ThreadId,
        profile::{Account, Harness},
        thread::Summary,
    };

    struct Desk {
        index: Index,
        project: ProjectId,
        profile: ProfileId,
        both: [DeviceId; 2],
    }

    fn device(name: &str) -> Device {
        serde_json::from_value(serde_json::json!({
            "name": name,
            "key": DeviceKey::generate().public(),
            "kind": DeviceKind::Computer,
        }))
        .unwrap()
    }

    impl Desk {
        fn new() -> Self {
            let mut index = Index::default();
            let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
            let its = Project {
                name: "api".into(),
                remote: Some("https://example.com/api".into()),
                ..Default::default()
            };
            index.state.projects.insert(project, its);
            let its = Profile {
                name: "Work".into(),
                harness: Harness::Codex,
                account: Account::Subscription {
                    email: None,
                    plan: None,
                },
                group: None,
            };
            index.state.profiles.insert(profile, its);
            let both = ["atlas", "gpu-01"].map(|name| {
                let id = DeviceId::made_at(1);
                index.state.devices.insert(id, device(name));
                index.workers.insert(id, WorkerInfo::default());
                id
            });
            Self {
                index,
                project,
                profile,
                both,
            }
        }

        fn has(&mut self, said_by: &[DeviceId], all: Vec<Offered>) {
            let said_by = said_by.iter().copied().collect();
            self.index.apply(News::Models {
                profile: self.profile,
                models: Some(ModelsOf { said_by, all }),
            });
        }

        fn offered(&self, on: &Where) -> Vec<(String, Option<BTreeSet<DeviceId>>)> {
            let all = offered(&self.index, self.project, self.profile, on).into_iter();
            all.map(|its| (its.model.id, its.only_on)).collect()
        }

        fn usual(&self) -> (String, Option<String>) {
            let usual = usual(&self.index, self.project, self.profile, &Where::Anywhere);
            (usual.model, usual.effort)
        }

        fn used(&mut self, model: &str, effort: &str) {
            let created = EventKind::Created {
                title: "t".into(),
                profile: self.profile,
                choice: ModelChoice {
                    model: model.into(),
                    effort: Some(effort.into()),
                },
                parent: None,
            };
            let first = Event {
                seq: 1,
                at_ms: 1,
                kind: created,
            };
            let listed = Listed {
                worker: self.both[0],
                project: self.project,
                summary: Summary::start(&first).unwrap(),
            };
            self.index.threads = [(ThreadId::made_at(1), listed)].into();
        }
    }

    fn model(id: &str, only_on: Option<DeviceId>) -> Offered {
        Offered {
            model: Model {
                id: id.into(),
                name: id.to_uppercase(),
                description: String::new(),
                efforts: vec!["low".into(), "high".into()],
                default_effort: Some("high".into()),
                is_default: id == "big",
                is_older: false,
            },
            only_on: only_on.map(|its| [its].into()),
        }
    }

    #[test]
    fn a_device_has_a_model_it_said_and_nothing_is_known_of_one_that_said_nothing() {
        let mut desk = Desk::new();
        let ([a, b], profile) = (desk.both, desk.profile);
        let of = |desk: &Desk, device, model| has(&desk.index, device, profile, model);
        assert_eq!(of(&desk, a, "big"), Has::Unknown);
        desk.has(&[a], vec![model("big", None)]);
        assert_eq!(of(&desk, a, "big"), Has::Yes);
        assert_eq!(of(&desk, b, "big"), Has::Unknown, "it's an older meh");
        desk.has(&[a, b], vec![model("big", None), model("small", Some(b))]);
        assert_eq!(of(&desk, a, "small"), Has::No);
        assert_eq!(of(&desk, b, "small"), Has::Yes);
        assert_eq!(of(&desk, a, "an-alias"), Has::Unknown, "nobody lists it");
        assert_eq!(of(&desk, a, EVERY_DEVICE_TAKES), Has::Yes);
        assert_eq!(name(&desk.index, profile, "small"), "SMALL");
        assert_eq!(name(&desk.index, profile, "an-alias"), "an-alias");
    }

    #[test]
    fn whats_offered_is_what_the_devices_it_could_run_on_have() {
        let mut desk = Desk::new();
        let [a, b] = desk.both;
        assert_eq!(desk.offered(&Where::Anywhere), []);
        desk.has(&[a, b], vec![model("big", None), model("small", Some(b))]);
        let both = [
            ("big".to_owned(), None),
            ("small".to_owned(), Some([b].into())),
        ];
        assert_eq!(desk.offered(&Where::Anywhere), both);
        let on = |id| Where::Computer { id };
        assert_eq!(desk.offered(&on(a)), [("big".to_owned(), None)]);
        let there = [("big".to_owned(), None), ("small".to_owned(), None)];
        assert_eq!(desk.offered(&on(b)), there);
        let already_on = |desk: &Desk, device| {
            let all = offered_on(&desk.index, device, desk.profile).into_iter();
            all.map(|its| (its.model.id, its.only_on))
                .collect::<Vec<_>>()
        };
        assert_eq!(already_on(&desk, a), [("big".to_owned(), None)]);
        assert_eq!(already_on(&desk, b), there);
        desk.has(&[a], vec![model("big", None), model("small", None)]);
        assert_eq!(
            desk.offered(&on(b)),
            there,
            "what others have is a good guess"
        );
        assert_eq!(already_on(&desk, b), there);
    }

    #[test]
    fn the_usual_choice_is_what_you_used_last_while_its_offered() {
        let mut desk = Desk::new();
        let [a, b] = desk.both;
        let choice =
            |model: &str, effort: Option<&str>| (model.to_owned(), effort.map(str::to_owned));
        assert_eq!(desk.usual(), choice(EVERY_DEVICE_TAKES, None));
        desk.has(&[a, b], vec![model("small", None), model("big", None)]);
        assert_eq!(desk.usual(), choice("big", Some("high")));
        desk.used("small", "low");
        assert_eq!(desk.usual(), choice("small", Some("low")));
        desk.used("small", "gone");
        assert_eq!(desk.usual(), choice("small", Some("high")));
        desk.used("gone", "low");
        assert_eq!(desk.usual(), choice("big", Some("high")));
        desk.has(&[a, b], vec![model("small", None), model("tiny", None)]);
        assert_eq!(desk.usual(), choice("small", Some("high")));
        desk.has(&[a, b], vec![model("big", Some(a)), model("small", None)]);
        assert_eq!(desk.usual(), choice("big", Some("high")), "both are off");
        desk.index.workers.get_mut(&b).unwrap().online = true;
        assert_eq!(desk.usual(), choice("small", Some("high")));
        desk.used("big", "low");
        assert_eq!(desk.usual(), choice("big", Some("low")), "you picked it");
        desk.used("gone", "low");
        desk.index.models.clear();
        assert_eq!(desk.usual(), choice("gone", Some("low")), "as before");
    }
}
