use crate::gateway::shared::{api::Routes, settings::set};
use meh_link::api::projects::{RemoveProject, RemoveProjectServer, SetProjectServer};

pub fn routes() -> Routes {
    Routes::default()
        .on(set::<RemoveProject>)
        .on(set::<SetProjectServer>)
        .on(set::<RemoveProjectServer>)
}
