use super::{
    checking, devices as its_devices, icons, news, notifications as its_notifications, offers,
    permissions, setting_up, signing_in, threads as its_threads, views,
};
use crate::gateway::{
    components::{
        agents, connectors, devices, exports, extensions, github, members, notifications, programs,
        projects, skills, threads, todos, updates, usage,
    },
    shared::{api::Routes, settings},
};

pub fn routes() -> Routes {
    Routes::default()
        .and(agents::routes())
        .and(checking::routes())
        .and(connectors::routes())
        .and(devices::routes())
        .and(its_devices::routes())
        .and(exports::routes())
        .and(extensions::routes())
        .and(github::routes())
        .and(icons::routes())
        .and(members::routes())
        .and(news::routes())
        .and(notifications::routes())
        .and(its_notifications::routes())
        .and(offers::routes())
        .and(permissions::routes())
        .and(programs::routes())
        .and(projects::routes())
        .and(setting_up::routes())
        .and(signing_in::routes())
        .and(settings::routes())
        .and(skills::routes())
        .and(threads::routes())
        .and(its_threads::routes())
        .and(updates::routes())
        .and(usage::routes())
        .and(todos::routes())
        .and(views::routes())
}
