use super::*;
use meh_proto::extension::{CODE, TEST};
use std::{fs, path::Path, time::Duration};

fn here(path: &str) -> impl Fn(&str, &str) -> Option<String> {
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    move |name, file| fs::read_to_string(all.join(name).join(file)).ok()
}

pub fn passes(name: &str, package: &Package, test: &str) {
    let only_by_its_work = Budget::new(ALL_WORK, Duration::from_hours(1));
    let all = Kit::within(only_by_its_work, package, Some(test))
        .and_then(|kit| kit.unread.clone().map_or_else(|| kit.tests(), Err));
    let all = all.unwrap_or_else(|why| panic!("{name}: {why}"));
    assert!(!all.is_empty(), "{name} has no test");
    let failed = all
        .into_iter()
        .filter_map(|ran| Some(format!("{name}, {}: {}", ran.name, ran.failed?)));
    let failed: Vec<_> = failed.collect();
    assert!(failed.is_empty(), "\n{}", failed.join("\n"));
}

fn passes_its_own(name: &str) {
    let test = here("../../extensions")(name, TEST);
    let test = test.unwrap_or_else(|| panic!("extensions/{name}/{TEST} is gone"));
    passes(name, &meh_bundle::package(name), &test);
}

#[test]
fn sentry_passes_its_own_tests() {
    passes_its_own("sentry");
}

#[test]
fn each_of_our_other_extensions_passes_its_own_tests() {
    let has_one = here("../../extensions");
    let draws = |name: &&str| !meh_bundle::package(name).code.is_empty();
    let all = meh_bundle::names().filter(draws);
    let mut tested = all.filter(|name| has_one(name, TEST).is_some()).peekable();
    assert!(tested.peek().is_some(), "none of ours has tests");
    tested
        .filter(|name| *name != "sentry")
        .for_each(passes_its_own);
}

#[test]
fn each_example_passes_its_own_tests() {
    let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let (its, all) = (here("examples"), fs::read_dir(all).unwrap());
    let all = all.map(|its| its.unwrap().file_name().into_string().unwrap());
    let all: Vec<_> = all.filter(|name| its(name, TEST).is_some()).collect();
    assert!(!all.is_empty(), "no example has tests");
    for name in &all {
        let its = |file| its(name, file).unwrap();
        let package = Package::new(its("plugin.json"), its(CODE));
        passes(name, &package, &its(TEST));
    }
}

#[test]
fn what_a_new_one_starts_from_passes_its_own_tests() {
    let its = here("starter");
    let manifest = here("api/16/examples")("starter", "plugin.json").unwrap();
    let package = Package::new(manifest, its(".", CODE).unwrap());
    passes("starter", &package, &its(".", TEST).unwrap());
}
