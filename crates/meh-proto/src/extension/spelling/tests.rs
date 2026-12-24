use super::*;
use crate::extension::{Kept, Ours, Package, ours_in, scopes_in};
use serde_json::json;

mod older;

const SHIPPED: [(&str, &str); 23] = [
    (
        "android-emulator-v0.1.0",
        include_str!("tests/shipped/android-emulator-v0.1.0.json"),
    ),
    (
        "android-emulator-v0.1.1",
        include_str!("tests/shipped/android-emulator-v0.1.1.json"),
    ),
    (
        "antigravity-v0.1.1",
        include_str!("tests/shipped/antigravity-v0.1.1.json"),
    ),
    (
        "antigravity-v0.2.1-dev.1900",
        include_str!("tests/shipped/antigravity-v0.2.1-dev.1900.json"),
    ),
    (
        "blender-v0.1.1",
        include_str!("tests/shipped/blender-v0.1.1.json"),
    ),
    (
        "browser-v0.1.0",
        include_str!("tests/shipped/browser-v0.1.0.json"),
    ),
    (
        "browser-v0.1.1",
        include_str!("tests/shipped/browser-v0.1.1.json"),
    ),
    (
        "changes-v0.1.0",
        include_str!("tests/shipped/changes-v0.1.0.json"),
    ),
    (
        "claude-v0.1.1",
        include_str!("tests/shipped/claude-v0.1.1.json"),
    ),
    (
        "claude-v0.2.1-dev.1900",
        include_str!("tests/shipped/claude-v0.2.1-dev.1900.json"),
    ),
    (
        "codex-v0.1.1",
        include_str!("tests/shipped/codex-v0.1.1.json"),
    ),
    (
        "codex-v0.2.1-dev.1900",
        include_str!("tests/shipped/codex-v0.2.1-dev.1900.json"),
    ),
    (
        "files-v0.1.0",
        include_str!("tests/shipped/files-v0.1.0.json"),
    ),
    (
        "github-v0.1.0",
        include_str!("tests/shipped/github-v0.1.0.json"),
    ),
    (
        "graph-v0.1.0",
        include_str!("tests/shipped/graph-v0.1.0.json"),
    ),
    (
        "ios-simulator-v0.1.0",
        include_str!("tests/shipped/ios-simulator-v0.1.0.json"),
    ),
    (
        "ios-simulator-v0.1.1",
        include_str!("tests/shipped/ios-simulator-v0.1.1.json"),
    ),
    (
        "opencode-go-v0.2.0",
        include_str!("tests/shipped/opencode-go-v0.2.0.json"),
    ),
    (
        "openrouter-v0.1.1",
        include_str!("tests/shipped/openrouter-v0.1.1.json"),
    ),
    ("pi-v0.1.1", include_str!("tests/shipped/pi-v0.1.1.json")),
    (
        "pi-v0.2.1-dev.1900",
        include_str!("tests/shipped/pi-v0.2.1-dev.1900.json"),
    ),
    (
        "sentry-v0.1.0",
        include_str!("tests/shipped/sentry-v0.1.0.json"),
    ),
    (
        "vercel-v0.2.0",
        include_str!("tests/shipped/vercel-v0.2.0.json"),
    ),
];

const SEED: u64 = 535;
const TRIES: usize = 400;

fn manifest(ours: &Value) -> String {
    json!({"name": "acme", "extensions": {"tools.meh": ours}}).to_string()
}

fn everything() -> Value {
    let get = json!({"linux-x64": {"url": "https://github.com/acme/agent/releases/download/v1.2.0/it.tar.gz",
        "sha256": "0".repeat(64), "file": "acme/acme"}});
    let place = json!({"url": "https://acme.dev/v1", "headers": {"x-acme-key": "${KEY}"}});
    json!({
        "api": ONE_SHAPE, "name": "Acme", "icon": "acme",
        "display": {"experimental": true, "agent": {"note": "New"}},
        "scopes": {"read": ["src"], "changes": true, "threads": true, "say": true},
        "panel": {"name": "Toys", "icon": "box", "opens": "file", "draws": ["graph"]},
        "page": {"name": "Issues", "icon": "bug", "of": "account"},
        "settings": {"writes": true, "exports": "sentry"},
        "server": {
            "platform": "mac", "check": true, "runs_on": "host",
            "requires": [{"program": "uv", "from": "https://docs.astral.sh/uv/"}],
            "screens": {"name": "Live", "icon": "monitor"},
        },
        "account": {
            "authorize": "https://acme.dev/a", "token": "https://acme.dev/t", "client": "1",
            "scopes": ["read"], "hosts": {"acme.dev": "Bearer"},
            "who": {"url": "https://acme.dev/user", "pointer": "/login"},
            "commands": {"acme": {"version": "1.2.3", "get": get}},
        },
        "agent": {
            "speaks": ["messages"], "makers": ["acme"],
            "adapter": {"protocol": 2, "command": "node", "args": ["adapter.mjs"]},
            "program": {"version": "1.2.0", "get": get},
            "sign_in": {
                "at": {"name": "Acme", "hosts": ["acme.dev"]},
                "login_args": ["login"], "logout_args": ["logout"], "home_env": "ACME_HOME",
                "watched_files": ["auth.json"], "single_account": false,
                "sandbox_file": "auth.json",
            },
            "local": {"home": ".acme",
                "accounts": {"ACME_TOKEN": {"name": "Acme Cloud", "on_a_plan": false}}},
        },
        "provider": {
            "name": "Acme Cloud", "icon": "cloud", "apis": {"messages": {"url": "https://acme.dev"}},
            "models": place, "check": place,
            "credit": {"url": "https://acme.dev/left", "headers": {"x-acme-key": "${KEY}"},
                "left": "/left", "in": "usd"},
            "limits": {"url": "https://acme.dev/used", "headers": {"x-acme-key": "${KEY}"},
                "windows": {"week": "/week"}, "used": "/used", "resets": "/resets"},
            "add_credit": "https://acme.dev/credits", "session_header": "x-acme-session",
        },
    })
}

struct Dice(u64);

impl Dice {
    fn one_in(&mut self, sides: u64) -> bool {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.is_multiple_of(sides)
    }

    fn leaves_some_out(&mut self, its: &mut Value) {
        if let Some(fields) = its.as_object_mut() {
            fields.retain(|name, _| name == "api" || !self.one_in(4));
            fields
                .values_mut()
                .for_each(|its| self.leaves_some_out(its));
        }
    }
}

fn without_empty_parts(mut ours: Value) -> Value {
    for part in ["/agent/adapter", "/agent/program", "/server"] {
        let (above, name) = part.rsplit_once('/').unwrap();
        if ours.pointer(part) == Some(&json!({})) {
            let above = ours.pointer_mut(above).and_then(Value::as_object_mut);
            above.unwrap().remove(name);
        }
    }
    ours
}

fn read(text: &str) -> Spelled {
    Manifest::read(text).unwrap().said
}

fn written_for(text: &str, api: u32) -> String {
    Manifest::read(text).unwrap().written_for(api).unwrap()
}

#[test]
fn each_part_goes_to_the_old_spelling_and_back_without_loss() {
    let mut dice = Dice(SEED);
    let mut all = vec![everything()];
    all.extend((0..TRIES).map(|_| {
        let mut ours = everything();
        dice.leaves_some_out(&mut ours);
        without_empty_parts(ours)
    }));
    for ours in all {
        let old = written_for(&manifest(&ours), ONE_SHAPE - 1);
        let mut again = read(&old);
        assert_eq!(again.mistake, None, "{old}");
        again.ours["api"] = json!(ONE_SHAPE);
        assert_eq!(again.ours, ours, "{old}");
    }
}

#[test]
fn the_example_has_everything_that_moved() {
    let old = written_for(&manifest(&everything()), ONE_SHAPE - 1);
    let old: Value = serde_json::from_str(&old).unwrap();
    let said = |fields: &Value, name: &str| fields.get(name).is_some();
    for moved in &MOVED {
        let within = match moved.within {
            "agent/sign_in" => "/agent/signs_in".to_owned(),
            "agent/local" => "/agent/keeps".to_owned(),
            "" => String::new(),
            within => format!("/{}", within.replace('*', "messages")),
        };
        let its = old["extensions"][OURS].pointer(&within).unwrap();
        let in_the_example = everything().pointer(&within).cloned();
        let is_left_out = within.ends_with("/messages") && moved.old == "sends";
        assert!(said(its, moved.old) || is_left_out, "{}", moved.old);
        let is_there_still = moved.is_the_same() || !said(its, moved.new);
        assert!(is_there_still, "{} in {in_the_example:?}", moved.new);
    }
    assert_eq!(old["extensions"][OLD_DISPLAY], everything()["display"]);
}

#[test]
fn every_manifest_that_was_shipped_still_means_the_same() {
    for (name, text) in SHIPPED {
        let shipped: Value = serde_json::from_str(text).unwrap();
        let ours = ours_in(text).unwrap_or_else(|why| panic!("{name}: {why}"));
        assert_eq!(ours.is_all_known(), Ok(()), "{name}");
        assert!(ours.is_in_the_old_shape(), "{name}");
        for api in ours.api..=API {
            let written = written_for(text, api);
            let again = ours_in(&written).unwrap();
            assert_eq!(again.is_all_known(), Ok(()), "{name} for {api}");
            assert_eq!(
                Ours {
                    api: ours.api,
                    ..again
                },
                ours,
                "{name} for {api}"
            );
        }
        let written = written_for(text, ours.api);
        let mut written: Value = serde_json::from_str(&written).unwrap();
        for (_, its) in written["extensions"].as_object().unwrap() {
            assert!(its.is_object(), "{name}");
        }
        for its in [&shipped, &written] {
            assert!(its["extensions"][OURS].is_object(), "{name}");
        }
        if let Some(tags) = shipped["extensions"][OURS].get(GONE) {
            written["extensions"][OURS][GONE] = tags.clone();
        }
        assert_eq!(written, shipped, "{name}");
    }
}

#[test]
fn both_shapes_in_one_are_a_mistake_that_says_where_its_field_went() {
    let known = |ours: Value| Package::new(manifest(&ours), "").is_all_known();
    for (ours, says) in [
        (json!({"api": 11, "opens": "file"}), "opens is panel.opens"),
        (
            json!({"api": 11, "needs": "mac"}),
            "needs is server.platform",
        ),
        (json!({"api": 11, "checks": true}), "checks is server.check"),
        (
            json!({"api": 11, "agent": {"signs_in": {}}}),
            "agent.signs_in is agent.sign_in",
        ),
        (
            json!({"api": 11, "provider": {"models": {"at": "https://acme.dev"}}}),
            "provider.models.at is provider.models.url",
        ),
    ] {
        let why = known(ours).unwrap_err();
        assert!(why.contains(says) && why.contains(r#""api": 11"#), "{why}");
    }
    let mut display = json!({"extensions": {"tools.meh": {"api": 11}}});
    display["extensions"][OLD_DISPLAY] = json!({});
    let why = ours_in(&display.to_string()).unwrap_err();
    assert!(why.contains("display in tools.meh"), "{why}");
    for ours in [
        json!({"api": 10, "server": {"check": true}}),
        json!({"api": 10, "display": {}}),
        json!({"api": 10, "panel": {"opens": "file"}}),
        json!({"api": 10, "settings": {}}),
        json!({"api": 10, "agent": {"sign_in": {}}}),
    ] {
        let why = known(ours.clone()).unwrap_err();
        assert!(why.contains(r#"need "api": 11"#), "{ours}: {why}");
    }
}

#[test]
fn an_older_one_can_say_may_and_tags() {
    let before = json!({"api": 1, "may": {"say": true}, "tags": ["ready"]});
    assert!(scopes_in(&manifest(&before)).unwrap().say);
    let package = Package::new(manifest(&before), "");
    assert_eq!(package.is_all_known(), Ok(()));
    let both = json!({"api": 10, "may": {"say": true}, "scopes": {"read": true}});
    let why = Package::new(manifest(&both), "").is_all_known();
    assert!(why.unwrap_err().contains("may and scopes"));
}

#[test]
fn an_older_meh_gets_the_old_spelling_and_a_mark_of_that() {
    let named = json!({"name": "Toy", "icon": "box"});
    let ours = json!({"api": ONE_SHAPE, "name": "Toy", "panel": named,
        "server": {"platform": "mac"}, "display": {"experimental": true}});
    let code = "export default extension({ panel: { render: () => null } });";
    let package = Package::new(manifest(&ours), code);
    let kept = Kept::without_files(&package).with_files_of(&package);
    let same = kept.as_known_to(ONE_SHAPE).unwrap();
    assert_eq!(
        (same.package(), &same.mark),
        (Some(package.clone()), &kept.mark)
    );

    for (api, says) in [(8, 2), (10, 10)] {
        let sent = kept.as_known_to(api).unwrap().package().unwrap();
        let old: Value = serde_json::from_str(&sent.manifest).unwrap();
        let is = json!({"api": says, "name": "Toy", "panel": named, "needs": "mac"});
        assert_eq!(old["extensions"][OURS], is);
        assert_eq!(
            old["extensions"][OLD_DISPLAY],
            json!({"experimental": true})
        );
        assert!(sent.code.ends_with(code) && sent.code.len() > code.len());
        assert!(!sent.code.contains('\n'), "a mistake stays on its line");
        let its = kept.as_known_to(api).unwrap();
        assert_eq!(its.mark, sent.mark());
        assert_ne!(its.mark, kept.mark);
        assert!(its.is_known_to(api) && !kept.is_known_to(api));
    }
    let before = kept.as_known_to(1);
    assert_eq!(before, None, "it has a name of its own");
}

#[test]
fn what_says_nothing_isnt_there_for_an_older_meh() {
    let place = json!({"url": "https://acme.dev/v1"});
    let ours = json!({
        "api": ONE_SHAPE, "name": null, "panel": {"name": "Toy", "icon": "box", "opens": null},
        "settings": {"exports": null},
        "server": {"check": true, "runs_on": null, "requires": [], "platform": null},
        "provider": {"apis": {"messages": place}, "models": place, "check": place,
            "limits": null, "session_header": null, "name": null},
        "agent": {"speaks": []},
    });
    let old: Value = serde_json::from_str(&written_for(&manifest(&ours), 7)).unwrap();
    let place = json!({"at": "https://acme.dev/v1"});
    let is = json!({
        "api": 7, "panel": {"name": "Toy", "icon": "box"}, "settings": true, "checks": true,
        "provider": {"apis": {"messages": place}, "models": place, "check": place},
        "agent": {"speaks": []},
    });
    assert_eq!(old["extensions"][OURS], is);
}

#[test]
fn a_line_is_put_in_front_of_the_code_once() {
    let once = as_an_older_engine_loads_it("1");
    assert_eq!(as_an_older_engine_loads_it(&once), once);
}

#[test]
fn a_saved_account_keeps_who_you_are_in_either_spelling() {
    let saved = |who: Value| json!({"client": "1", "who": who});
    let now = saved(json!({"url": "https://acme.dev/user", "pointer": "/login"}));
    let before = saved(json!({"url": "https://acme.dev/user", "at": "/login"}));
    assert_eq!(account_once_saved(before), now);
    assert_eq!(account_once_saved(now.clone()), now);
    let nobody = json!({"client": "1"});
    assert_eq!(account_once_saved(nobody.clone()), nobody);
}
