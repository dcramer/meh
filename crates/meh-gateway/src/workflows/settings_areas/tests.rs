use super::*;
use crate::workflows::permissions::{CHANGES, tests::changes};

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
