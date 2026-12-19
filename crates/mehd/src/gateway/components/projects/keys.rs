use crate::gateway::{
    Gateway, GatewayError, Keep, Result, Step,
    base::secrets::{Given, SecretId},
    shared::{access::Caller, servers::with_key},
};
use meh_link::{
    api::{
        Hidden,
        projects::{RemoveProjectKey, SetProjectKey},
    },
    servers::secrets,
    shared::{McpServer, setting::CantSet},
};
use meh_proto::id::ProjectId;

fn there(step: &Step, project: ProjectId, server: &str) -> Result<(String, McpServer)> {
    let its = step.settings().projects.get(&project);
    let its = its.ok_or(CantSet::Gone("project"))?;
    let server = its.servers.get(server);
    let server = server.ok_or(GatewayError::Worker("that server was removed".into()))?;
    Ok((its.name.clone(), server.clone()))
}

fn set(step: &mut Step, asked: SetProjectKey) -> Result<()> {
    let SetProjectKey {
        project,
        server: called,
        name,
        value: Hidden(value),
    } = asked;
    let value = value.trim();
    if value.is_empty() {
        return Err(GatewayError::Worker("that key is empty".into()));
    }
    let (its_name, before) = there(step, project, &called)?;
    let (server, name) = match secrets(&before).contains(&name) {
        true => (before.clone(), name),
        false => with_key(&called, before.clone(), Some(&name))?,
    };
    if server != before {
        step.edit(|state| {
            if let Some(its) = state.projects.get_mut(&project) {
                its.servers.insert(called, server);
            }
            Ok(())
        })?;
    }
    step.log(format!("set {name} for {its_name}"));
    let id = SecretId::Project { project, name };
    step.secrets()
        .set(&id, value.to_owned(), Some(Given::ByYou))?;
    Ok(())
}

pub(super) async fn set_project_key(
    gateway: Gateway,
    caller: Caller,
    asked: SetProjectKey,
) -> Result<()> {
    gateway.with(|core| core.act(&caller, Keep::ForSure, |step| set(step, asked)))
}

pub(super) async fn remove_project_key(
    gateway: Gateway,
    caller: Caller,
    asked: RemoveProjectKey,
) -> Result<()> {
    let RemoveProjectKey {
        project,
        server,
        name,
    } = asked;
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            let (its_name, server) = there(step, project, &server)?;
            if !secrets(&server).contains(&name) {
                return Err(GatewayError::Worker("it has no key called that".into()));
            }
            step.log(format!("removed {name} from {its_name}"));
            step.secrets().remove(&SecretId::Project { project, name });
            Ok(())
        })
    })
}

pub fn set_by_name(
    gateway: &Gateway,
    caller: &Caller,
    project: ProjectId,
    name: String,
    value: String,
) -> Result<()> {
    gateway.with(|core| {
        core.act(caller, Keep::ForSure, |step| {
            let its = step.settings().projects.get(&project);
            let its = its.map_or("a project", |project| &project.name);
            step.log(format!("set {name} for {its}"));
            let id = SecretId::Project { project, name };
            match value.is_empty() {
                true => drop(step.secrets().remove(&id)),
                false => step
                    .secrets()
                    .set_once_its_named(&id, value, Some(Given::ByYou))?,
            }
            Ok(())
        })
    })
}
