mod file;
mod state;

pub use file::{AgentFile, AskForAgent, PATH};
pub use state::{AgentState, AgentUpdate, Presence};

use super::{
    Index,
    endpoint::{Means, endpoint},
};
use crate::{
    placement::{self, PlacementErrorKind},
    recent_defaults,
    shared::Where,
};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, ProfileId},
    profile::{Harness, Model, Organization},
    thread::ThreadTarget,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const EVERY_DEVICE_TAKES: &str = "default";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallAgent {
    pub device: DeviceId,
    pub harness: Harness,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
}

endpoint!(
    InstallAgent: POST "/v2/devices/{device}/agents/{harness}" (device, harness), Manage => () {
        const MEANS: Means = Means::Begun;
    }
);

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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentFailure {
    pub why: String,
    pub is_outdated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_given: bool,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramSource {
    Managed,
    User,
    Given,
    #[default]
    #[serde(other)]
    Unknown,
}

impl ProgramSource {
    pub fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown)
    }

    pub fn is_user_owned(self) -> bool {
        matches!(self, Self::User | Self::Given)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentMissing {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub can_install: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub found_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentVersion {
    pub version: String,
    pub next: Option<NextAgent>,
    pub is_given: bool,
    #[serde(skip_serializing_if = "ProgramSource::is_unknown")]
    pub source: ProgramSource,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NextAgent {
    pub version: String,
    pub by_ms: Option<u64>,
    pub problem: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_asked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentsThere {
    pub profiles: BTreeSet<ProfileId>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub refused: BTreeSet<ProfileId>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub keys_lent: BTreeSet<ProfileId>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub knows_wanted: bool,
    #[serde(rename = "agents")]
    pub installed: Vec<String>,
    pub installing: Option<Vec<String>>,
    pub failed_agents: Option<BTreeMap<String, AgentFailure>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub missing: BTreeMap<String, AgentMissing>,
    pub versions: BTreeMap<String, AgentVersion>,
    pub sign_outs: BTreeMap<ProfileId, String>,
    pub own_sign_ins: Option<BTreeMap<String, OwnSignIn>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub organizations: BTreeMap<ProfileId, Organization>,
}

impl AgentsThere {
    pub fn is_missing(&self, harness: Harness) -> bool {
        let name = harness.reported_as();
        !self.installed.iter().any(|it| it == name) && self.missing.contains_key(name)
    }

    pub fn missing_info(&self, harness: Harness) -> Option<&AgentMissing> {
        self.missing.get(harness.reported_as())
    }
}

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

pub fn offered(
    index: &Index,
    target: impl Into<ThreadTarget>,
    profile: ProfileId,
    on: &Where,
) -> Vec<Offered> {
    let target = target.into();
    let Some(models) = index.models.get(&profile) else {
        return vec![];
    };
    let could_run = placement::may(index, target, on).unwrap_or_default();
    let could_run = could_run.into_iter();
    let could_run = could_run.filter(|id| {
        placement::can_start(index, *id, target).is_ok()
            && placement::why_off(index, Some(*id), profile).is_none()
    });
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

fn whatever_the_agent_picks() -> ModelChoice {
    ModelChoice {
        model: EVERY_DEVICE_TAKES.to_owned(),
        effort: None,
    }
}

pub fn resolved(
    index: &Index,
    device: DeviceId,
    profile: ProfileId,
    choice: ModelChoice,
) -> ModelChoice {
    if !choice.model.is_empty() && choice.model != EVERY_DEVICE_TAKES {
        return choice;
    }
    let offered = offered_on(index, device, profile);
    let Some(its) = first_choice(&offered, |_| true) else {
        return choice;
    };
    let effort = its.model.effort(choice.effort.as_deref());
    ModelChoice {
        model: its.model.id.clone(),
        effort,
    }
}

pub fn usual(
    index: &Index,
    target: impl Into<ThreadTarget>,
    profile: ProfileId,
    on: &Where,
) -> ModelChoice {
    let target = target.into();
    let last = recent_defaults::choice(index, target, profile);
    let Some(models) = index.models.get(&profile) else {
        return last.unwrap_or_else(whatever_the_agent_picks);
    };
    let is_there = |its: &Offered| {
        let model = Some(&*its.model.id);
        let picked = placement::pick_or_wait_for_a_sign_in(index, target, profile, model, on);
        !picked.is_err_and(|its| its.why == PlacementErrorKind::NoModel)
    };
    let again = last.as_ref().and_then(|last| {
        let mut all = models.all.iter();
        let same = all.find(|its| its.model.id == last.model)?;
        is_there(same).then(|| (same.clone(), last.effort.clone()))
    });
    let first = || {
        let offered = offered(index, target, profile, on);
        Some((first_choice(&offered, is_there)?.clone(), None))
    };
    let Some((its, effort)) = again.or_else(first) else {
        return last.unwrap_or_else(whatever_the_agent_picks);
    };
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
        id::{ProjectId, ThreadId},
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
        let key = DeviceKey::generate().public();
        Device::new(name.into(), DeviceKind::Computer, key)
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
                    organization: None,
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

        fn is_ready(&mut self, device: DeviceId) {
            let info = self.index.workers.get_mut(&device).unwrap();
            info.online = true;
            info.agents.profiles = [self.profile].into();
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
                is_sandboxed: false,
            };
            let first = Event {
                seq: 1,
                at_ms: 1,
                kind: created,
            };
            let listed = Listed::new(self.both[0], self.project, Summary::start(&first).unwrap());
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
        desk.used("gone", "low");
        desk.index.models.clear();
        assert_eq!(desk.usual(), choice("gone", Some("low")), "as before");
    }

    #[test]
    fn the_usual_model_is_one_that_a_device_could_run_now() {
        let mut desk = Desk::new();
        let [a, b] = desk.both;
        let usual = |desk: &Desk, on: &Where| {
            super::usual(&desk.index, desk.project, desk.profile, on).model
        };
        let on = |id| Where::Computer { id };
        desk.has(&[a, b], vec![model("big", Some(a)), model("small", None)]);
        desk.used("big", "low");
        assert_eq!(usual(&desk, &Where::Anywhere), "big", "both are off");
        assert_eq!(usual(&desk, &on(b)), "big", "it's off, whatever the model");

        desk.is_ready(b);
        assert_eq!(usual(&desk, &Where::Anywhere), "small");
        assert_eq!(usual(&desk, &on(b)), "small");
        assert_eq!(usual(&desk, &on(a)), "big", "that one is off");

        desk.is_ready(a);
        assert_eq!(usual(&desk, &Where::Anywhere), "big");
        assert_eq!(desk.usual().1.as_deref(), Some("low"));
        desk.index
            .workers
            .get_mut(&a)
            .unwrap()
            .agents
            .profiles
            .clear();
        assert_eq!(
            usual(&desk, &Where::Anywhere),
            "small",
            "it's on, but can't run the thread"
        );

        desk.used("gone", "low");
        assert_eq!(usual(&desk, &Where::Anywhere), "small");
        desk.has(&[a], vec![model("big", None)]);
        desk.used("big", "low");
        assert_eq!(usual(&desk, &on(b)), "big", "an older meh may have it");
    }

    #[test]
    fn default_choice_resolves_to_what_that_device_has() {
        let mut desk = Desk::new();
        let [a, b] = desk.both;
        let pick = |desk: &Desk, device, model: &str, effort: Option<&str>| {
            let choice = ModelChoice {
                model: model.into(),
                effort: effort.map(str::to_owned),
            };
            let got = resolved(&desk.index, device, desk.profile, choice);
            (got.model, got.effort)
        };
        assert_eq!(
            pick(&desk, a, EVERY_DEVICE_TAKES, None),
            (EVERY_DEVICE_TAKES.into(), None),
            "nothing listed yet"
        );
        desk.has(&[a, b], vec![model("big", Some(a)), model("small", None)]);
        assert_eq!(
            pick(&desk, a, EVERY_DEVICE_TAKES, None),
            ("big".into(), Some("high".into()))
        );
        assert_eq!(
            pick(&desk, a, "", Some("low")),
            ("big".into(), Some("low".into()))
        );
        assert_eq!(
            pick(&desk, b, EVERY_DEVICE_TAKES, Some("gone")),
            ("small".into(), Some("high".into()))
        );
        assert_eq!(
            pick(&desk, a, "small", Some("low")),
            ("small".into(), Some("low".into()))
        );
    }

    #[test]
    fn program_source_and_missing_fields_are_backward_compatible() {
        let legacy: AgentVersion =
            serde_json::from_str(r#"{"version":"1.2.3","next":null,"is_given":false}"#).unwrap();
        assert_eq!(legacy.source, ProgramSource::Unknown);
        let future: AgentVersion =
            serde_json::from_str(r#"{"version":"1.2.3","source":"future_kind"}"#).unwrap();
        assert_eq!(future.source, ProgramSource::Unknown);

        let user = AgentVersion {
            version: "1.2.0".into(),
            next: None,
            is_given: true,
            source: ProgramSource::User,
        };
        let raw = serde_json::to_string(&user).unwrap();
        assert!(raw.contains(r#""source":"user""#), "{raw}");
        assert_eq!(serde_json::from_str::<AgentVersion>(&raw).unwrap(), user);

        let mut index = Index::default();
        let device = DeviceId::made_at(1);
        let mut info = crate::api::WorkerInfo {
            online: true,
            ..Default::default()
        };
        info.agents.installed = vec![Harness::Codex.reported_as().to_owned()];
        info.agents
            .versions
            .insert(Harness::Codex.reported_as().to_owned(), user);
        index.workers.insert(device, info.clone());
        index.newest_agents.insert(
            Harness::Codex.reported_as().to_owned(),
            crate::api::NewestAgent {
                version: "2.0.0".into(),
                ..Default::default()
            },
        );
        let states = AgentState::all(&index, &info);
        let state = &states[Harness::Codex.reported_as()];
        assert_eq!(state.source, ProgramSource::User);
        assert!(state.is_given);
        assert!(!state.can_update);
        assert_eq!(state.behind, Some(AgentUpdate::IsGiven));
    }
}
