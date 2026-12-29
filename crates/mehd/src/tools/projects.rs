use super::Answer;
use crate::{cli_error, cli_error::CliError, local_device::LocalDevice};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::worker_rpc::{self, ProjectBeside},
    placement,
};
use meh_proto::{
    event::OtherProject,
    id::{ChatId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use serde::Serialize;
use std::ops::Not;

#[derive(Serialize)]
struct ProjectRow<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<&'a str>,
    #[serde(skip_serializing_if = "Not::not")]
    current: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    on_this_device: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'static str>,
}

#[derive(Serialize)]
struct ProjectList<'a> {
    projects: Vec<ProjectRow<'a>>,
}

pub(super) fn own_that_reaches_others(
    local_device: &LocalDevice,
    thread: ThreadId,
) -> cli_error::Result<ThreadTarget> {
    let worker = local_device.worker();
    if worker.is_sandboxed(thread).map_err(error_string)? {
        let why = "a thread in a sandbox can't reach other projects";
        return Err(CliError::refused(why).hint("the same without a project"));
    }
    Ok(worker.target(thread).map_err(error_string)?)
}

pub enum TargetLabel {
    Project(String),
    Space(String),
    Chat,
}

pub fn label(local_device: &LocalDevice, target: impl Into<ThreadTarget>) -> TargetLabel {
    let (state, target) = (local_device.state(), target.into());
    match target {
        ThreadTarget::Chat(_) => TargetLabel::Chat,
        ThreadTarget::Space(_) => TargetLabel::Space(
            state
                .target_name(target)
                .map_or_else(|| "another space".to_owned(), std::borrow::Cow::into_owned),
        ),
        ThreadTarget::Project(_) => TargetLabel::Project(state.target_name(target).map_or_else(
            || "another project".to_owned(),
            std::borrow::Cow::into_owned,
        )),
    }
}

pub fn chats_in_group(local_device: &LocalDevice, own: ThreadTarget) -> Vec<ChatId> {
    let state = local_device.state();
    state
        .chats
        .keys()
        .copied()
        .filter(|chat| placement::shares_a_group(&state, own, *chat))
        .collect()
}

pub fn looks_in_for_threads(
    local_device: &LocalDevice,
    thread: ThreadId,
    wanted: Option<&str>,
) -> cli_error::Result<ThreadTarget> {
    let Some(wanted) = named(wanted) else {
        return Ok(local_device.worker().target(thread).map_err(error_string)?);
    };
    let own = own_that_reaches_others(local_device, thread)?;
    let state = local_device.state();
    let projects = placement::all_beside(&state, own);
    match called(&projects, wanted) {
        Ok(its) => Ok(its.id.into()),
        Err(problem) if problem.exit == crate::cli_error::ExitCode::Usage => Err(problem),
        Err(problem) => {
            let chats: Vec<ChatId> = state
                .chats
                .keys()
                .copied()
                .filter(|chat| placement::shares_a_group(&state, own, *chat))
                .collect();
            if let Some(&chat) = chats
                .iter()
                .find(|id| id.to_string().eq_ignore_ascii_case(wanted))
            {
                return Ok(chat.into());
            }
            if wanted.eq_ignore_ascii_case("chats") {
                return match chats.as_slice() {
                    [chat] => Ok((*chat).into()),
                    [] => Err(CliError::refused("no chats are available in this group")),
                    many => {
                        let ids: Vec<_> = many.iter().map(ChatId::to_string).collect();
                        let why = format!("{} chat rooms exist in this group", many.len());
                        Err(CliError::usage(why)
                            .hint(format!("one of their IDs: {}", ids.join(", "))))
                    }
                };
            }
            if state.advanced.spaces {
                let spaces: Vec<(SpaceId, &str)> = state
                    .spaces
                    .iter()
                    .filter(|(id, its)| {
                        placement::shares_a_group(&state, own, **id)
                            && (id.to_string().eq_ignore_ascii_case(wanted)
                                || its.name.eq_ignore_ascii_case(wanted))
                    })
                    .map(|(id, its)| (*id, its.name.as_str()))
                    .collect();
                match spaces.as_slice() {
                    [(id, _)] => return Ok((*id).into()),
                    [] => {}
                    many => {
                        let ids: Vec<_> = many.iter().map(|(id, _)| id.to_string()).collect();
                        let why = format!("{} spaces are called {wanted}", many.len());
                        return Err(CliError::usage(why)
                            .hint(format!("one of their IDs: {}", ids.join(", "))));
                    }
                }
            }
            Err(problem)
        }
    }
}

async fn known(
    local_device: &LocalDevice,
    thread: ThreadId,
) -> cli_error::Result<(ThreadTarget, Vec<ProjectBeside>)> {
    let own = own_that_reaches_others(local_device, thread)?;
    Ok((
        own,
        local_device
            .ask(worker_rpc::Projects { target: own })
            .await?,
    ))
}

fn named(wanted: Option<&str>) -> Option<&str> {
    wanted.map(str::trim).filter(|wanted| !wanted.is_empty())
}

pub fn looks_in(
    local_device: &LocalDevice,
    thread: ThreadId,
    wanted: Option<&str>,
) -> cli_error::Result<ThreadTarget> {
    let Some(wanted) = named(wanted) else {
        return Ok(local_device.worker().target(thread).map_err(error_string)?);
    };
    let own = own_that_reaches_others(local_device, thread)?;
    Ok(
        called(&placement::all_beside(&local_device.state(), own), wanted)?
            .id
            .into(),
    )
}

pub fn name(local_device: &LocalDevice, target: impl Into<ThreadTarget>) -> String {
    let (state, target) = (local_device.state(), target.into());
    match state.target_name(target) {
        Some(_) if target.is_chat() => "the person's chats".to_owned(),
        Some(name) if target.space().is_some() => format!("the space {name}"),
        Some(name) => format!("the project {name}"),
        None => "another project".to_owned(),
    }
}

pub fn short_name(local_device: &LocalDevice, target: impl Into<ThreadTarget>) -> String {
    let (state, target) = (local_device.state(), target.into());
    match state.target_name(target) {
        Some(_) if target.is_chat() => "chats".to_owned(),
        Some(name) if target.space().is_none() => name.into_owned(),
        _ => "another project".to_owned(),
    }
}

fn row(its: &ProjectBeside, own: ThreadTarget, is_available: bool) -> ProjectRow<'_> {
    let (on_this_device, note) = match own {
        _ if is_available => (None, None),
        ThreadTarget::Project(_) | ThreadTarget::Chat(_) => (
            Some(false),
            Some("not on this device; start there with thread_start and on"),
        ),
        ThreadTarget::Space(_) => (None, Some("no device that's online can run it")),
    };
    ProjectRow {
        name: &its.name,
        repository: its.repository.as_deref(),
        current: own.is_in(its.id),
        on_this_device,
        note,
    }
}

pub async fn list(local_device: &LocalDevice, thread: ThreadId) -> Answer {
    let (own, here) = known(local_device, thread).await?;
    let mut all = placement::all_beside(&local_device.state(), own);
    all.retain(|its| here.iter().all(|here| here.id != its.id));
    let projects: Vec<_> = here
        .iter()
        .map(|its| row(its, own, true))
        .chain(all.iter().map(|its| row(its, own, false)))
        .collect();
    serde_json::to_string(&ProjectList { projects })
        .map_err(error_string)
        .map_err(CliError::from)
}

pub async fn other(
    local_device: &LocalDevice,
    thread: ThreadId,
    wanted: Option<&str>,
) -> cli_error::Result<Option<OtherProject>> {
    let Some(wanted) = named(wanted) else {
        return Ok(None);
    };
    let (own, all) = known(local_device, thread).await?;
    let its = called(&all, wanted)?;
    Ok((!own.is_in(its.id)).then(|| OtherProject {
        id: its.id,
        name: its.name.clone(),
    }))
}

fn called<'a>(all: &'a [ProjectBeside], wanted: &str) -> cli_error::Result<&'a ProjectBeside> {
    let is_it = |its: &&ProjectBeside| {
        let repository = its.repository.as_deref().unwrap_or_default();
        its.id.to_string().eq_ignore_ascii_case(wanted)
            || its.name.eq_ignore_ascii_case(wanted)
            || repository.eq_ignore_ascii_case(wanted)
    };
    let found: Vec<_> = all.iter().filter(is_it).collect();
    match found[..] {
        [its] => Ok(its),
        [] => {
            let why = format!("no project here is called {wanted}");
            Err(CliError::refused(why).hint("project_list, to see them"))
        }
        _ => {
            let ids = found.iter().map(|its| {
                let repository = its.repository.as_deref().unwrap_or("no repository");
                format!("{} ({repository})", its.id)
            });
            let ids: Vec<_> = ids.collect();
            let why = format!("{} projects are called {wanted}", found.len());
            Err(CliError::usage(why).hint(format!("one of their IDs: {}", ids.join(", "))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ProjectId;
    use serde_json::json;

    fn project(at: u64, name: &str, repository: Option<&str>) -> ProjectBeside {
        ProjectBeside {
            id: ProjectId::made_at(at),
            name: name.into(),
            repository: repository.map(str::to_owned),
        }
    }

    #[test]
    fn a_project_is_found_by_its_name_or_repository_and_never_guessed() {
        let all = [
            project(1, "api", Some("acme/api-server")),
            project(2, "web", Some("acme/web")),
            project(3, "Web", None),
        ];
        let found = |wanted: &str| called(&all, wanted).map(|its| its.id);
        assert_eq!(found("API").unwrap(), all[0].id);
        assert_eq!(found("acme/api-server").unwrap(), all[0].id);
        assert_eq!(found("acme/web").unwrap(), all[1].id);
        assert_eq!(found(&all[2].id.to_string()).unwrap(), all[2].id);
        let several = found("web").unwrap_err();
        assert_eq!(several.text, "2 projects are called web");
        assert!(several.hint.unwrap().contains(&all[2].id.to_string()));
        let none = found("ap").unwrap_err();
        assert_eq!(none.text, "no project here is called ap");
        assert_eq!(
            json!(row(&all[0], all[0].id.into(), true)),
            json!({"name": "api", "repository": "acme/api-server", "current": true})
        );
        assert_eq!(
            json!(row(&all[2], all[0].id.into(), false)),
            json!({
                "name": "Web",
                "on_this_device": false,
                "note": "not on this device; start there with thread_start and on"
            })
        );
    }
}
