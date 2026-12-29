use super::{ANSWERS_WITHIN, deletes_there, takes_spaces};
use crate::{
    Gateway, Keep, Result, Step, View,
    components::spaces,
    now_ms,
    shared::{access::Caller, api::asks},
};
use meh_link::{
    api::{
        Scope, SpaceSummary,
        spaces::{
            CreateSpace, MAX_BRIEF_BYTES, SPACES_OFF, SpaceInputs, valid_group, valid_links,
            valid_name,
        },
        worker_commands::CreateSpaceFolder,
    },
    rpc::RpcError,
};
use meh_proto::id::{SpaceId, ThreadId};

const FIRST_REV: u64 = 1;

fn planned(view: &View, asked: &CreateSpace) -> Result<SpaceSummary> {
    let settings = &view.index().state;
    let owner = asked.owner_device_id;
    let group = valid_group(settings, asked.group.as_deref())?;
    spaces::can_own(settings, owner, &group)?;
    takes_spaces(view, owner)?;
    valid_links(settings, group.as_ref(), &asked.linked_projects)?;
    let brief = asked.brief.as_ref().map_or(0, String::len);
    if brief > MAX_BRIEF_BYTES {
        return Err(RpcError::from(spaces::BRIEF_TOO_LARGE).into());
    }
    let icon = asked.icon.as_ref().map(|icon| icon.normalized());
    Ok(SpaceSummary {
        thread_id: ThreadId::made_at(now_ms()),
        owner_device_id: owner,
        name: valid_name(&asked.name)?,
        group,
        icon: icon.transpose()?.flatten(),
        linked_projects: asked.linked_projects.clone(),
        inputs_rev: FIRST_REV,
        has_begun: false,
        unavailable: false,
        deleting: false,
        memory_hash: None,
        files_rev: 0,
    })
}

pub(super) async fn create_space(
    gateway: Gateway,
    caller: Caller,
    asked: CreateSpace,
) -> Result<SpaceSummary> {
    let space = asked.id;
    let lock = gateway.with(|core| spaces::lock(&mut core.view(), space));
    let _alone = lock.lock().await;
    let known = gateway.with(|core| {
        let view = core.view();
        if !view.index().state.advanced.spaces {
            return Err(RpcError::from(SPACES_OFF).into());
        }
        match view.index().spaces.contains_key(&space) {
            true => spaces::find_editable(&view, space).map(Some),
            false => Ok(None),
        }
    })?;
    if let Some(known) = known {
        return Ok(known);
    }
    let planned = gateway.with(|core| planned(&core.view(), &asked))?;
    let owner = planned.owner_device_id;
    let brief = asked.brief.unwrap_or_default();
    let inputs = SpaceInputs {
        name: planned.name.clone(),
        linked_projects: planned.linked_projects.clone(),
        brief: brief.clone(),
        inputs_rev: planned.inputs_rev,
    };
    let plan = |step: &mut Step| spaces::plan_folder(step, space, owner);
    gateway.with(|core| core.act(&caller, Keep::ForSure, plan))?;
    let made = makes(&gateway, &caller, (space, &planned), (inputs, brief)).await;
    if made.is_err() {
        gateway.with(|core| deletes_there(&mut core.view(), owner));
    }
    made.map(|()| planned)
}

async fn makes(
    gateway: &Gateway,
    caller: &Caller,
    (space, planned): (SpaceId, &SpaceSummary),
    (inputs, brief): (SpaceInputs, String),
) -> Result<()> {
    let owner = planned.owner_device_id;
    let folder = CreateSpaceFolder { space, inputs };
    asks(gateway, caller, owner, folder, ANSWERS_WITHIN).await?;
    let caller = gateway.admits_again(caller, &[Scope::Admin])?;
    let save = |step: &mut Step| {
        let settings = step.settings();
        if !settings.advanced.spaces {
            return Err(RpcError::from(SPACES_OFF).into());
        }
        spaces::can_own(settings, owner, &planned.group)?;
        valid_links(settings, planned.group.as_ref(), &planned.linked_projects)?;
        spaces::keep_folder(step, space)?;
        spaces::put(step, space, planned)?;
        spaces::store_brief(step, space, &brief)?;
        if step.settings().chat_in(&planned.group).is_none() {
            let at_ms = step.now_ms();
            step.edit(|state| {
                state.ensure_chat_room(planned.group.clone(), at_ms);
                Ok(())
            })?;
        }
        step.log(format!("made the space {}", planned.name));
        Ok(())
    };
    gateway.with(|core| core.act(&caller, Keep::ForSure, save))
}
