use super::Answer;
use crate::{cli_error, cli_error::CliError, local_device::LocalDevice, now_ms};
use meh_daemon_common::formatting::{error_string, relative_time};
use meh_link::{
    api::{UsableProfile, profiles::Room, worker_rpc},
    copy::{room, sentence},
    placement,
    shared::State,
};
use meh_proto::{
    event::ModelChoice,
    id::{ProfileId, ProjectId, ThreadId},
    profile::Model,
};
use serde::Serialize;
use std::{ops::Not, time::Duration};

const LONGEST: Duration = Duration::from_secs(60);

#[derive(Serialize)]
struct ProfileList<'a> {
    profiles: Vec<ProfileRow<'a>>,
}

#[derive(Serialize)]
struct ProfileRow<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Not::not")]
    current: bool,
    agent: &'static str,
    devices: &'a [String],
    quota: String,
    models: Vec<ModelRow<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    no_models_reason: Option<String>,
}

#[derive(Serialize)]
struct ModelRow<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Not::not")]
    default: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    quota: Option<String>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    efforts: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    default_effort: Option<&'a str>,
}

async fn usable(
    local_device: &LocalDevice,
    project: ProjectId,
    only: Option<ProfileId>,
) -> cli_error::Result<Vec<UsableProfile>> {
    let asked = local_device.ask(worker_rpc::Profiles { project, only });
    let answer = tokio::time::timeout(LONGEST, asked).await;
    let answer = answer.map_err(|_| CliError::timed_out("the gateway took too long to answer"))?;
    Ok(answer?.into_known())
}

pub async fn list(local_device: &LocalDevice, thread: ThreadId, project: ProjectId) -> Answer {
    let own = local_device
        .worker()
        .summary(thread)
        .map_err(error_string)?
        .profile;
    let all = usable(local_device, project, None).await?;
    let now = now_ms();
    let profiles: Vec<_> = all.iter().map(|its| described(its, own, now)).collect();
    serde_json::to_string(&ProfileList { profiles })
        .map_err(error_string)
        .map_err(CliError::from)
}

pub async fn usual_choice(
    local_device: &LocalDevice,
    project: ProjectId,
    profile: ProfileId,
    effort: Option<String>,
) -> cli_error::Result<ModelChoice> {
    let found = usable(local_device, project, Some(profile)).await?.pop();
    let found = found.ok_or_else(|| {
        CliError::from("that profile isn't signed in on any device that can run this project")
            .hint("profile_list, to see the ones that are")
    })?;
    let usual = found.models.iter().find(|model| model.is_default);
    let Some(usual) = usual else {
        let why = found.no_models_because;
        let why = why.unwrap_or_else(|| format!("\"{}\" has no default model", found.name));
        return Err(CliError::from(why).hint("again, with a model"));
    };
    Ok(ModelChoice {
        model: usual.id.clone(),
        effort: effort.or(usual.default_effort.clone()),
    })
}

pub fn called(state: &State, project: ProjectId, wanted: &str) -> cli_error::Result<ProfileId> {
    let all = state.profiles.keys().copied();
    let all: Vec<_> = all
        .filter(|id| placement::is_for(state, project, *id))
        .collect();
    let its = all.iter().copied();
    let mut its: Vec<_> = its
        .filter(|id| state.called_by_agents(wanted, *id))
        .collect();
    if its.iter().any(|id| state.is_on(*id)) {
        its.retain(|id| state.is_on(*id));
    }
    match its[..] {
        [] => {}
        [its] => return Ok(its),
        _ => {
            let ids = its.iter().map(ProfileId::to_string).collect::<Vec<_>>();
            let why = format!("{} profiles are called {wanted}", its.len());
            return Err(CliError::usage(why).hint(format!("one of their IDs: {}", ids.join(", "))));
        }
    }
    let of_one_key = |id: &&ProfileId| {
        let its = &state.profiles[id];
        its.name.eq_ignore_ascii_case(wanted) && state.is_on(**id)
    };
    let same: Vec<_> = all.iter().filter(of_one_key).collect();
    if let [its] = same[..] {
        return Ok(*its);
    }
    let names = same.iter().filter_map(|id| state.name_for_agents(**id));
    let names: Vec<_> = names.map(|name| format!("\"{name}\"")).collect();
    if names.is_empty() {
        let why = format!("this project has no profile called {wanted}");
        return Err(CliError::refused(why).hint("profile_list, to see them"));
    }
    let why = format!("{wanted} is for several agents");
    Err(CliError::usage(why).hint(format!("one of {}", names.join(", "))))
}

fn left(its: &Room, now: u64) -> String {
    match its {
        Room::Left {
            resets_at_ms: Some(at),
            ..
        } => format!("{}, resets {}", room(its, now), relative_time(*at, now)),
        Room::Left { .. } | Room::Out { .. } | Room::PerUse => room(its, now),
        Room::Unknown => "unknown".to_owned(),
    }
}

fn described(its: &UsableProfile, own: ProfileId, now: u64) -> ProfileRow<'_> {
    let quota = match its.state.has_a_limit_for_each_model() {
        true => "per_model".to_owned(),
        false => left(&its.state.room, now),
    };
    let models = its
        .models
        .iter()
        .map(|its_own| {
            let room = its.state.tighter_room_of(&its_own.id);
            model(its_own, room.map(|room| left(room, now)))
        })
        .collect();
    ProfileRow {
        name: &its.name,
        current: its.id == own,
        agent: its.harness.name(),
        devices: &its.devices,
        quota,
        models,
        no_models_reason: its.no_models_because.as_deref().map(sentence),
    }
}

fn model(its: &Model, quota: Option<String>) -> ModelRow<'_> {
    ModelRow {
        id: &its.id,
        name: (its.name != its.id).then_some(its.name.as_str()),
        default: its.is_default,
        quota,
        efforts: &its.efforts,
        default_effort: its.default_effort.as_deref(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::profiles::ProfileState;
    use meh_link::shared::{Profile, Project};
    use meh_proto::{
        id::KeyId,
        profile::{Account, Harness},
    };
    use serde_json::{Value, json};

    const NOW: u64 = 1_797_300_000_000;
    const HOUR: u64 = 60 * 60 * 1000;

    fn a_model(id: &str, name: &str) -> Model {
        Model {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            efforts: vec![],
            default_effort: None,
            is_default: false,
            is_older: false,
        }
    }

    #[test]
    fn a_keys_name_is_enough_until_several_agents_use_it() {
        let mut state = State::default();
        let project = ProjectId::made_at(1);
        state.projects.insert(project, Project::default());
        let key = KeyId::made_at(1);
        let paid_by = |harness| Profile {
            name: "Acme".into(),
            harness,
            account: Account::at_provider("acme", key, "sk-acme-4f2a"),
            group: None,
        };
        let [one, two] = [1, 2].map(ProfileId::made_at);
        let one_uses_it = vec![(one, paid_by(Harness::Codex))];
        state.add_key(key, one_uses_it).unwrap();
        assert_eq!(called(&state, project, "acme").unwrap(), one);
        state.profiles.insert(two, paid_by(Harness::Antigravity));
        assert_eq!(called(&state, project, "Acme in Codex").unwrap(), one);
        assert_eq!(called(&state, project, &two.to_string()).unwrap(), two);
        let refused = called(&state, project, "Acme").unwrap_err().to_string();
        assert!(refused.contains("several agents"), "{refused}");
        assert!(called(&state, project, "Other").is_err());

        let (again, third) = (KeyId::made_at(2), ProfileId::made_at(3));
        let same_name = Profile {
            account: Account::at_provider("acme", again, "sk-acme-77c1"),
            ..paid_by(Harness::Codex)
        };
        state
            .add_key(again, vec![(third, same_name.clone())])
            .unwrap();
        let fourth = ProfileId::made_at(4);
        state.profiles.insert(
            fourth,
            Profile {
                harness: Harness::Antigravity,
                ..same_name
            },
        );
        let refused = called(&state, project, "Acme in Codex").unwrap_err();
        let refused = format!("{refused:?}");
        assert!(refused.contains(&one.to_string()) && refused.contains(&third.to_string()));
        assert_eq!(called(&state, project, &third.to_string()).unwrap(), third);
    }

    #[test]
    fn a_profile_says_what_to_pass_and_what_is_usual() {
        let own = ProfileId::made_at(1);
        let mut its = UsableProfile {
            id: own,
            name: "Codex, on Truckee".into(),
            harness: Harness::Codex,
            devices: vec!["Truckee".into(), "atlas".into()],
            models: vec![
                Model {
                    efforts: vec!["low".into(), "high".into()],
                    default_effort: Some("high".into()),
                    is_default: true,
                    ..a_model("big-1", "Big")
                },
                a_model("small-1", "small-1"),
            ],
            no_models_because: None,
            state: ProfileState::default(),
        };
        assert_eq!(
            json!(described(&its, own, NOW)),
            json!({
                "name": "Codex, on Truckee",
                "current": true,
                "agent": "Codex",
                "devices": ["Truckee", "atlas"],
                "quota": "unknown",
                "models": [
                    {
                        "id": "big-1",
                        "name": "Big",
                        "default": true,
                        "efforts": ["low", "high"],
                        "default_effort": "high"
                    },
                    {"id": "small-1"}
                ]
            })
        );
        its.models.clear();
        its.no_models_because = Some("Truckee is offline".into());
        assert_eq!(
            json!(described(&its, ProfileId::made_at(2), NOW)),
            json!({
                "name": "Codex, on Truckee",
                "agent": "Codex",
                "devices": ["Truckee", "atlas"],
                "quota": "unknown",
                "models": [],
                "no_models_reason": "Truckee is offline."
            })
        );
    }

    #[test]
    fn a_profile_says_whats_left_and_a_model_only_if_it_has_less() {
        let (soon, later) = (NOW + HOUR, NOW + 72 * HOUR);
        let room = |percent, window: &str, resets_at_ms| Room::Left {
            percent,
            window: window.into(),
            as_of_ms: NOW,
            resets_at_ms: Some(resets_at_ms),
        };
        let rooms = |all: &[(&str, Room)]| {
            let all = all
                .iter()
                .map(|(id, room)| ((*id).to_owned(), room.clone()));
            all.collect()
        };
        let its = |state| UsableProfile {
            id: ProfileId::made_at(1),
            name: "Work".into(),
            harness: Harness::ClaudeCode,
            devices: vec!["atlas".into()],
            models: vec![a_model("big", "big"), a_model("small", "small")],
            no_models_because: None,
            state,
        };
        let says = |state| -> Value { json!(described(&its(state), ProfileId::made_at(2), NOW)) };

        let general = ProfileState {
            room: room(38.0, "5-hour", soon),
            models: rooms(&[
                ("big", room(12.0, "week", later)),
                ("small", room(90.0, "week", later)),
            ]),
            ..ProfileState::default()
        };
        let got = says(general);
        assert_eq!(
            got["quota"],
            format!("38% of 5-hour left, resets {}", relative_time(soon, NOW))
        );
        assert_eq!(
            got["models"][0]["quota"],
            format!("12% of week left, resets {}", relative_time(later, NOW))
        );
        assert!(got["models"][1].get("quota").is_none());

        let by_model = ProfileState {
            room: room(90.0, "week", later),
            is_limited_by_model: true,
            models: rooms(&[
                ("big", Room::Out { until_ms: soon }),
                ("small", room(90.0, "week", later)),
            ]),
            ..ProfileState::default()
        };
        let got = says(by_model);
        assert_eq!(got["quota"], "per_model");
        assert_eq!(
            got["models"][0]["quota"],
            format!("Out until {}", relative_time(soon, NOW))
        );
        assert_eq!(
            got["models"][1]["quota"],
            format!("90% of week left, resets {}", relative_time(later, NOW))
        );

        let key = ProfileState {
            room: Room::PerUse,
            ..ProfileState::default()
        };
        assert_eq!(says(key)["quota"], "Billed per use");
    }
}
