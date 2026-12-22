use meh_link::api::extensions::OfferedExtensions;
use meh_proto::extension::is_own;
use std::collections::BTreeSet;

pub struct Marks {
    is_in_the_title: bool,
    offered: Option<BTreeSet<String>>,
}

impl Marks {
    pub fn new<'a>(
        listed: impl IntoIterator<Item = (&'a str, bool)>,
        offered: Option<&OfferedExtensions>,
    ) -> Self {
        let offers = offered.map_or(&[][..], |known| &known.offers);
        let shipped = listed.into_iter().filter(|(id, _)| !is_own(id));
        let from_meh = shipped.map(|(_, is_experimental)| is_experimental);
        let from_meh = from_meh.chain(offers.iter().map(|offer| offer.experimental));
        let from_meh: Vec<_> = from_meh.collect();
        let ids = |known: &OfferedExtensions| {
            let ids = known.offers.iter().map(|offer| offer.extension.clone());
            ids.collect()
        };
        Self {
            is_in_the_title: !from_meh.is_empty() && !from_meh.contains(&false),
            offered: offered.map(ids),
        }
    }

    pub fn are_in_the_title(&self) -> bool {
        self.is_in_the_title
    }

    pub fn marks(&self, id: &str, is_experimental: bool) -> bool {
        let offered = self.offered.as_ref();
        let is_somebody_elses =
            || is_own(id) && offered.is_some_and(|offered| !offered.contains(id));
        is_experimental && (!self.is_in_the_title || is_somebody_elses())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::extensions::OfferedExtension;
    use std::prelude::v1::test;

    fn offering(experimental: bool) -> OfferedExtensions {
        let offer = OfferedExtension {
            extension: "own:browser".into(),
            experimental,
            ..OfferedExtension::default()
        };
        OfferedExtensions {
            offers: vec![offer],
            ..OfferedExtensions::default()
        }
    }

    #[test]
    fn the_title_says_it_for_all_of_mehs_own_and_not_for_somebody_elses() {
        let listed = [("files", true), ("own:browser", true), ("own:toy", true)];
        let all = Marks::new(listed, Some(&offering(true)));
        assert!(all.are_in_the_title());
        let marked = listed.map(|(id, is)| all.marks(id, is));
        assert_eq!(marked, [false, false, true]);
        assert!(!all.marks("own:done", false));

        let not_known_yet = Marks::new(listed, None);
        assert!(not_known_yet.are_in_the_title() && !not_known_yet.marks("own:browser", true));
    }

    #[test]
    fn once_one_of_mehs_own_is_done_each_of_the_others_says_it() {
        let listed = [("files", true), ("own:browser", false)];
        let some = Marks::new(listed, Some(&offering(false)));
        assert!(!some.are_in_the_title());
        assert_eq!(listed.map(|(id, is)| some.marks(id, is)), [true, false]);
        assert!(!Marks::new([], None).are_in_the_title());
    }
}
