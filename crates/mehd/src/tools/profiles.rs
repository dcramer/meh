use super::{Answer, from_the_gateways_words, or_none};
use crate::{desk::Desk, problem, problem::Problem, words::say};
use meh_link::api::{Ask, UsableProfile};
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
    let asked = desk.ask(Ask::Profiles { project, only });
    let answer = tokio::time::timeout(LONGEST, asked).await;
    let answer = answer.map_err(|_| Problem::timed_out("the gateway took too long to answer"))?;
    Ok(serde_json::from_value(answer.map_err(from_the_gateways_words)?).map_err(say)?)
}

pub async fn list(desk: &Desk, thread: ThreadId) -> Answer {
    let own = desk.worker().summary(thread).map_err(say)?.profile;
    let all = usable(desk, thread, None).await?;
    Ok(or_none(all.iter().map(|its| described(its, own)).collect()))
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

fn described(its: &UsableProfile, own: ProfileId) -> String {
    let yours = if its.id == own { " (yours)" } else { "" };
    let (name, agent, devices) = (&its.name, its.harness.name(), its.devices.join(", "));
    let mut lines = vec![format!("\"{name}\"{yours}: {agent}, on {devices}. Models:")];
    lines.extend(its.models.iter().map(model));
    if let Some(why) = &its.no_models_because {
        lines.push(format!("  Unknown: {why}"));
    } else if its.models.is_empty() {
        lines.push("  None.".to_owned());
    }
    lines.join("\n")
}

fn model(its: &Model) -> String {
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
    format!("  {}{name}{usual}{efforts}", its.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::profile::Harness;

    fn a_model(id: &str, name: &str) -> Model {
        Model {
            id: id.into(),
            name: name.into(),
            description: String::new(),
            efforts: vec![],
            default_effort: None,
            is_default: false,
            needs: None,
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
        };
        assert_eq!(
            described(&its, own),
            "\"Codex, on Truckee\" (yours): Codex, on Truckee, atlas. Models:\n  \
             big-1 \"Big\" (default). Efforts: low, high (default)\n  small-1"
        );
        its.models.clear();
        its.no_models_because = Some("Truckee is offline".into());
        assert_eq!(
            described(&its, ProfileId::made_at(2)),
            "\"Codex, on Truckee\": Codex, on Truckee, atlas. Models:\n  Unknown: Truckee is offline"
        );
    }
}
