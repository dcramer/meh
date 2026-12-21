use super::{adding, chatgpt, signing_in};
use crate::gateway::shared::{api::Routes, settings::set};
use meh_link::api::profiles::{GroupProfile, RemoveProfile, RenameProfile};

pub fn routes() -> Routes {
    Routes::default()
        .on(adding::get_accounts)
        .on(adding::add)
        .on(adding::install)
        .on(signing_in::start)
        .on(signing_in::send_code)
        .on(signing_in::end)
        .on(chatgpt::start)
        .on(chatgpt::finish)
        .on(set::<RenameProfile>)
        .on(set::<GroupProfile>)
        .on(set::<RemoveProfile>)
}
