use super::{Answer, or_none};
use crate::{formatting::error_string, local_device::LocalDevice, problem, problem::Problem};
use meh_link::{
    api::ask::{self, ProjectBeside},
    place,
};
use meh_proto::{
    event::OtherProject,
    id::{ProjectId, ThreadId},
};

fn own_that_reaches_others(
    local_device: &LocalDevice,
    thread: ThreadId,
) -> problem::Result<ProjectId> {
    let worker = local_device.worker();
    if worker.is_sandboxed(thread).map_err(error_string)? {
        let why = "a thread in a sandbox can't reach other projects";
        return Err(Problem::refused(why).hint("the same without a project"));
    }
    Ok(worker.project(thread).map_err(error_string)?)
}

async fn known(
    local_device: &LocalDevice,
    thread: ThreadId,
) -> problem::Result<(ProjectId, Vec<ProjectBeside>)> {
    let own = own_that_reaches_others(local_device, thread)?;
    Ok((own, local_device.ask(ask::Projects { project: own }).await?))
}

fn named(wanted: Option<&str>) -> Option<&str> {
    wanted.map(str::trim).filter(|wanted| !wanted.is_empty())
}

pub fn looks_in(
    local_device: &LocalDevice,
    thread: ThreadId,
    wanted: Option<&str>,
) -> problem::Result<ProjectId> {
    let Some(wanted) = named(wanted) else {
        return Ok(local_device
            .worker()
            .project(thread)
            .map_err(error_string)?);
    };
    let own = own_that_reaches_others(local_device, thread)?;
    Ok(called(&place::all_beside(&local_device.state(), own), wanted)?.id)
}

pub fn name(local_device: &LocalDevice, project: ProjectId) -> String {
    match local_device.state().projects.get(&project) {
        Some(its) if its.is_for_chats => "the person's chats".to_owned(),
        Some(its) => format!("the project {}", its.name),
        None => "another project".to_owned(),
    }
}

fn line(its: &ProjectBeside, own: ProjectId) -> String {
    let repository = its.repository.as_ref();
    let repository = repository.map_or_else(String::new, |its| format!(" ({its})"));
    let is_own = if its.id == own { ", yours" } else { "" };
    format!("{}{repository}{is_own}", its.name)
}

pub async fn list(local_device: &LocalDevice, thread: ThreadId) -> Answer {
    let (own, here) = known(local_device, thread).await?;
    let mut all = place::all_beside(&local_device.state(), own);
    all.retain(|its| here.iter().all(|here| here.id != its.id));
    let elsewhere = all.iter();
    let elsewhere = elsewhere.map(|its| {
        format!(
            "{}, not on this device: only thread_start can start one there, with on",
            line(its, own)
        )
    });
    let here = here.iter().map(|its| line(its, own));
    Ok(or_none(here.chain(elsewhere).collect()))
}

pub async fn other(
    local_device: &LocalDevice,
    thread: ThreadId,
    wanted: Option<&str>,
) -> problem::Result<Option<OtherProject>> {
    let Some(wanted) = named(wanted) else {
        return Ok(None);
    };
    let (own, all) = known(local_device, thread).await?;
    let its = called(&all, wanted)?;
    Ok((its.id != own).then(|| OtherProject {
        id: its.id,
        name: its.name.clone(),
    }))
}

fn called<'a>(all: &'a [ProjectBeside], wanted: &str) -> problem::Result<&'a ProjectBeside> {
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
            Err(Problem::refused(why).hint("project_list, to see them"))
        }
        _ => {
            let ids = found.iter().map(|its| {
                let repository = its.repository.as_deref().unwrap_or("no repository");
                format!("{} ({repository})", its.id)
            });
            let ids: Vec<_> = ids.collect();
            let why = format!("{} projects are called {wanted}", found.len());
            Err(Problem::usage(why).hint(format!("one of their IDs: {}", ids.join(", "))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(line(&all[0], all[0].id), "api (acme/api-server), yours");
        assert_eq!(line(&all[2], all[0].id), "Web");
    }
}
