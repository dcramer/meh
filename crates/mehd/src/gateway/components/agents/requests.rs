use super::{adding, chatgpt};
use crate::gateway::shared::{api::Routes, settings::set};
use meh_link::api::profiles::RemoveProfile;

pub fn routes() -> Routes {
    Routes::default()
        .on(adding::get_accounts)
        .on(adding::add)
        .on(adding::start)
        .on(adding::finish)
        .on(adding::install)
        .on(chatgpt::start)
        .on(chatgpt::finish)
        .on(set::<RemoveProfile>)
}
