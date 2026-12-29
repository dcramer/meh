use meh_proto::extension::is_own;
use std::collections::BTreeSet;

pub struct ExperimentalBadges {
    show_in_title: bool,
    offered: BTreeSet<String>,
}

impl ExperimentalBadges {
    pub fn new<'a>(
        installed: impl IntoIterator<Item = (&'a str, bool)>,
        offered: impl IntoIterator<Item = (&'a str, bool)>,
    ) -> Self {
        let offered: Vec<_> = offered.into_iter().collect();
        let shipped = installed.into_iter().filter(|(id, _)| !is_own(id));
        let from_meh = shipped.chain(offered.iter().copied());
        let from_meh: Vec<_> = from_meh
            .map(|(_, is_experimental)| is_experimental)
            .collect();
        Self {
            show_in_title: !from_meh.is_empty() && !from_meh.contains(&false),
            offered: offered.iter().map(|(id, _)| (*id).to_owned()).collect(),
        }
    }

    pub fn show_in_title(&self) -> bool {
        self.show_in_title
    }

    pub fn show_on_row(&self, id: &str, is_experimental: bool) -> bool {
        let is_third_party = is_own(id) && !self.offered.contains(id);
        is_experimental && (!self.show_in_title || is_third_party)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_badge_covers_all_meh_extensions_but_not_custom_ones() {
        let installed = [("files", true), ("own:browser", true), ("own:toy", true)];
        let badges = ExperimentalBadges::new(installed, [("own:browser", true)]);
        assert!(badges.show_in_title());
        let marked = installed.map(|(id, is)| badges.show_on_row(id, is));
        assert_eq!(marked, [false, false, true]);
        assert!(!badges.show_on_row("own:done", false));
    }

    #[test]
    fn per_row_badges_appear_once_any_meh_extension_is_stable() {
        let installed = [("files", true), ("own:browser", false)];
        let badges = ExperimentalBadges::new(installed, [("own:browser", false)]);
        assert!(!badges.show_in_title());
        assert_eq!(
            installed.map(|(id, is)| badges.show_on_row(id, is)),
            [true, false]
        );
        assert!(!ExperimentalBadges::new([], []).show_in_title());
    }
}
