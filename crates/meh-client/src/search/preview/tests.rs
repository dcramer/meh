use super::*;
use crate::{
    search::tests::{found, hit},
    sidebar::tests::Bench,
};
use meh_link::search::{By, Results};
use meh_proto::event::Archived;

const HOUR: u64 = 60 * 60_000;
const NOW: u64 = 1_797_300_000_000;

fn names(preview: &Preview) -> Vec<&str> {
    preview.near.iter().map(|its| its.name.as_str()).collect()
}

#[test]
fn a_thread_shows_its_dates_and_every_line_that_was_found() {
    let mut bench = Bench::new();
    let thread = bench.thread("Fix the token", |s| {
        s.last_active_ms = NOW - 2 * HOUR;
        s.said = Some("It works.".into());
        (s.archived, s.archived_at_ms) = (Some(Archived::Merged), Some(NOW - HOUR));
    });
    let place = Place::Thread(thread);
    let mut its = hit(thread, By::You, "the token");
    its.more = vec![hit(thread, By::Ran, "rotate token").best];
    let shown = preview(&bench.index, place, &found(vec![its]), NOW);
    assert_eq!(shown.title, "Fix the token");
    let whens: Vec<_> = shown.facts.iter().map(|(name, _)| *name).collect();
    assert_eq!(whens, ["Project", "Started", "Last active", "Archived"]);
    assert_eq!(shown.facts[2].1, "2 hours ago");
    let by: Vec<_> = shown.said.iter().map(|its| its.by.as_str()).collect();
    assert_eq!(by, ["You", "Command"]);

    let shown = preview(&bench.index, place, &Looking::default(), NOW);
    assert_eq!(shown.said[0].line, "It works.", "what it said last");
}

#[test]
fn it_doesnt_show_another_line_while_its_still_looking() {
    let mut bench = Bench::new();
    let thread = bench.thread("Fix the token", |s| s.said = Some("It works.".into()));
    let mut looking = Looking::default();
    looking.start("token");
    let said = |looking: &Looking| {
        let shown = preview(&bench.index, Place::Thread(thread), looking, NOW);
        shown.said.len()
    };
    assert_eq!(said(&looking), 0);
    looking.take(Results::Done);
    assert_eq!(said(&looking), 1);
}

#[test]
fn a_device_and_a_project_show_what_runs_there() {
    let mut bench = Bench::new();
    let elsewhere = bench.another_project("web");
    bench.thread("Older", |s| s.last_active_ms = 1);
    bench.thread("Newer", |s| s.last_active_ms = 2);
    bench.thread("Over", |s| s.archived = Some(Archived::ByHand));
    let looking = Looking::default();
    let of = |place| preview(&bench.index, place, &looking, NOW);
    assert_eq!(
        names(&of(Place::Project(bench.project))),
        ["Newer", "Older"]
    );
    assert!(of(Place::Project(elsewhere)).near.is_empty());
    let device = of(Place::Device(bench.worker));
    assert_eq!(device.facts, [("State", "Online".to_owned())]);
    assert_eq!(names(&device), ["Newer", "Older"]);
}

#[test]
fn a_page_shows_what_it_lists_or_what_its_for() {
    let mut bench = Bench::new();
    bench.another_project("web");
    let looking = Looking::default();
    let of = |page| preview(&bench.index, Place::Settings(page), &looking, NOW);
    assert_eq!(names(&of(Page::Projects)), ["api-server", "web"]);
    for page in Page::ALL {
        let shown = of(page);
        assert_eq!(shown.title, format!("{} settings", page.name()));
        assert!(shown.near.is_empty() != shown.says.is_empty(), "{page:?}");
    }
}
