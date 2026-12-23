use meh_link::api::OnScreen;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Observe,
    Annotate,
    Interact,
}

impl Mode {
    pub fn all_of(its: &OnScreen) -> Vec<Self> {
        let annotates = its.points || its.looks;
        let modes = [
            (true, Self::Observe),
            (annotates, Self::Annotate),
            (!its.looks, Self::Interact),
        ];
        let has = modes.into_iter().filter(|(has, _)| *has);
        has.map(|(_, mode)| mode).collect()
    }
}
