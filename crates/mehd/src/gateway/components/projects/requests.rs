use super::{
    adding::add_project,
    answering::{confirm_repository, refuse_repository},
    starting::start_project,
};
use crate::gateway::shared::{api::Routes, settings::set};
use meh_link::api::projects::{GetUnstarted, RemoveProject};

pub fn routes() -> Routes {
    Routes::default()
        .on(add_project)
        .relay::<GetUnstarted, _>()
        .on(start_project)
        .on(confirm_repository)
        .on(refuse_repository)
        .on(set::<RemoveProject>)
}
