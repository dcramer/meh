use meh_proto::extension::is_own;
use std::collections::BTreeSet;

pub struct Marks {
    is_in_the_title: bool,
    offered: BTreeSet<String>,
}

impl Marks {
    pub fn new<'a>(
        listed: impl IntoIterator<Item = (&'a str, bool)>,
        offered: impl IntoIterator<Item = (&'a str, bool)>,
    ) -> Self {
        let offered: Vec<_> = offered.into_iter().collect();
        let shipped = listed.into_iter().filter(|(id, _)| !is_own(id));
        let from_meh = shipped.chain(offered.iter().copied());
        let from_meh: Vec<_> = from_meh
            .map(|(_, is_experimental)| is_experimental)
            .collect();
        Self {
            is_in_the_title: !from_meh.is_empty() && !from_meh.contains(&false),
            offered: offered.iter().map(|(id, _)| (*id).to_owned()).collect(),
        }
    }

    pub fn are_in_the_title(&self) -> bool {
        self.is_in_the_title
    }

    pub fn marks(&self, id: &str, is_experimental: bool) -> bool {
        let is_somebody_elses = is_own(id) && !self.offered.contains(id);
        is_experimental && (!self.is_in_the_title || is_somebody_elses)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_says_it_for_all_of_mehs_own_and_not_for_somebody_elses() {
        let listed = [("files", true), ("own:browser", true), ("own:toy", true)];
        let all = Marks::new(listed, [("own:browser", true)]);
        assert!(all.are_in_the_title());
        let marked = listed.map(|(id, is)| all.marks(id, is));
        assert_eq!(marked, [false, false, true]);
        assert!(!all.marks("own:done", false));
    }

    #[test]
    fn once_one_of_mehs_own_is_done_each_of_the_others_says_it() {
        let listed = [("files", true), ("own:browser", false)];
        let some = Marks::new(listed, [("own:browser", false)]);
        assert!(!some.are_in_the_title());
        assert_eq!(listed.map(|(id, is)| some.marks(id, is)), [true, false]);
        assert!(!Marks::new([], []).are_in_the_title());
    }
}
