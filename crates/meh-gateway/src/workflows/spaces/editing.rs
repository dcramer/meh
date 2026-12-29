use crate::{Gateway, Keep, Result, Step, components::spaces, shared::access::Caller};
use meh_daemon_common::icon_drawing::draw_upload;
use meh_link::{
    api::{
        Scope, SpaceSummary,
        spaces::{
            SetSpaceIcon, SpaceChange, SpaceIconOverride, UpdateSpace, valid_group, valid_name,
        },
    },
    icons::Icon,
    rpc::RpcError,
    shared::{ProjectIconOverride, State as Settings},
};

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
            let base = ProjectIconOverride {
                image: Some(icon.clone()),
                ..ProjectIconOverride::default()
            };
            let next = SpaceSummary {
                icon: Some(SpaceIconOverride { base, glyph: None }),
                ..before.clone()
            };
            spaces::set_icon(step, space, Some(drawn))?;
            spaces::put(step, space, &next)?;
            step.log(format!("changed the icon of the space {}", before.name));
            Ok(icon)
        })
    })
}
