use super::*;
use meh_proto::{
    content::{Block, Data, Looks},
    event::{Event, EventKind, ModelChoice},
    id::{DeviceId, ProfileId, ProjectId},
    thread::Summary,
};

const DOCS: &str = "https://acme.dev/docs";

fn listed() -> Listed {
    let kind = EventKind::Created {
        title: "Fix it".into(),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        parent: None,
        is_sandboxed: false,
    };
    let (seq, at_ms) = (1, 0);
    let summary = Summary::start(&Event { seq, at_ms, kind }).unwrap();
    Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary)
}

fn at(seq: u64) -> At {
    At { seq, index: 0 }
}

fn drawing(seq: u64, title: &str) -> Thing {
    let block = Block::Resource {
        uri: format!("meh://shown/{title}"),
        mime: "text/html".into(),
        data: Data::Text(String::new()),
        looks: Looks::default(),
        card: None,
    };
    Thing::shown(at(seq), 0, &block)
}

fn page(seq: u64, url: &str) -> Thing {
    let block = Block::ResourceLink {
        uri: url.into(),
        name: String::new(),
        mime: None,
        bytes: None,
    };
    Thing::shown(at(seq), 0, &block)
}

fn screen(id: &str) -> ScreenRef {
    ScreenRef {
        by: "browser".into(),
        id: id.into(),
    }
}

impl Listed {
    fn shows(self, newest: &[Thing]) -> Self {
        let there = There {
            newest: newest.to_vec(),
            screens: self.there.screens.clone(),
            ..There::default()
        };
        self.with(there, false)
    }

    fn has_on_screen(self, all: &[&str]) -> Self {
        let there = There {
            screens: all.iter().map(|id| screen(id)).collect(),
            ..There::default()
        };
        self.with(there, false)
    }

    fn tries(&mut self, since: u64) {
        self.summary.seq = since;
        let folder = Some(format!("tried-{since}"));
        let kind = EventKind::Trying {
            folder,
            agreed: None,
        };
        let event = Event {
            seq: since + 1,
            at_ms: 0,
            kind,
        };
        self.summary.apply(&event).unwrap();
    }

    fn new_things(&self) -> Vec<u64> {
        let new = self.whats_new.as_ref().unwrap();
        new.things().iter().map(|its| its.at.seq).collect()
    }

    fn new_screens(&self) -> Vec<&str> {
        let new = self.whats_new.as_ref().unwrap();
        new.screens().iter().map(|its| its.id.as_str()).collect()
    }
}

#[test]
fn a_drawing_is_new_until_its_opened_and_again_once_its_redrawn() {
    let first = [drawing(5, "Logo"), drawing(3, "Icon")];
    let mut listed = listed().shows(&first);
    assert_eq!(listed.new_things(), [3, 5]);
    assert!(listed.there.newest.is_empty(), "nobody else needs it");
    listed.sees(&InPanel::Thing(at(5)));
    let mut listed = listed.shows(&first);
    assert_eq!(listed.new_things(), [3]);
    listed = listed.shows(&[drawing(7, "Logo"), drawing(3, "Icon")]);
    assert_eq!(listed.new_things(), [3, 7]);
    listed = listed.shows(&[drawing(9, "Logo"), drawing(3, "Icon")]);
    assert_eq!(
        listed.new_things(),
        [3, 9],
        "it takes the place of the last"
    );
}

#[test]
fn an_older_report_brings_nothing_back() {
    let mut listed = listed().shows(&[drawing(5, "Logo"), drawing(3, "Icon")]);
    for seq in [3, 5] {
        listed.sees(&InPanel::Thing(at(seq)));
    }
    let listed = listed.shows(&[drawing(3, "Icon")]).shows(&[]);
    let listed = listed.shows(&[drawing(5, "Logo"), drawing(3, "Icon")]);
    assert_eq!(listed.new_things(), [0; 0]);
}

#[test]
fn whats_new_goes_once_more_came_than_was_reported() {
    let all = |from: u64| -> Vec<_> {
        let all = (from..from + NEWEST as u64).rev();
        all.map(|seq| drawing(seq, &format!("Drawing {seq}")))
            .collect()
    };
    let listed = listed().shows(&[drawing(2, "Logo")]).shows(&all(4));
    assert_eq!(listed.new_things(), [4, 5, 6, 7, 8], "it may be redrawn");
    let listed = listed.shows(&all(8));
    assert_eq!(listed.new_things(), [4, 5, 6, 7, 8, 9, 10, 11, 12]);
}

#[test]
fn another_device_has_its_own_screens_and_not_what_came_after_its_copy() {
    let mut listed = listed().has_on_screen(&["a"]);
    listed.sees(&InPanel::Screen(screen("a")));
    listed.tries(9);
    listed.sees(&listed.new_trial().unwrap());
    listed = Listed {
        there: There {
            screens: vec![screen("a")],
            newest: vec![drawing(5, "Icon"), drawing(3, "Logo")],
            ..There::default()
        },
        ..listed.shows(&[drawing(6, "Logo"), drawing(5, "Icon")])
    }
    .is_taken_over(5);
    assert_eq!(listed.new_things(), [5]);
    assert_eq!(listed.new_screens(), ["a"], "it's another one");
    listed.tries(6);
    assert!(listed.new_trial().is_some());
    listed = listed.shows(&[drawing(6, "Logo"), drawing(5, "Icon")]);
    assert_eq!(listed.new_things(), [5, 6]);
}

#[test]
fn opening_a_page_opens_what_was_shown_of_it_before_but_not_since() {
    let same = "https://ACME.dev/docs";
    assert!(is_the_same_page(DOCS, same));
    let all = [
        page(9, "https://acme.dev/docs#end"),
        page(7, same),
        page(5, DOCS),
    ];
    let mut listed = listed().shows(&all);
    listed.sees(&InPanel::Thing(at(5)));
    assert_eq!(listed.new_things(), [7, 9]);
    let mut listed = listed.shows(&[page(11, DOCS)]);
    listed.sees(&InPanel::Thing(at(11)));
    assert_eq!(
        listed.new_things(),
        [9],
        "another place on it is another page"
    );
}

#[test]
fn a_screen_is_new_until_its_opened_or_closes_and_again_the_next_time() {
    let mut listed = listed().has_on_screen(&["a", "b"]);
    assert_eq!(listed.new_screens(), ["a", "b"]);
    listed.sees(&InPanel::Screen(screen("a")));
    let listed = listed.has_on_screen(&["a", "b"]);
    assert_eq!(listed.new_screens(), ["b"], "it was open all along");
    let listed = listed.has_on_screen(&[]);
    assert_eq!(listed.new_screens(), [""; 0]);
    let listed = listed.has_on_screen(&["a"]);
    assert_eq!(listed.new_screens(), ["a"]);
}

#[test]
fn a_mark_for_an_older_trial_leaves_the_newer_one() {
    let mut listed = listed();
    assert_eq!(listed.new_trial(), None);
    listed.tries(4);
    let first = listed.new_trial().unwrap();
    listed.tries(8);
    let second = listed.new_trial().unwrap();
    assert_ne!(first, second);
    listed.sees(&first);
    assert_eq!(listed.new_trial(), Some(second.clone()));
    listed.sees(&second);
    assert_eq!(listed.new_trial(), None);
    listed.sees(&first);
    assert_eq!(listed.new_trial(), None, "in any order");
}

#[test]
fn an_entry_from_before_has_nothing_new_and_an_older_gateways_never_does() {
    let mut older = serde_json::to_value(listed()).unwrap();
    older.as_object_mut().unwrap().remove("whats_new");
    let mut older: Listed = serde_json::from_value(older).unwrap();
    older.tries(4);
    let shown = [drawing(4, "Logo")];
    let mut its = older.clone().shows(&shown);
    its.sees(&InPanel::Thing(at(4)));
    assert_eq!((&its.whats_new, its.new_trial()), (&None, None));

    older.has_nothing_new_yet();
    assert_eq!(older.new_trial(), None);
    let mut listed = older.shows(&shown);
    assert_eq!(listed.new_things(), [0; 0]);
    listed = listed.shows(&[drawing(9, "Logo")]);
    listed.has_nothing_new_yet();
    assert_eq!(listed.new_things(), [9], "it's only the first time");
}

#[test]
fn only_so_much_is_new_and_the_oldest_goes_first() {
    let mut listed = listed();
    let last = MOST_NEW as u64 + 9;
    for seq in 1..=last {
        listed = listed.shows(&[drawing(seq, &format!("Drawing {seq}"))]);
    }
    let new = listed.new_things();
    assert_eq!((new.len(), new[0], new[MOST_NEW - 1]), (MOST_NEW, 10, last));
    let many: Vec<_> = (0..500).map(|id| id.to_string()).collect();
    let many: Vec<_> = many.iter().map(String::as_str).collect();
    let listed = listed.has_on_screen(&many);
    assert_eq!(listed.new_screens().len(), 100);
}
