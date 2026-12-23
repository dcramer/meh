mod clicking;
mod given;
mod host;
mod in_settings;
mod looking;
#[cfg(test)]
mod tests;
mod waiting;

use crate::gateway::shared::api::Routes;

pub fn routes() -> Routes {
    Routes::default()
        .on(looking::get_panels)
        .on(looking::look_at_panel)
        .on(looking::look_at_page)
        .on(looking::look_at_settings)
        .on(clicking::click_in_panel)
        .on(clicking::click_in_settings)
        .on(waiting::wait_for_views)
}
