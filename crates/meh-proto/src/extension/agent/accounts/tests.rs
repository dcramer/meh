use super::*;
use crate::{
    extension::{Kept, Package},
    profile::{Account, Harness, InASandbox},
};
use serde_json::{Value, json};

fn agent() -> Value {
    json!({
        "protocol": 2, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"],
        "version": "1.2.0",
        "get": {"linux-x64": {"url": "https://acme.dev/it.tar.gz", "sha256": "0".repeat(64),
            "file": "acme/acme"}},
        "signs_in": {
            "at": {"name": "Acme", "hosts": ["acme.dev"],
                "code": {"paste_when_asked": "Paste the code"}, "refuses_with": ["Refused: "]},
            "with": ["login"], "out": ["logout"], "folder_in": "ACME_HOME",
            "leaves": ["auth.json"],
        },
        "keeps": {"usual": ".acme"},
        "as_it_is": {"ACME_TOKEN": {"name": "Acme Cloud", "on_a_plan": false}},
    })
}

fn package(api: u32, agent: &Value) -> Package {
    let its = json!({"api": api, "name": "Acme", "agent": agent});
    Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
}

fn with(at: &str, its: Value) -> Result<(), String> {
    let mut agent = agent();
    let (within, name) = at.rsplit_once('/').unwrap();
    let within = agent.pointer_mut(within).unwrap().as_object_mut().unwrap();
    match its {
        Value::Null => drop(within.remove(name)),
        its => drop(within.insert(name.to_owned(), its)),
    }
    package(10, &agent).is_all_known()
}

#[test]
fn it_says_who_signs_in_where_and_how_thats_billed() {
    let acme = package(9, &agent());
    assert_eq!(acme.is_all_known(), Ok(()));
    let kept = Kept::without_files(&acme).with_files_of(&acme);
    let its = kept.agent_with_an_adapter().unwrap();
    let ways = its.ways();
    let site = ways.site.clone().unwrap();
    assert_eq!((&*site.name, &*site.hosts[0]), ("Acme", "acme.dev"));
    let person = Account::Subscription {
        email: Some("dana@acme.dev".into()),
        plan: None,
        organization: None,
    };
    assert!(ways.takes(&person) && !ways.pays_per_use(&person));
    let cloud = Account::on_device("ACME_TOKEN");
    assert!(ways.takes(&cloud) && ways.pays_per_use(&cloud));
    assert_eq!(ways.name_of("ACME_TOKEN"), "Acme Cloud");
    assert!(!ways.takes(&Account::key("sk-1234")));
    let signs_in = its.signs_in.unwrap();
    assert_eq!(signs_in.with("/a"), ["login"]);
}

#[test]
fn an_older_meh_doesnt_get_one_that_signs_in_or_speaks_a_newer_protocol() {
    assert_eq!(package(8, &agent()).is_all_known().unwrap_err(), {
        let what = "an agent that signs in, or speaks protocol 2,";
        format!(r#"plugin.json: {what} need "api": 9"#)
    });
    let mut only_newer = agent();
    let its = only_newer.as_object_mut().unwrap();
    for field in ["signs_in", "keeps", "as_it_is"] {
        its.remove(field);
    }
    its.insert("speaks".to_owned(), json!(["messages"]));
    for agent in [agent(), only_newer] {
        let acme = package(9, &agent);
        assert_eq!(acme.is_all_known(), Ok(()));
        let kept = Kept::without_files(&acme).with_files_of(&acme);
        assert_eq!(kept.as_known_to(8), None);
        assert!(kept.as_known_to(9).is_some());
    }
}

#[test]
fn an_older_meh_isnt_sent_a_field_it_doesnt_know_in_any_spelling() {
    let mut keys_only = agent();
    let its = keys_only.as_object_mut().unwrap();
    for field in ["signs_in", "keeps", "as_it_is"] {
        its.remove(field);
    }
    its.insert("protocol".to_owned(), json!(1));
    its.insert("speaks".to_owned(), json!(["messages"]));
    let to_an_older_one = |agent: &Value| {
        let its = package(9, agent);
        Kept::without_files(&its).with_files_of(&its).as_known_to(8)
    };
    assert!(to_an_older_one(&keys_only).is_some());
    for (field, empty) in [
        ("signs_in", Value::Null),
        ("keeps", Value::Null),
        ("as_it_is", json!({})),
    ] {
        let mut agent = keys_only.clone();
        agent[field] = empty;
        assert_eq!(to_an_older_one(&agent), None, "{field}");
    }
}

#[test]
fn a_sign_in_needs_the_protocol_that_says_whose_it_is() {
    let why = with("/protocol", json!(1)).unwrap_err();
    assert!(why.contains("protocol 2"), "{why}");
    assert!(with("/protocol", json!(3)).is_err());
    let mut ours = agent();
    ours["in_meh"] = json!("claude");
    assert!(package(9, &ours).is_all_known().is_err());
}

#[test]
fn a_folder_is_only_told_in_a_variable_of_its_own() {
    for theirs in [
        "HOME",
        "PATH",
        "NODE_OPTIONS",
        "LD_PRELOAD",
        "DYLD_X",
        "HTTPS_PROXY",
        "SSL_CERT_DIR",
        "XDG_CONFIG_HOME",
        "TMPDIR",
        "MEH_FOR",
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "LANG",
        "CARGO_HOME",
        "acme_home",
        "ACME-HOME",
        "1ACME",
        "",
    ] {
        assert!(
            with("/signs_in/folder_in", json!(theirs)).is_err(),
            "{theirs}"
        );
    }
}

#[test]
fn each_account_needs_a_folder_unless_theres_only_one() {
    assert!(with("/signs_in/folder_in", Value::Null).is_err());
    let mut agent = agent();
    let signs_in = agent["signs_in"].as_object_mut().unwrap();
    signs_in.remove("folder_in");
    signs_in["with"] = json!(["login", "--in=${FOLDER}"]);
    assert!(package(9, &agent).is_all_known().is_err(), "out has none");
    agent["signs_in"]["out"] = json!(["logout", "--in=${FOLDER}"]);
    assert_eq!(package(9, &agent).is_all_known(), Ok(()));
    let its = Kept::without_files(&package(9, &agent));
    let its = its.agent_with_an_adapter().unwrap().signs_in.unwrap();
    assert_eq!(its.with("/a b"), ["login", "--in=/a b"]);
    agent["signs_in"] = json!({"at": agent["signs_in"]["at"], "with": ["login"],
        "out": ["logout"], "one_a_device": true});
    assert_eq!(package(9, &agent).is_all_known(), Ok(()));
    agent["signs_in"]["leaves"] = json!(["auth.json"]);
    assert!(
        package(9, &agent).is_all_known().is_err(),
        "no folder of meh's"
    );
}

#[test]
fn it_cant_name_a_place_that_isnt_its_own() {
    for usual in [
        ".", "..", ".meh", ".claude", ".Claude", ".MEH", "acme", ".a/b", "/etc", "..acme",
        ".config", "",
    ] {
        assert!(with("/keeps/usual", json!(usual)).is_err(), "{usual}");
    }
    for leaves in ["../auth.json", "/auth.json", "a/../b", "", "a//b"] {
        assert!(
            with("/signs_in/leaves", json!([leaves])).is_err(),
            "{leaves}"
        );
    }
    for host in [
        "claude.ai",
        "platform.claude.com",
        "auth.openai.com",
        "openai.com",
        "chatgpt.com",
        "localhost",
        "https://acme.dev",
        "acme.dev/login",
        "",
    ] {
        let hosts = with("/signs_in/at/hosts", json!([host]));
        assert!(hosts.is_err(), "{host}");
    }
    let google = with(
        "/signs_in/at/hosts",
        json!(["accounts.google.com", "notclaude.ai"]),
    );
    assert_eq!(google, Ok(()));
}

#[test]
fn what_it_leaves_out_is_missed() {
    for (at, its) in [
        ("/signs_in/at", Value::Null),
        ("/signs_in/with", json!([])),
        ("/signs_in/with", json!(["${HOME}"])),
        ("/signs_in/out", Value::Null),
        ("/signs_in/at/name", json!("")),
        ("/signs_in/at/hosts", json!([])),
        ("/signs_in/at/code", json!("somewhere")),
        ("/signs_in/at/code", json!({"paste_when_asked": ""})),
        ("/signs_in/at/refuses_with", json!([" "])),
        ("/signs_in/also", json!(1)),
        ("/keeps", Value::Null),
        ("/as_it_is", Value::Null),
        ("/as_it_is", json!({})),
        (
            "/as_it_is/ACME_TOKEN",
            json!({"name": "", "on_a_plan": true}),
        ),
        ("/as_it_is/ACME_TOKEN", json!({"name": "Acme"})),
    ] {
        assert!(with(at, its.clone()).is_err(), "{at}: {its}");
    }
}

#[test]
fn no_site_of_ours_can_be_given_as_someone_elses() {
    let ours = Harness::IN_MEH.into_iter().filter_map(Ways::as_built);
    for host in ours.flat_map(|its| its.site.unwrap().hosts) {
        let is_everyones = host == "accounts.google.com";
        assert_ne!(is_one_of_ours(&host), is_everyones, "{host}");
    }
}

#[test]
fn a_plan_works_in_a_sandbox_if_its_sign_in_is_one_file() {
    let person = Account::Subscription {
        email: Some("dana@acme.dev".into()),
        plan: None,
        organization: None,
    };
    let in_a_sandbox = |package: &Package| {
        let kept = Kept::without_files(package).with_files_of(package);
        let ways = kept.agent_with_an_adapter().unwrap().ways();
        ways.in_a_sandbox(&person)
    };
    let without = package(9, &agent());
    assert_eq!(in_a_sandbox(&without), InASandbox::CantRun);
    let mut its = agent();
    its["signs_in"]["for_sandboxes"] = json!("auth.json");
    let acme = package(10, &its);
    assert_eq!(acme.is_all_known(), Ok(()));
    assert_eq!(in_a_sandbox(&acme), InASandbox::SignsInApart);
    let refused = package(9, &its).is_all_known().unwrap_err();
    assert!(refused.contains(r#""api": 10"#), "{refused}");
    let kept = Kept::without_files(&acme).with_files_of(&acme);
    assert_eq!(kept.as_known_to(9), None);

    for odd in ["", ".", "..", "a/auth.json", "/auth.json", "../auth.json"] {
        assert!(
            with("/signs_in/for_sandboxes", json!(odd)).is_err(),
            "{odd}"
        );
    }
    its["signs_in"]["one_a_device"] = json!(true);
    assert!(package(10, &its).is_all_known().is_err());
}
