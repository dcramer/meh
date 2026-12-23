use crate::{
    gateway::{
        Gateway, View,
        components::{
            connectors,
            skills::{Fetching, Provider, Says, Unhad},
        },
    },
    mcp::skills::NotWhole,
    packs::listed::Version,
};
use meh_link::shared::Whose;

pub const PROVIDER: Provider = Provider {
    all: connectors::everyone,
    says,
    without_secrets: connectors::without_secrets,
    fetch,
};

fn says(view: &View, whose: Whose) -> Option<Says> {
    let connectors::HasSkills {
        mark,
        leads_to,
        cant_send,
        listed,
    } = connectors::has_skills(view, whose)?;
    Some(Says {
        mark,
        leads_to,
        cant_send: cant_send.map(str::to_owned),
        listed,
    })
}

fn fetch(gateway: Gateway, whose: Whose, uri: String, is: Version) -> Fetching {
    Box::pin(async move {
        let copy = connectors::copy_of_a_skill(&gateway, whose, &uri, &is.sum).await;
        copy.map_err(|why| match why {
            NotWhole::IsAnother(why) => Unhad::IsAnother(why),
            NotWhole::Because(why) => Unhad::ForNow(why.message.into()),
        })
    })
}
