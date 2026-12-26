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

    pub fn scrolls(self, its: &OnScreen) -> bool {
        self == Self::Interact || its.scrolls
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_scrolls_in_every_mode_and_a_phone_only_while_you_interact() {
        let page = OnScreen {
            scrolls: true,
            ..OnScreen::default()
        };
        let phone = OnScreen::default();
        for mode in [Mode::Observe, Mode::Annotate] {
            assert!(mode.scrolls(&page));
            assert!(!mode.scrolls(&phone));
        }
        assert!(Mode::Interact.scrolls(&page) && Mode::Interact.scrolls(&phone));
    }
}
