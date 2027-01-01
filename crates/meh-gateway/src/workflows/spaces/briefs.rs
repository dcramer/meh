use crate::{Gateway, Keep, Result, View, components::spaces, shared::access::Caller};
use meh_daemon_common::space_instructions::render_agents_md;
use meh_link::{
    api::spaces::{GetSpaceBrief, PutSpaceBrief, SpaceBrief},
    icons::sum_of,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::SpaceId;

const CHANGED: &str = "the brief changed since you opened it. Look at it again first";

fn brief_of(view: &View, space: SpaceId) -> Result<SpaceBrief> {
    let its = spaces::find(view, space)?;
    let inputs = spaces::inputs(view, space, &its)?;
    let state = &view.index().state;
    let linked = inputs.linked_projects.iter();
    let names = linked.filter_map(|id| Some((*id, state.projects.get(id)?.name_with_repository())));
    Ok(SpaceBrief {
        content_hash: sum_of(inputs.brief.as_bytes()),
        rendered_preview: render_agents_md(&inputs, &names.collect()),
        text: inputs.brief,
    })
}

pub(super) async fn get_space_brief(
    gateway: Gateway,
    _: Caller,
    asked: GetSpaceBrief,
) -> Result<SpaceBrief> {
    gateway.with(|core| brief_of(&core.view(), asked.space))
}

pub(super) async fn put_space_brief(
    gateway: Gateway,
    caller: Caller,
    asked: PutSpaceBrief,
) -> Result<SpaceBrief> {
    let PutSpaceBrief {
        space,
        text,
        expected_hash,
    } = asked;
    gateway.with(|core| {
        let its = spaces::find_editable(&core.view(), space)?;
        let now = brief_of(&core.view(), space)?;
        if now.text != text {
            if now.content_hash != expected_hash {
                return Err(RpcError::new(RpcErrorKind::MovedOn, CHANGED).into());
            }
            core.act(&caller, Keep::ForSure, |step| {
                spaces::set_brief(step, space, &its, &text)?;
                step.log(format!("changed the brief of the space {}", its.name));
                Ok(())
            })?;
        }
        brief_of(&core.view(), space)
    })
}
