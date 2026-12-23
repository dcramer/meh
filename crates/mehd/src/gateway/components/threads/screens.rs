use crate::gateway::{
    Gateway, Result, View,
    shared::{
        access::Caller,
        api::{ToThread, relayed, where_it_runs},
        streams::comes,
    },
};
use axum::body::Body;
use meh_link::api::{Open, icon_of_screens, order, screen::FollowScreen, threads::ListScreens};

pub(super) fn icon_of(view: &View, by: &str) -> String {
    let kept = view.index().state.extensions.get(by);
    icon_of_screens(kept.map(|kept| &*kept.manifest))
}

pub(super) async fn list(gateway: Gateway, caller: Caller, asked: ListScreens) -> Result<Open> {
    let mut open = relayed::<_, ToThread>(gateway.clone(), caller, asked).await?;
    gateway.with(|core| {
        let view = core.view();
        for screen in &mut open.all {
            screen.usual_icon = icon_of(&view, &screen.by);
        }
    });
    Ok(open)
}

pub(super) async fn follow(gateway: Gateway, caller: Caller, screen: FollowScreen) -> Result<Body> {
    let device = gateway.with(|core| where_it_runs(&core.view(), screen.thread))?;
    let shows = |to| order::ShowScreen { screen, to };
    Ok(comes(&gateway, Some(&caller), device, shows).await?.1)
}
