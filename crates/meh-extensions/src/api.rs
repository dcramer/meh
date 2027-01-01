use crate::{
    Drawn, Extension,
    test_runner::{
        bundled_tests::passes,
        mock_host::{Effects, MockFixture, MockHost},
    },
};
use meh_proto::extension::{API, Package, PageId, SERVERS, TEST, package_of};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const DRAWS: &str = "draws.json";

#[derive(Deserialize, Serialize)]
struct Once {
    call: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<PageId>,
    given: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    at: Value,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    about: Value,
    #[serde(default)]
    gives: Value,
}

pub fn frozen() -> PathBuf {
    Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("api")
}

pub fn within(folder: &Path) -> Vec<PathBuf> {
    let all = fs::read_dir(folder).unwrap();
    let mut all: Vec<_> = all.map(|its| its.unwrap().path()).collect();
    all.sort();
    all
}

pub fn examples(number: &Path) -> Vec<PathBuf> {
    let all = number.join("examples");
    if all.is_dir() { within(&all) } else { vec![] }
}

pub fn package(folder: &Path) -> Package {
    let mut texts = BTreeMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(within_it) = folders.pop() {
        for path in within(&within_it) {
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(folder).unwrap().to_str().unwrap();
            let text = fs::read_to_string(&path).unwrap();
            texts.insert(name.to_owned(), text.into());
        }
    }
    package_of(texts).unwrap()
}

#[test]
fn a_program_brings_its_whole_folder_since_18() {
    let its = package(&frozen().join("18/examples/whole-folder"));
    let files: Vec<_> = its.files.keys().map(String::as_str).collect();
    assert_eq!(files, ["lib/words.mjs", SERVERS, "server.mjs"]);
    let before = its.manifest.replace("\"api\": 18", "\"api\": 17");
    let before = Package {
        manifest: before.into(),
        ..its
    };
    let why = before.can_be_yours().unwrap_err();
    assert!(why.contains("\"api\": 18"), "{why}");
}

fn as_drawn(its: Result<Drawn, String>) -> Value {
    match its {
        Ok(Drawn { view, around }) => {
            let mut all = serde_json::to_value(view).unwrap();
            let around = serde_json::to_value(around).unwrap();
            let around = around.as_object().unwrap().clone();
            all.as_object_mut().unwrap().extend(around);
            all
        }
        Err(why) => why.into(),
    }
}

fn does(its: Result<(), String>, effects: Effects) -> Value {
    let effects = |()| serde_json::to_value(effects).unwrap();
    its.map_or_else(Value::from, effects)
}

async fn gives(it: &Extension, once: &Once) -> Value {
    let given: MockFixture = serde_json::from_value(once.given.clone()).unwrap();
    let host = MockHost::of(it, given, false);
    let asks = |ask| host.answer(ask);
    let (at, does_it) = (once.at.clone(), once.at.as_str().unwrap_or_default());
    let does_it = does_it.to_owned();
    let about = once.about.clone();
    match (&*once.call, host.given()) {
        ("glance", MockFixture::Thread(its)) => {
            let its = its.known_to(it).unwrap();
            let glance = it.glance(&its, asks).await;
            glance.map_or_else(Value::from, |its| serde_json::to_value(its).unwrap())
        }
        ("draws", MockFixture::Thread(its)) => {
            as_drawn(it.panel(&its.known_to(it).unwrap(), at, asks).await)
        }
        ("draws", MockFixture::Project(its)) => {
            as_drawn(it.page(&its.known(it), once.page, at, false, asks).await)
        }
        ("draws", MockFixture::Account(its)) => as_drawn(
            it.page_of_account(&its.known(it), once.page, at, false, asks)
                .await,
        ),
        ("draws", MockFixture::Artifact(its)) => {
            as_drawn(it.artifact(&its.known(it), at, asks).await)
        }
        ("settings", MockFixture::Account(its)) => {
            let at = Some(at).filter(|at| !at.is_null());
            let view = it.settings(&its.known(it), at, asks).await;
            as_drawn(view.map(|view| Drawn {
                view,
                around: Default::default(),
            }))
        }
        ("clicks", MockFixture::Thread(its)) => {
            let thread = its.known_to(it).unwrap();
            let ran = it.click(&thread, (does_it, about), asks).await;
            does(ran, host.effects())
        }
        ("clicks", MockFixture::Account(its)) => {
            let about = Some(about).filter(|about| !about.is_null());
            let its = its.known(it);
            let ran = it.click_in_settings(&its, does_it, about, asks).await;
            does(ran, host.effects())
        }
        (other, _) => panic!("{other}"),
    }
}

fn is_still_in(then: &Value, now: &Value) -> bool {
    match (then, now) {
        (Value::Object(then), Value::Object(now)) => then
            .iter()
            .all(|(name, its)| now.get(name).is_some_and(|now| is_still_in(its, now))),
        (Value::Array(then), Value::Array(now)) => {
            let mut both = then.iter().zip(now);
            then.len() == now.len() && both.all(|(then, now)| is_still_in(then, now))
        }
        _ => then == now,
    }
}

#[test]
fn what_a_drawing_no_longer_has_is_noticed_and_what_is_new_is_fine() {
    let then = json!({"view": "rows", "rows": [{"title": "a", "detail": "b"}]});
    let is_fine = |now: Value| is_still_in(&then, &now);
    assert!(is_fine(then.clone()));
    assert!(is_fine(
        json!({"view": "rows", "rows": [{"title": "a", "detail": "b", "color": "red"}], "up": 1})
    ));
    for now in [
        json!({"view": "rows", "rows": [{"title": "a"}]}),
        json!({"view": "rows", "rows": [{"title": "a", "detail": "c"}]}),
        json!({"view": "rows", "rows": []}),
        json!("it broke"),
    ] {
        assert!(!is_fine(now.clone()), "{now}");
    }
}

#[tokio::test]
async fn each_example_of_an_older_interface_still_draws_and_does_the_same() {
    let writes = std::env::var_os("MEH_KEEP_DRAWS").is_some();
    for example in within(&frozen()).iter().flat_map(|number| examples(number)) {
        let package = package(&example);
        package.can_be_yours().unwrap();
        let it = Extension::own(&package).unwrap();
        it.has_each_part().unwrap();
        let file = example.join(DRAWS);
        if !file.exists() {
            assert!(!it.is.has_any_drawn_part(), "{file:?} isn't there");
            continue;
        }
        let mut all: Vec<Once> = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        let is_new = writes && all.iter().all(|once| once.gives.is_null());
        for (at, once) in all.iter_mut().enumerate() {
            let now = gives(&it, once).await;
            if is_new {
                once.gives = now;
                continue;
            }
            let is_same = is_still_in(&once.gives, &now);
            assert!(is_same, "{file:?}, {at}: {now:#}\nand not {:#}", once.gives);
        }
        if is_new {
            let all = serde_json::to_string_pretty(&all).unwrap();
            fs::write(&file, format!("{all}\n")).unwrap();
        }
    }
}

#[test]
fn each_example_of_an_older_interface_still_passes_its_own_tests() {
    let all: Vec<_> = within(&frozen())
        .iter()
        .flat_map(|number| examples(number))
        .collect();
    let tested = all.iter().filter_map(|its| {
        let test = fs::read_to_string(its.join(TEST)).ok()?;
        passes(&its.display().to_string(), &package(its), &test);
        Some(())
    });
    assert!(tested.count() > 0, "no example has tests");
}

#[test]
fn what_an_extension_can_use_now_is_kept_for_later() {
    let its = frozen().join(API.to_string());
    assert!(
        its.is_dir(),
        "run mise keep-api, and add examples of what's new to {its:?}. \
         MEH_KEEP_DRAWS=1 mise test each_example_of_an_older writes what they draw"
    );
}
