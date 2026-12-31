use crate::{
    Gateway, Keep, Result,
    shared::{access::Caller, api::Routes, sidebar_order},
};
use meh_link::{api::sidebar_order::MoveSidebarItem, rpc::RpcError};

pub fn routes() -> Routes {
    Routes::default().on(move_sidebar_item)
}

pub async fn move_sidebar_item(
    gateway: Gateway,
    caller: Caller,
    asked: MoveSidebarItem,
) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let order = asked.order_after(view.index()).map_err(RpcError::from)?;
        let name = asked.item.object().name(view.index());
        let line = format!("moved \"{}\" in the sidebar", name.unwrap_or_default());
        core.act(&caller, Keep::ForSure, |step| {
            step.log(line);
            sidebar_order::set_order(step, order)
        })
    })
}
