use super::{Answer, or_none};
use crate::{desk::Desk, problem, problem::Problem, words::say};
use meh_link::api::ask::{self, ProjectBeside};
use meh_proto::{
    event::OtherProject,
    id::{ProjectId, ThreadId},
};

async fn known(desk: &Desk, thread: ThreadId) -> problem::Result<(ProjectId, Vec<ProjectBeside>)> {
    let worker = desk.worker();
    if worker.is_sandboxed(thread).map_err(say)? {
        let why = "a thread in a sandbox can't reach other projects";
        return Err(Problem::refused(why).hint("the same without a project"));
    }
    let own = worker.project(thread).map_err(say)?;
    Ok((own, desk.ask(ask::Projects { project: own }).await?))
}

fn line(its: &ProjectBeside, own: ProjectId) -> String {
    let repository = its.repository.as_ref();
    let repository = repository.map_or_else(String::new, |its| format!(" ({its})"));
    let is_own = if its.id == own { ", yours" } else { "" };
    format!("{}{repository}{is_own}", its.name)
}

pub async fn list(desk: &Desk, thread: ThreadId) -> Answer {
    let (own, all) = known(desk, thread).await?;
    Ok(or_none(all.iter().map(|its| line(its, own)).collect()))
}

pub async fn other(
    desk: &Desk,
    thread: ThreadId,
    wanted: Option<&str>,
) -> problem::Result<Option<OtherProject>> {
    let Some(wanted) = wanted.map(str::trim).filter(|wanted| !wanted.is_empty()) else {
        return Ok(None);
    };
    let (own, all) = known(desk, thread).await?;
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
            Err(Problem::from(why).hint("project_list, to see them"))
        }
        _ => {
            let ids = found.iter().map(|its| {
                let repository = its.repository.as_deref().unwrap_or("no repository");
                format!("{} ({repository})", its.id)
            });
            let ids: Vec<_> = ids.collect();
            let why = format!("{} projects are called {wanted}", found.len());
            Err(Problem::from(why).hint(format!("one of their IDs: {}", ids.join(", "))))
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
