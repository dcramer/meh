use super::{
    automations, devices as its_devices, icons, index_stream,
    living_artifacts as its_living_artifacts, notifications as its_notifications, permissions,
    project_discovery, setting_up, signing_in, spaces, threads as its_threads, update_checks,
    views,
};
use crate::{
    components::{
        agents, connectors, devices, exports, extensions, github, living_artifacts, members,
        notifications, programs, projects, skills, threads, todos, updates, usage,
    },
    shared::{api::Routes, settings},
};

pub fn routes() -> Routes {
    Routes::default()
        .and(agents::routes())
        .and(automations::routes())
        .and(update_checks::routes())
        .and(connectors::routes())
        .and(devices::routes())
        .and(its_devices::routes())
        .and(exports::routes())
        .and(extensions::routes())
        .and(github::routes())
        .and(icons::routes())
        .and(living_artifacts::routes())
        .and(its_living_artifacts::routes())
        .and(members::routes())
        .and(index_stream::routes())
        .and(notifications::routes())
        .and(its_notifications::routes())
        .and(project_discovery::routes())
        .and(permissions::routes())
        .and(programs::routes())
        .and(projects::routes())
        .and(setting_up::routes())
        .and(signing_in::routes())
        .and(settings::routes())
        .and(skills::routes())
        .and(spaces::routes())
        .and(threads::routes())
        .and(its_threads::routes())
        .and(updates::routes())
        .and(usage::routes())
        .and(todos::routes())
        .and(views::routes())
}
