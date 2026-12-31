mod briefs;
mod creating;
mod deleting;
mod editing;
mod files;
mod memory;
mod messages;
mod reading;
#[cfg(test)]
mod tests;

pub use deleting::deletes_there;
#[cfg(test)]
pub(crate) use deleting::{delete_space, delete_space_with_artifacts};
pub use editing::update_space_for_agent;
pub use memory::takes_snapshot;
pub use reading::{read_space_context_for_agent, read_space_file_for_agent};

use crate::{GatewayError, Result, View, components::spaces, shared::api::Routes, shared::devices};
use meh_link::{
    api::SpaceSummary,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{DeviceId, SpaceId};
use std::time::Duration;

const ANSWERS_WITHIN: Duration = Duration::from_secs(2 * 60);

pub fn routes() -> Routes {
    Routes::default()
        .on(creating::create_space)
        .on(editing::update_space)
        .on(editing::set_space_icon)
        .on(deleting::delete_space)
        .on(deleting::delete_space_with_artifacts)
        .on(briefs::get_space_brief)
        .on(briefs::put_space_brief)
        .on(memory::get_space_memory)
        .on(memory::put_space_memory)
        .on(files::get_space_files)
        .on(files::put_space_file)
        .on(files::delete_space_file)
        .on(messages::send_to_space)
}

fn takes_spaces(view: &View, device: DeviceId) -> Result<()> {
    let index = view.index();
    let name = index.state.device_name(device);
    let is_supported = index
        .workers
        .get(&device)
        .is_some_and(|info| info.spaces.is_supported);
    if !is_supported {
        let why = format!("{name} needs an update before it can have a space");
        return Err(RpcError::new(RpcErrorKind::TooOld, why).into());
    }
    devices::is_up_to_date(&index.state, device)?;
    match view.has_said_hello(device) {
        true => Ok(()),
        false => Err(GatewayError::Offline(name)),
    }
}

fn reachable(view: &View, space: SpaceId) -> Result<SpaceSummary> {
    let its = spaces::find_editable(view, space)?;
    let name = view.index().state.device_name(its.owner_device_id);
    if its.unavailable {
        let why = format!("the folder of {} isn't on {name}", its.name);
        return Err(RpcError::new(RpcErrorKind::Gone, why).into());
    }
    takes_spaces(view, its.owner_device_id)?;
    Ok(its)
}
