use super::{State, page, see};
use crate::{
    gateway::{
        Gateway, Keep, Result, While,
        shared::{access::Caller, api::Routes},
    },
    now_ms,
};
use meh_link::api::notifications::{
    ListNotifications, NotificationPage, SayHere, SeeNotifications,
};

const USUAL: usize = 50;
const MOST: usize = 200;

pub fn routes() -> Routes {
    Routes::default()
        .on(list_notifications)
        .on(see_notifications)
        .on(say_here)
}

pub async fn list_notifications(
    gateway: Gateway,
    _: Caller,
    asked: ListNotifications,
) -> Result<NotificationPage> {
    let limit = asked.limit.unwrap_or(USUAL).clamp(1, MOST);
    gateway.with(|core| page(&core.view(), asked.after.as_deref(), limit))
}

pub async fn see_notifications(gateway: Gateway, _: Caller, _: SeeNotifications) -> Result<()> {
    gateway.with(|core| core.save(While::ItsTheGateway, Keep::Soon, see))
}

pub async fn say_here(gateway: Gateway, caller: Caller, _: SayHere) -> Result<()> {
    gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        state.is_used(caller.device(), now_ms());
    });
    Ok(())
}
