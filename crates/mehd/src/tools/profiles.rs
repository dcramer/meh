use super::{Answer, or_none};
use crate::{
    desk::Desk,
    now_ms, problem,
    problem::Problem,
    words::{say, when},
};
use meh_link::{
    api::{UsableProfile, ask, profiles::Room},
    words::room,
};
use meh_proto::{
    event::ModelChoice,
    id::{ProfileId, ThreadId},
    profile::Model,
};
use std::time::Duration;

const LONGEST: Duration = Duration::from_secs(60);

async fn usable(
    desk: &Desk,
    thread: ThreadId,
    only: Option<ProfileId>,
) -> problem::Result<Vec<UsableProfile>> {
    let project = desk.worker().project(thread).map_err(say)?;
    let asked = desk.ask(ask::Profiles { project, only });
    let answer = tokio::time::timeout(LONGEST, asked).await;
    let answer = answer.map_err(|_| Problem::timed_out("the gateway took too long to answer"))?;
    Ok(answer?.into_known())
}

pub async fn list(desk: &Desk, thread: ThreadId) -> Answer {
    let own = desk.worker().summary(thread).map_err(say)?.profile;
    let all = usable(desk, thread, None).await?;
    let now = now_ms();
    Ok(or_none(
        all.iter().map(|its| described(its, own, now)).collect(),
    ))
}

pub async fn usual_choice(
    desk: &Desk,
    thread: ThreadId,
    profile: ProfileId,
    effort: Option<String>,
) -> problem::Result<ModelChoice> {
    let found = usable(desk, thread, Some(profile)).await?.pop();
    let found = found.ok_or_else(|| {
        Problem::from("that profile isn't signed in on any device that can run this project")
            .hint("profile_list, to see the ones that are")
    })?;
    let usual = found.models.iter().find(|model| model.is_default);
    let Some(usual) = usual else {
        let why = found.no_models_because;
        let why = why.unwrap_or_else(|| format!("\"{}\" has no default model", found.name));
        return Err(Problem::from(why).hint("again, with a model"));
    };
    Ok(ModelChoice {
        model: usual.id.clone(),
        effort: effort.or(usual.default_effort.clone()),
    })
}

fn left(its: &Room, now: u64) -> String {
    match its {
        Room::Left {
            resets_at_ms: Some(at),
            ..
        } => format!("{}, resets {}", room(its, now), when(*at, now)),
        Room::Left { .. } | Room::Out { .. } | Room::PerUse => room(its, now),
        Room::Unknown => "Unknown what's left".to_owned(),
    }
}

fn described(its: &UsableProfile, own: ProfileId, now: u64) -> String {
    let yours = if its.id == own { " (yours)" } else { "" };
    let (name, agent, devices) = (&its.name, its.harness.name(), its.devices.join(", "));
    let limit = match its.state.has_a_limit_for_each_model() {
        true => "Each model has its own limit".to_owned(),
        false => left(&its.state.room, now),
    };
    let about = format!("\"{name}\"{yours}: {agent}, on {devices}. {limit}. Models:");
    let mut lines = vec![about];
    lines.extend(its.models.iter().map(|its_own| {
        let room = its.state.tighter_room_of(&its_own.id);
        model(its_own, room.map(|room| left(room, now)))
    }));
    if let Some(why) = &its.no_models_because {
        lines.push(format!("  Unknown: {why}"));
    } else if its.models.is_empty() {
        lines.push("  None.".to_owned());
    }
    lines.join("\n")
}

fn model(its: &Model, left: Option<String>) -> String {
    let name = if its.name == its.id {
        String::new()
    } else {
        format!(" \"{}\"", its.name)
    };
    let usual = if its.is_default { " (default)" } else { "" };
    let effort = |effort: &String| {
        if its.default_effort.as_ref() == Some(effort) {
            format!("{effort} (default)")
        } else {
            effort.clone()
        }
    };
    let efforts: Vec<_> = its.efforts.iter().map(effort).collect();
    let efforts = if efforts.is_empty() {
        String::new()
    } else {
        format!(". Efforts: {}", efforts.join(", "))
    };
    let left = left.map_or_else(String::new, |left| format!(". {left}"));
    format!("  {}{name}{usual}{left}{efforts}", its.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::profiles::ProfileState;
    use meh_proto::profile::Harness;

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
            described(&its, own, NOW),
            "\"Codex, on Truckee\" (yours): Codex, on Truckee, atlas. Unknown what's left. Models:\n  \
             big-1 \"Big\" (default). Efforts: low, high (default)\n  small-1"
        );
        its.models.clear();
        its.no_models_because = Some("Truckee is offline".into());
        assert_eq!(
            described(&its, ProfileId::made_at(2), NOW),
            "\"Codex, on Truckee\": Codex, on Truckee, atlas. Unknown what's left. Models:\n  Unknown: Truckee is offline"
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
        let says = |state| described(&its(state), ProfileId::made_at(2), NOW);
        let shown = |left: &str, big: &str, small: &str| {
            format!("\"Work\": Claude Code, on atlas. {left}. Models:\n  big{big}\n  small{small}")
        };

        let general = ProfileState {
            room: room(38.0, "5-hour", soon),
            models: rooms(&[
                ("big", room(12.0, "week", later)),
                ("small", room(90.0, "week", later)),
            ]),
            ..ProfileState::default()
        };
        let plan = format!("38% of 5-hour left, resets {}", when(soon, NOW));
        let less = format!(". 12% of week left, resets {}", when(later, NOW));
        assert_eq!(says(general), shown(&plan, &less, ""));

        let by_model = ProfileState {
            room: room(90.0, "week", later),
            is_limited_by_model: true,
            models: rooms(&[
                ("big", Room::Out { until_ms: soon }),
                ("small", room(90.0, "week", later)),
            ]),
            ..ProfileState::default()
        };
        let out = format!(". Out until {}", when(soon, NOW));
        let most = format!(". 90% of week left, resets {}", when(later, NOW));
        let each = "Each model has its own limit";
        assert_eq!(says(by_model), shown(each, &out, &most));

        let key = ProfileState {
            room: Room::PerUse,
            ..ProfileState::default()
        };
        assert_eq!(says(key), shown("Billed per use", "", ""));
    }
}
