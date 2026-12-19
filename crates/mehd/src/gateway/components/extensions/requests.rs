use crate::gateway::shared::{api::Routes, settings::set};
use meh_link::api::extensions::KeepExtension;

pub fn routes() -> Routes {
    Routes::default().on(set::<KeepExtension>)
}
