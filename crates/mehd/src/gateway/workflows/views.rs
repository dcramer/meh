mod clicking;
mod given;
mod host;
mod html_page;
mod in_settings;
mod looking;
#[cfg(test)]
mod tests;
mod thread_activity;
mod trying;
pub(crate) mod unread;
mod waiting;

use crate::gateway::{components::views::note_opened, shared::api::Routes};
pub use trying::{reads_panel, tries_extension};
pub use unread::plan as plan_glances;

pub fn routes() -> Routes {
    Routes::default()
        .while_wanted(looking::get_panels)
        .while_wanted(looking::look_at_panel)
        .while_wanted(looking::look_at_page)
        .while_wanted(looking::look_at_settings)
        .while_wanted(html_page::read_thread_details)
        .on(note_opened)
        .on(clicking::click_in_panel)
        .on(clicking::click_in_settings)
        .while_wanted(waiting::wait_for_views)
        .on(trying::keep_tried)
}
