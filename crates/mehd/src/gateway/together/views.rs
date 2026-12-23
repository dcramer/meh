mod given;
mod host;
mod looking;
#[cfg(test)]
mod tests;

use crate::gateway::shared::api::Routes;

pub fn routes() -> Routes {
    Routes::default()
        .on(looking::get_panels)
        .on(looking::look_at_panel)
        .on(looking::look_at_page)
        .on(looking::look_at_settings)
}
