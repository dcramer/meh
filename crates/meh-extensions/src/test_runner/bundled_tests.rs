use super::*;
use crate::{api, test_runner::report::checks};
use meh_proto::extension::{CODE, TEST};
use serde_json::json;
use std::{fs, path::Path, time::Duration};

fn here(path: &str) -> impl Fn(&str, &str) -> Option<String> {
    let all = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(path);
    move |name, file| fs::read_to_string(all.join(name).join(file)).ok()
}

pub fn passes(name: &str, package: &Package, test: &str) {
    let only_by_its_work = Budget::new(ALL_WORK, Duration::from_hours(1));
    let all = TestRunner::within(only_by_its_work, package, Some(test))
        .and_then(|runner| runner.unread.clone().map_or_else(|| runner.tests(), Err));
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
    let all = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("examples");
    let its = here("examples");
    let names = fs::read_dir(&all).unwrap();
    let names = names.map(|its| its.unwrap().file_name().into_string().unwrap());
    let names: Vec<_> = names.filter(|name| its(name, TEST).is_some()).collect();
    assert!(!names.is_empty(), "no example has tests");
    for name in &names {
        passes(
            name,
            &api::package(&all.join(name)),
            &its(name, TEST).unwrap(),
        );
    }
}

#[test]
fn what_a_new_one_starts_from_passes_its_own_tests() {
    let its = here("starter");
    let manifest = here("api/16/examples")("starter", "plugin.json").unwrap();
    let package = Package::new(manifest, its(".", CODE).unwrap());
    passes("starter", &package, &its(".", TEST).unwrap());
}

#[test]
fn sample_pages_are_current() {
    const AT_MS: u64 = 1_700_000_000_000;
    let example = |name: &str| {
        let its = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("examples")
            .join(name);
        (
            api::package(&its),
            fs::read_to_string(its.join(TEST)).unwrap(),
        )
    };
    let graph = here("../../extensions")("graph", TEST).unwrap();
    let all = [
        ("graph", (meh_bundle::package("graph"), graph)),
        ("progress", example("progress")),
        ("hours", example("hours")),
    ];
    let all = all.map(|(name, (package, test))| {
        let its = checks(&package, Ok(Some(test)));
        assert!(
            its.report.iter().all(|its| its.is_fine),
            "{name}: {:?}",
            its.report
        );
        let files = its
            .pages
            .first()
            .map(|its| (its.html.clone(), its.code.clone()));
        let (html, code) = files.unwrap_or_else(|| panic!("{name} draws no page"));
        let pages = its.pages.into_iter().map(|its| {
            let its = its.ending_at(AT_MS);
            json!({"place": its.place, "data": its.data, "threads": its.threads, "details": its.details})
        });
        let pages = pages.collect::<Vec<_>>();
        json!({"name": name, "html": html, "code": code, "pages": pages})
    });
    let file = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("pages.json");
    let mut all = json!(all);
    all.sort_all_objects();
    let text = format!("{all:#}\n");
    if std::env::var_os("MEH_WRITE_TYPES").is_some() {
        fs::write(&file, &text).unwrap();
    }
    let is_same = fs::read_to_string(&file).unwrap_or_default() == text;
    assert!(is_same, "{file:?} is old: run mise types");
}
