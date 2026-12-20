use super::{adding, chatgpt, handoff};
use crate::gateway::shared::{api::Routes, settings::set};
use meh_link::api::profiles::{GroupProfile, RemoveProfile, RenameProfile};

pub fn routes() -> Routes {
    Routes::default()
        .on(adding::get_accounts)
        .on(adding::add)
        .on(adding::start)
        .on(adding::finish)
        .on(adding::install)
        .on(handoff::get)
        .on(handoff::send_code)
        .on(handoff::cancel)
        .on(chatgpt::start)
        .on(chatgpt::finish)
        .on(set::<RenameProfile>)
        .on(set::<GroupProfile>)
        .on(set::<RemoveProfile>)
}
