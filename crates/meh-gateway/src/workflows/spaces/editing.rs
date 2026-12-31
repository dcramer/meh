use crate::{
    Gateway, Keep, Result, Step, While,
    components::{automations, spaces},
    shared::access::Caller,
    workflows::for_agents::may_update_space,
};
use meh_daemon_common::icon_drawing::draw_upload;
use meh_link::{
    api::{
        Scope, SpaceSummary,
        spaces::{
            MAX_BRIEF_BYTES, SetSpaceIcon, SpaceChange, SpaceIconChange, SpaceIconOverride,
            SpaceInputs, UpdateSpace, UpdatedSpace, valid_group, valid_links, valid_name,
        },
        worker_rpc,
    },
    icons::Icon,
    rpc::RpcError,
    shared::State as Settings,
};
use meh_proto::id::DeviceId;

fn new_icon(
    before: Option<&SpaceIconOverride>,
    asked: Option<SpaceIconOverride>,
) -> Result<Option<SpaceIconOverride>> {
    let Some(mut icon) = asked else {
        return Ok(None);
    };
    let kept = before.and_then(|before| before.base.image.as_ref());
    let image = icon.base.image.take_if(|image| Some(&*image) == kept);
    let icon = icon.normalized()?;
    let Some(image) = image else {
        return Ok(icon);
    };
    let mut icon = icon.unwrap_or_default();
    icon.base.image = Some(image);
    Ok(Some(icon))
}

fn apply(settings: &Settings, its: &mut SpaceSummary, change: SpaceChange) -> Result<String> {
    Ok(match change {
        SpaceChange::Name { name } => {
            let name = valid_name(&name)?;
            let words = format!("renamed the space {} to {name}", its.name);
            its.name = name;
            words
        }
        SpaceChange::Icon { icon } => {
            its.icon = new_icon(its.icon.as_ref(), icon)?;
            format!("changed the icon of the space {}", its.name)
        }
        SpaceChange::LinkedProjects { linked_projects } => {
            its.linked_projects = linked_projects;
            format!("changed the projects of the space {}", its.name)
        }
        SpaceChange::Group { group } => {
            its.group = valid_group(settings, group.as_deref())?;
            match &its.group {
                Some(group) => format!("moved the space {} to {group}", its.name),
                None => format!("moved the space {} out of its group", its.name),
            }
        }
    })
}

fn has_image(its: &SpaceSummary) -> bool {
    its.icon
        .as_ref()
        .is_some_and(|icon| icon.base.image.is_some())
}

pub(super) async fn update_space(
    gateway: Gateway,
    caller: Caller,
    asked: UpdateSpace,
) -> Result<SpaceSummary> {
    let UpdateSpace { space, changes } = asked;
    gateway.with(|core| {
        let before = spaces::find_editable(&core.view(), space)?;
        core.act(&caller, Keep::ForSure, |step: &mut Step| {
            let mut next = before.clone();
            for change in changes {
                let words = apply(step.settings(), &mut next, change)?;
                step.log(words);
            }
            let next = spaces::edit(step, space, &before, next)?;
            if next.linked_projects != before.linked_projects {
                automations::fit_space_links(step, space, &next.linked_projects)?;
            }
            if has_image(&before) && !has_image(&next) {
                spaces::set_icon(step, space, None)?;
            }
            if step.settings().chat_in(&next.group).is_none() {
                let at_ms = step.now_ms();
                step.edit(|state| {
                    state.ensure_chat_room(next.group.clone(), at_ms);
                    Ok(())
                })?;
            }
            Ok(next)
        })
    })
}

pub async fn update_space_for_agent(
    gateway: &Gateway,
    device: DeviceId,
    asked: worker_rpc::UpdateSpace,
) -> Result<UpdatedSpace> {
    let worker_rpc::UpdateSpace {
        space,
        thread,
        name,
        brief,
        link_projects,
        unlink_projects,
        icon,
    } = asked;
    let has_links = !link_projects.is_empty() || !unlink_projects.is_empty();
    if name.is_none() && brief.is_none() && !has_links && icon.is_none() {
        return Err(RpcError::from("provide at least one field to update").into());
    }
    if !link_projects.is_disjoint(&unlink_projects) {
        return Err(
            RpcError::from("can't both link and unlink the same project in one call").into(),
        );
    }
    let (icon_change, drawn_icon) = match icon {
        Some(SpaceIconChange::Upload { bytes }) => {
            if let Some(name) = &name {
                valid_name(name)?;
            }
            if let Some(brief) = &brief
                && brief.len() > MAX_BRIEF_BYTES
            {
                return Err(RpcError::from(spaces::BRIEF_TOO_LARGE).into());
            }
            gateway.with(|core| {
                let view = core.view();
                may_update_space(view.index(), device, thread, space)?;
                let before = spaces::find_editable(&view, space)?;
                if has_links {
                    valid_links(&view.index().state, before.group.as_ref(), &link_projects)?;
                }
                Ok::<_, crate::GatewayError>(())
            })?;
            let found = meh_telemetry::blocking(move || draw_upload(&bytes.0))
                .await
                .map_err(|_| RpcError::from("couldn't read that image"))?
                .map_err(RpcError::from)?;
            (None, Some(found.drawn))
        }
        other => (other, None),
    };
    gateway.with(|core| {
        let before = {
            let view = core.view();
            may_update_space(view.index(), device, thread, space)?;
            spaces::find_editable(&view, space)?
        };
        core.save_by(Some(device), While::ItsTheGateway, Keep::ForSure, |step| {
            let mut next = before.clone();
            if let Some(name) = name {
                let checked = valid_name(&name)?;
                if checked != next.name {
                    let words = apply(
                        step.settings(),
                        &mut next,
                        SpaceChange::Name { name: checked },
                    )?;
                    step.log(words);
                }
            }
            let uploaded = if let Some(drawn) = drawn_icon {
                next.icon = Some(SpaceIconOverride::from_image(drawn.icon.clone()));
                spaces::set_icon(step, space, Some(drawn))?;
                step.log(format!("changed the icon of the space {}", next.name));
                true
            } else {
                if let Some(icon) = icon_change {
                    let icon = match icon {
                        SpaceIconChange::Set { icon } => Some(icon),
                        SpaceIconChange::Reset => None,
                        SpaceIconChange::Upload { .. } => unreachable!(),
                    };
                    let words = apply(step.settings(), &mut next, SpaceChange::Icon { icon })?;
                    step.log(words);
                }
                false
            };
            if has_links {
                valid_links(step.settings(), next.group.as_ref(), &link_projects)?;
                let mut linked_projects = next.linked_projects.clone();
                linked_projects.extend(link_projects);
                for id in &unlink_projects {
                    linked_projects.remove(id);
                }
                if linked_projects != next.linked_projects {
                    let change = SpaceChange::LinkedProjects { linked_projects };
                    let words = apply(step.settings(), &mut next, change)?;
                    step.log(words);
                }
            }
            let brief_changed = match brief {
                Some(brief) => {
                    let changed = spaces::store_brief(step, space, &brief)?;
                    if changed {
                        step.log(format!("changed the brief of the space {}", next.name));
                    }
                    changed
                }
                None => false,
            };
            let mut next = spaces::edit(step, space, &before, next)?;
            if next.linked_projects != before.linked_projects {
                automations::fit_space_links(step, space, &next.linked_projects)?;
            }
            if brief_changed && next.inputs_rev == before.inputs_rev {
                next.inputs_rev += 1;
                spaces::put(step, space, &next)?;
            }
            if !uploaded && has_image(&before) && !has_image(&next) {
                spaces::set_icon(step, space, None)?;
            }
            let inputs_updated = next.inputs_rev != before.inputs_rev;
            let brief = spaces::brief(step.tx(), space)?;
            let inputs = SpaceInputs {
                name: next.name.clone(),
                linked_projects: next.linked_projects.clone(),
                brief,
                inputs_rev: next.inputs_rev,
            };
            Ok(UpdatedSpace {
                summary: next,
                inputs,
                brief_updated: Some(brief_changed),
                inputs_updated: Some(inputs_updated),
            })
        })
    })
}

pub(super) async fn set_space_icon(
    gateway: Gateway,
    caller: Caller,
    asked: SetSpaceIcon,
) -> Result<Icon> {
    let SetSpaceIcon { space, bytes } = asked;
    gateway.with(|core| spaces::find_editable(&core.view(), space))?;
    let found = meh_telemetry::blocking(move || draw_upload(&bytes.0))
        .await
        .map_err(|_| RpcError::from("couldn't read that image"))?
        .map_err(RpcError::from)?;
    let caller = gateway.admits_again(&caller, &[Scope::Admin])?;
    let drawn = found.drawn;
    let icon = drawn.icon.clone();
    gateway.with(|core| {
        let before = spaces::find_editable(&core.view(), space)?;
        core.act(&caller, Keep::ForSure, |step| {
            let next = SpaceSummary {
                icon: Some(SpaceIconOverride::from_image(icon.clone())),
                ..before.clone()
            };
            spaces::set_icon(step, space, Some(drawn))?;
            spaces::put(step, space, &next)?;
            step.log(format!("changed the icon of the space {}", before.name));
            Ok(icon)
        })
    })
}
