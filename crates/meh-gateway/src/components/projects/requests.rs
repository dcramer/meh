use super::{
    adding::add_project,
    icons::{discover_project_icon, set_project_icon},
    instructions::{get_guide, get_guide_file, get_guide_part},
    starting::start_project,
};
use crate::shared::{
    api::{DeviceRelay, Routes},
    settings::set,
};
use meh_link::api::{
    projects::{GetUnstarted, RemoveProject, UseProjectFolder},
    worker_commands::UseFolder,
};
use meh_proto::id::DeviceId;
use std::time::Duration;

const CLONES_WITHIN: Duration = Duration::from_secs(15 * 60);

pub fn routes() -> Routes {
    Routes::default()
        .on(add_project)
        .relay::<GetUnstarted, _>()
        .on(start_project)
        .on(get_guide)
        .on(get_guide_part)
        .on(get_guide_file)
        .relay::<UseProjectFolder, _>()
        .on(set_project_icon)
        .on(discover_project_icon)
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
