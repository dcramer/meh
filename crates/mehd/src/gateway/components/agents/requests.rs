use crate::gateway::shared::{api::Routes, settings::set};
use meh_link::api::profiles::RemoveProfile;

pub fn routes() -> Routes {
    Routes::default().on(set::<RemoveProfile>)
}
