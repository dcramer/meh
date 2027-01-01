pub(crate) mod actions;
mod artifact_host;
pub mod context;
mod host;
mod html_page;
pub(crate) mod render;
mod resources;
mod settings_host;
#[cfg(test)]
mod tests;
mod thread_activity;
mod trials;
pub(crate) mod unread;
mod watch;

use crate::{components::views::note_opened, shared::api::Routes};
pub use trials::{reads_panel, tries_extension};
pub use unread::plan as plan_glances;

pub fn routes() -> Routes {
    Routes::default()
        .while_wanted(render::get_panels)
        .while_wanted(render::look_at_panel)
        .while_wanted(render::look_at_page)
        .while_wanted(render::look_at_settings)
        .while_wanted(render::get_artifact_glances)
        .while_wanted(render::look_at_artifact)
        .while_wanted(html_page::read_thread_details)
        .on(note_opened)
        .on(actions::click_in_panel)
        .on(actions::click_in_settings)
        .on(actions::click_in_artifact)
        .while_wanted(watch::wait_for_views)
        .on(trials::keep_tried)
}
