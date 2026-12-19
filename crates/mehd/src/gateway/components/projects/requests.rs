use super::{
    adding::add_project,
    keys::{remove_project_key, set_project_key},
    starting::start_project,
};
use crate::gateway::shared::{api::Routes, settings::set};
use meh_link::api::projects::{GetUnstarted, RemoveProject, RemoveProjectServer};

pub fn routes() -> Routes {
    Routes::default()
        .on(add_project)
        .relay::<GetUnstarted, _>()
        .on(start_project)
        .on(set_project_key)
        .on(remove_project_key)
        .on(set::<RemoveProject>)
        .on(set::<RemoveProjectServer>)
}
