use super::{commands::StartThread, out::Out, reach::Reach, text_or_input};
use crate::{
    names, now_ms,
    problem::{Exit, Problem, Result},
    words, worktree,
};
use meh_link::{
    api::{self, Index, WorkerCommand},
    place,
    shared::{Where, same_remote},
};
use meh_proto::{
    content::Block,
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Model,
};
use serde_json::{Value, json};
use std::time::Duration;

pub async fn run(reach: &Reach, asked: StartThread, out: Out) -> Result<()> {
    let project = match &asked.project {
        Some(wanted) => reach.project(wanted)?,
        None => project_here(reach)?,
    };
    let profile = match &asked.profile {
        Some(wanted) => reach.profile(wanted)?,
        None => usual_profile(&reach.index, project)?,
    };
    let on = match &asked.on {
        Some(wanted) => read_place(reach, wanted)?,
        None => usual_place(&reach.index, project, profile, reach.own()),
    };
    let wanted = asked.on.as_deref().unwrap_or_default();
    let picked = place::pick(&reach.index, project, profile, &on)
        .map_err(|why| nowhere(reach, &on, wanted, &why))?;
    let choice = model(reach, picked, profile, &asked).await;
    let prompt = text_or_input(asked.prompt)?;
    if prompt.trim().is_empty() {
        return Err(Problem::usage("say what the thread should do"));
    }
    let id = ThreadId::made_at(now_ms());
    let start = api::StartThread {
        id,
        on: Where::Computer { id: picked },
        project,
        profile,
        choice,
        content: vec![Block::text(prompt)],
        parent: None,
        title: asked.title,
    };
    let _: Value = reach.post("/v1/threads", &start).await?;
    let (name, title) = name_of(reach, id).await;
    let on = reach.device_name(picked);
    out.say(format!("Started \"{title}\" on {on} as {name}."));
    out.say(format!("Follow it with: meh thread follow {name}"));
    out.data(&json!({
        "thread": id, "name": name, "title": title, "device": on,
        "project": reach.project_name(project),
    }));
    Ok(())
}

fn project_here(reach: &Reach) -> Result<ProjectId> {
    let projects = &reach.index.state.projects;
    let folder = std::env::current_dir()?;
    let remote = worktree::remote(&folder);
    let is_this = |its: &Option<String>| {
        let both = its.as_ref().zip(remote.as_ref());
        both.is_some_and(|(its, own)| same_remote(its, own))
    };
    let here = projects
        .iter()
        .find(|(_, project)| is_this(&project.remote));
    if let Some((id, _)) = here {
        return Ok(*id);
    }
    let names: Vec<_> = projects.values().map(|it| it.name.clone()).collect();
    match (projects.keys().next(), projects.len()) {
        (None, _) => Err(Problem::from("no projects yet").hint("add one in the meh app")),
        (Some(only), 1) => Ok(*only),
        _ => Err(Problem::usage("this folder isn't one of your projects")
            .detail(format!("There's {}.", words::all(&names)))
            .hint("the same command with --project <name>")),
    }
}

fn usual_profile(index: &Index, project: ProjectId) -> Result<ProfileId> {
    let shared = &index.state.projects[&project];
    let on = shared.runs_on.clone().unwrap_or(Where::Anywhere);
    let mut allowed: Vec<_> = shared.allowed.iter().copied().collect();
    if allowed.is_empty() {
        allowed = index.state.profiles.keys().copied().collect();
    }
    let is_ready = |id: &&ProfileId| place::pick(index, project, **id, &on).is_ok();
    let none = || Problem::from("no profiles yet").hint("add one in the meh app");
    let ready = shared
        .profile
        .or_else(|| allowed.iter().find(is_ready).copied());
    ready.or(allowed.first().copied()).ok_or_else(none)
}

fn read_place(reach: &Reach, wanted: &str) -> Result<Where> {
    if wanted.eq_ignore_ascii_case("anywhere") {
        return Ok(Where::Anywhere);
    }
    if let Ok(id) = reach.device(wanted) {
        return Ok(Where::Computer { id });
    }
    let tag = place::tag(wanted).map_err(|why| Problem::usage(words::sentence(&why)))?;
    Ok(Where::Tag { tag })
}

fn usual_place(
    index: &Index,
    project: ProjectId,
    profile: ProfileId,
    own: Option<DeviceId>,
) -> Where {
    let set = index.state.projects[&project].runs_on.clone();
    let own = own.map(|id| Where::Computer { id });
    let own = own.filter(|on| place::pick(index, project, profile, on).is_ok());
    set.or(own).unwrap_or(Where::Anywhere)
}

fn nowhere(reach: &Reach, on: &Where, wanted: &str, why: &str) -> Problem {
    let index = &reach.index;
    let fitting = place::matching(index, on);
    let info = |id: &DeviceId| &index.workers[id];
    let is_one_ready = fitting.iter().any(|id| info(id).online);
    let names: Vec<_> = fitting
        .iter()
        .filter(|id| !info(id).online)
        .map(|id| (reach.device_name(*id), info(id).gone_ms))
        .collect();
    let offline = names.iter().map(|(name, gone)| (name.as_str(), *gone));
    let wanted = if wanted.is_empty() {
        "anywhere"
    } else {
        wanted
    };
    let why = words::sentence(why);
    let problem = words::no_device(why, on, offline.collect(), is_one_ready);
    let hint = where_else(on, wanted, problem.exit);
    problem.hint(hint)
}

fn where_else(on: &Where, wanted: &str, exit: Exit) -> String {
    let list = match on {
        Where::Tag { tag } if exit != Exit::Failed => format!("meh device list --tag {tag}"),
        _ => "meh device list".to_owned(),
    };
    if wanted.eq_ignore_ascii_case("anywhere") {
        list
    } else {
        format!("--on anywhere, or {list}")
    }
}

async fn model(
    reach: &Reach,
    computer: DeviceId,
    profile: ProfileId,
    asked: &StartThread,
) -> ModelChoice {
    let set = reach.index.state.profiles[&profile].choice.clone();
    let base = match (&asked.model, set) {
        (Some(model), _) => ModelChoice {
            model: model.clone(),
            effort: None,
        },
        (None, Some(choice)) => choice,
        (None, None) => {
            let command = WorkerCommand::Models { profile };
            let models: Vec<Model> = reach.worker(computer, &command).await.unwrap_or_default();
            let usual = models.iter().find(|model| model.is_default);
            let usual = usual.or(models.first());
            ModelChoice {
                model: usual.map_or_else(|| "default".to_owned(), |model| model.id.clone()),
                effort: usual.and_then(|model| model.default_effort.clone()),
            }
        }
    };
    ModelChoice {
        effort: asked.effort.clone().or(base.effort),
        model: base.model,
    }
}

async fn name_of(reach: &Reach, id: ThreadId) -> (String, String) {
    const TRIES: u32 = 10;
    let mut known = (id.to_string(), "New thread".to_owned());
    for _ in 0..TRIES {
        let Ok(index) = reach.get("/v1/index").await else {
            break;
        };
        let all = reach.threads_in(&index);
        if let Some(thread) = all.iter().find(|thread| thread.id == id) {
            known = (names::name(&all, thread), thread.summary().title.clone());
            if thread.branch.is_some() {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    known
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_cant_run_there_gets_told_where_else() {
        let gpu = Where::Tag { tag: "gpu".into() };
        for (on, wanted, exit, hint) in [
            (
                &gpu,
                "gpu",
                Exit::Unreachable,
                "--on anywhere, or meh device list --tag gpu",
            ),
            (
                &gpu,
                "gpu",
                Exit::Failed,
                "--on anywhere, or meh device list",
            ),
            (
                &Where::Anywhere,
                "anywhere",
                Exit::Refused,
                "meh device list",
            ),
        ] {
            assert_eq!(where_else(on, wanted, exit), hint);
        }
    }
}
