use super::{asks, guide::who_have_it, store};
use crate::gateway::{Gateway, Keep, Result, shared::access::Caller};
use meh_daemon_common::icon_drawing::{draw_png_only, draw_upload};
use meh_link::{
    answer::Failure,
    api::{
        Scope,
        for_worker::FindProjectIcon,
        order,
        projects::{DiscoverProjectIcon, DiscoveredProjectIcon, SetProjectIcon},
    },
    icons::Icon,
    shared::{ProjectIconOverride, setting::CantSet},
};
use meh_proto::id::ProjectId;

pub(super) async fn set_project_icon(
    gateway: Gateway,
    caller: Caller,
    asked: SetProjectIcon,
) -> Result<Icon> {
    let SetProjectIcon { project, bytes } = asked;
    gateway.with(|core| can_have_icon(&core.view().index().state, project))?;
    let found = meh_telemetry::blocking(move || draw_upload(&bytes.0))
        .await
        .map_err(|_| Failure::from("couldn't read that image"))?
        .map_err(Failure::from)?;
    let caller = gateway.admits_again(&caller, &[Scope::Admin])?;
    let drawn = found.drawn;
    let icon = drawn.icon.clone();
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            can_have_icon(step.settings(), project)?;
            let name = step.settings().project_name(project);
            store::set_icon(step, project, drawn.clone())?;
            step.edit(|state| {
                let its = state
                    .projects
                    .get_mut(&project)
                    .ok_or(CantSet::Gone("project"))?;
                its.icon = Some(ProjectIconOverride {
                    label: None,
                    tint: None,
                    image: Some(icon.clone()),
                });
                Ok(())
            })?;
            step.log(format!("changed the icon of {name}"));
            Ok(icon.clone())
        })
    })
}

pub(super) async fn discover_project_icon(
    gateway: Gateway,
    caller: Caller,
    asked: DiscoverProjectIcon,
) -> Result<DiscoveredProjectIcon> {
    let DiscoverProjectIcon { project, expected } = asked;
    let (others, last) = gateway.with(|core| {
        let view = core.view();
        can_have_icon(&view.index().state, project)?;
        who_have_it(view.index(), project)
    })?;
    let mut devices = others;
    devices.push(last);
    let mut saw_none = false;
    let mut last_error = None;
    let mut found = None;
    for device in devices {
        let command = FindProjectIcon { project }.into();
        let what = order::Worker { command }.into();
        match asks::<FindProjectIcon>(&gateway, &caller, device, None, what).await {
            Ok(Some(bytes)) => {
                let drawn = meh_telemetry::blocking(move || draw_png_only(&bytes.0))
                    .await
                    .ok()
                    .flatten();
                if let Some(drawn) = drawn {
                    found = Some(drawn);
                    break;
                }
                saw_none = true;
            }
            Ok(None) => {
                saw_none = true;
            }
            Err(error) => {
                last_error = Some(error);
            }
        }
    }
    let Some(found) = found else {
        if saw_none {
            return Ok(DiscoveredProjectIcon::default());
        }
        return match last_error {
            Some(error) => Err(error),
            None => Ok(DiscoveredProjectIcon::default()),
        };
    };
    let caller = gateway.admits_again(&caller, &[Scope::Admin])?;
    let drawn = found.drawn;
    let icon = drawn.icon.clone();
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| {
            can_have_icon(step.settings(), project)?;
            let current = step
                .settings()
                .projects
                .get(&project)
                .and_then(|it| it.icon.clone());
            if current != expected {
                return Ok(DiscoveredProjectIcon {
                    icon: current.and_then(|it| it.image),
                    superseded: true,
                });
            }
            let name = step.settings().project_name(project);
            store::set_icon(step, project, drawn.clone())?;
            step.edit(|state| {
                let its = state
                    .projects
                    .get_mut(&project)
                    .ok_or(CantSet::Gone("project"))?;
                its.icon = Some(ProjectIconOverride {
                    label: None,
                    tint: None,
                    image: Some(icon.clone()),
                });
                Ok(())
            })?;
            step.log(format!("found an icon for {name}"));
            Ok(DiscoveredProjectIcon {
                icon: Some(icon.clone()),
                superseded: false,
            })
        })
    })
}

fn can_have_icon(state: &meh_link::shared::State, project: ProjectId) -> Result<()> {
    let its = state
        .projects
        .get(&project)
        .ok_or(CantSet::Gone("project"))?;
    if its.is_for_chats {
        return Err(CantSet::is_for_chats().into());
    }
    Ok(())
}
