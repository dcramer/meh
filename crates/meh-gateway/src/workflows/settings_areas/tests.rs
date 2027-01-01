use super::*;
use crate::workflows::permissions::{CHANGES, tests::changes};
use meh_link::api::settings::Change;
use std::collections::BTreeSet;

#[derive(Debug, PartialEq)]
enum Needs {
    Direct,
    AYes,
    ThePerson,
    Nothing,
}

fn needs(change: &Change) -> Needs {
    match change {
        Change::Word { .. } | Change::HeardAs { .. } => Needs::Direct,
        Change::Name { .. }
        | Change::SetUpWorktrees { .. }
        | Change::ProjectChoice { .. }
        | Change::ChatChoice { .. }
        | Change::RemoveExtension { .. }
        | Change::TurnExtension { .. }
        | Change::RunExtensionOn { .. }
        | Change::WantAgent { .. }
        | Change::AddSkills { .. }
        | Change::RemoveSkills { .. }
        | Change::AutomaticUpdates { .. }
        | Change::ProjectIcon { .. }
        | Change::ProjectGlyph { .. }
        | Change::UseInProject { on: false, .. } => Needs::AYes,
        Change::Group { .. }
        | Change::UseIn { .. }
        | Change::UseInProject { on: true, .. }
        | Change::DeviceTag { .. }
        | Change::DeviceThreads { .. }
        | Change::DeviceTurns { .. }
        | Change::Telemetry { .. }
        | Change::PushRelay { .. }
        | Change::Advanced { .. }
        | Change::Habitat { .. }
        | Change::ProjectHabitat { .. }
        | Change::DeviceHabitat { .. }
        | Change::KeyAgent { .. }
        | Change::KeyModels { .. }
        | Change::ConfirmSkills { .. } => Needs::ThePerson,
        Change::FromAnOlderApp {} => Needs::Nothing,
    }
}

#[test]
fn what_gives_rights_is_never_a_change_for_agents() {
    assert_eq!(needs(&Change::PushRelay { on: true }), Needs::ThePerson);
    assert_eq!(needs(&Change::AutomaticUpdates { on: true }), Needs::AYes);
    assert_eq!(
        needs(&Change::Word {
            word: "Cramer".into(),
            on: true
        }),
        Needs::Direct
    );
    assert_eq!(needs(&Change::FromAnOlderApp {}), Needs::Nothing);
}

#[test]
fn every_change_is_listed_in_one_area() {
    let mut listed: Vec<_> = AREAS.iter().flat_map(|its| its.changes).copied().collect();
    let only_in_tests: Vec<_> = changes().iter().map(|its| its.name).collect();
    let all = CHANGES.iter().map(|its| its.name);
    let mut all: Vec<_> = all.filter(|name| !only_in_tests.contains(name)).collect();
    listed.sort_unstable();
    all.sort_unstable();
    assert_eq!(listed, all);
}

#[test]
fn somebody_sorted_every_request() {
    let sorted = include_str!("sorted.txt").lines();
    let sorted: Vec<_> = sorted.filter_map(|line| line.strip_prefix("  ")).collect();
    let once: BTreeSet<_> = sorted.iter().copied().collect();
    assert_eq!(once.len(), sorted.len(), "a request is in the list twice");
    let all = include_str!("../requests.txt").lines();
    let all: BTreeSet<_> = all
        .filter_map(|line| line.split_whitespace().nth(3))
        .collect();
    assert_eq!(once, all, "sort it in sorted.txt: may an agent ask for it?");
}

#[test]
fn a_repositorys_name_doesnt_say_what_its_about() {
    let named = |about: &str| -> Vec<_> {
        let all = AREAS.iter().filter(|its| its.is_named_in(about));
        all.map(|its| its.name).collect()
    };
    assert_eq!(named("the skill from acme/extension-tools"), ["skills"]);
    assert_eq!(
        named("an extension, github.com/acme/skills"),
        ["extensions"]
    );
    assert_eq!(named("extensions and skills"), ["extensions", "skills"]);
}
