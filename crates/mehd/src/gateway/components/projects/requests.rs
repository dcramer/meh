use super::{adding::add_project, starting::start_project};
use crate::gateway::shared::{
    api::{DeviceRelay, Routes},
    settings::set,
};
use meh_link::api::{
    for_worker::UseFolder,
    projects::{GetUnstarted, RemoveProject, UseProjectFolder},
};
use meh_proto::id::DeviceId;
use std::time::Duration;

const CLONES_WITHIN: Duration = Duration::from_secs(15 * 60);

pub fn routes() -> Routes {
    Routes::default()
        .on(add_project)
        .relay::<GetUnstarted, _>()
        .on(start_project)
        .relay::<UseProjectFolder, _>()
        .on(set::<RemoveProject>)
}

impl DeviceRelay for UseProjectFolder {
    type Command = UseFolder;

    const WAITS: Duration = CLONES_WITHIN;

    fn device(&self) -> DeviceId {
        self.device
    }

    fn command(&self) -> UseFolder {
        UseFolder {
            project: self.project,
            path: self.path.clone(),
            move_repo: self.move_repo,
        }
    }
}
