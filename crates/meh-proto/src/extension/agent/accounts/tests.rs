use super::*;
use crate::{
    extension::{API, Kept, Package},
    profile::{Account, Harness, InASandbox},
};
use serde_json::{Value, json};

fn agent() -> Value {
    json!({
        "adapter": {"protocol": 2, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"]},
        "program": {"version": "1.2.0", "get": {"linux-x64": {
            "url": "https://github.com/acme/agent/releases/download/v1.2.0/it.tar.gz", "sha256": "0".repeat(64), "file": "acme/acme"}}},
        "sign_in": {
            "at": {"name": "Acme", "hosts": ["acme.dev"],
                "code": {"paste_when_asked": "Paste the code"}, "refuses_with": ["Refused: "]},
            "login_args": ["login"], "logout_args": ["logout"], "home_env": "ACME_HOME",
            "watched_files": ["auth.json"],
        },
        "local": {"home": ".acme",
            "accounts": {"ACME_TOKEN": {"name": "Acme Cloud", "on_a_plan": false}}},
    })
}

fn package(agent: &Value) -> Package {
    let its = json!({"api": API, "name": "Acme", "agent": agent});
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
    package(&agent).is_all_known()
}

#[test]
fn it_says_who_signs_in_where_and_how_thats_billed() {
    let acme = package(&agent());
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
    let signs_in = its.sign_in.unwrap();
    assert_eq!(signs_in.login("/a"), ["login"]);
}

#[test]
fn a_sign_in_needs_the_protocol_that_says_whose_it_is() {
    let why = with("/adapter/protocol", json!(1)).unwrap_err();
    assert!(why.contains("protocol 2"), "{why}");
    assert!(with("/adapter/protocol", json!(3)).is_err());
    let mut ours = agent();
    ours["in_meh"] = json!("claude");
    assert!(package(&ours).is_all_known().is_err());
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
            with("/sign_in/home_env", json!(theirs)).is_err(),
            "{theirs}"
        );
    }
}

#[test]
fn each_account_needs_a_folder_unless_theres_only_one() {
    assert!(with("/sign_in/home_env", Value::Null).is_err());
    let mut agent = agent();
    let signs_in = agent["sign_in"].as_object_mut().unwrap();
    signs_in.remove("home_env");
    signs_in["login_args"] = json!(["login", "--in=${FOLDER}"]);
    assert!(package(&agent).is_all_known().is_err(), "out has none");
    agent["sign_in"]["logout_args"] = json!(["logout", "--in=${FOLDER}"]);
    assert_eq!(package(&agent).is_all_known(), Ok(()));
    let its = Kept::without_files(&package(&agent));
    let its = its.agent_with_an_adapter().unwrap().sign_in.unwrap();
    assert_eq!(its.login("/a b"), ["login", "--in=/a b"]);
    agent["sign_in"] = json!({"at": agent["sign_in"]["at"], "login_args": ["login"],
        "logout_args": ["logout"], "single_account": true});
    assert_eq!(package(&agent).is_all_known(), Ok(()));
    agent["sign_in"]["watched_files"] = json!(["auth.json"]);
    assert!(
        package(&agent).is_all_known().is_err(),
        "no folder of meh's"
    );
}

#[test]
fn it_cant_name_a_place_that_isnt_its_own() {
    for usual in [
        ".", "..", ".meh", ".claude", ".Claude", ".MEH", "acme", ".a/b", "/etc", "..acme",
        ".config", "",
    ] {
        assert!(with("/local/home", json!(usual)).is_err(), "{usual}");
    }
    for leaves in ["../auth.json", "/auth.json", "a/../b", "", "a//b"] {
        assert!(
            with("/sign_in/watched_files", json!([leaves])).is_err(),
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
        let hosts = with("/sign_in/at/hosts", json!([host]));
        assert!(hosts.is_err(), "{host}");
    }
    let google = with(
        "/sign_in/at/hosts",
        json!(["accounts.google.com", "notclaude.ai"]),
    );
    assert_eq!(google, Ok(()));
}

#[test]
fn what_it_leaves_out_is_missed() {
    for (at, its) in [
        ("/sign_in/at", Value::Null),
        ("/sign_in/login_args", json!([])),
        ("/sign_in/login_args", json!(["${HOME}"])),
        ("/sign_in/logout_args", Value::Null),
        ("/sign_in/at/name", json!("")),
        ("/sign_in/at/hosts", json!([])),
        ("/sign_in/at/code", json!("somewhere")),
        ("/sign_in/at/code", json!({"paste_when_asked": ""})),
        ("/sign_in/at/refuses_with", json!([" "])),
        ("/sign_in/also", json!(1)),
        ("/local/home", Value::Null),
        ("/local/accounts", Value::Null),
        ("/local/accounts", json!({})),
        (
            "/local/accounts/ACME_TOKEN",
            json!({"name": "", "on_a_plan": true}),
        ),
        ("/local/accounts/ACME_TOKEN", json!({"name": "Acme"})),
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
    let without = package(&agent());
    assert_eq!(in_a_sandbox(&without), InASandbox::CantRun);
    let mut its = agent();
    its["sign_in"]["sandbox_file"] = json!("auth.json");
    let acme = package(&its);
    assert_eq!(acme.is_all_known(), Ok(()));
    assert_eq!(in_a_sandbox(&acme), InASandbox::SignsInApart);

    for odd in ["", ".", "..", "a/auth.json", "/auth.json", "../auth.json"] {
        assert!(with("/sign_in/sandbox_file", json!(odd)).is_err(), "{odd}");
    }
    its["sign_in"]["single_account"] = json!(true);
    assert!(package(&its).is_all_known().is_err());
}

#[test]
fn one_in_meh_says_where_people_sign_in_and_leaves_the_rest_to_its_code() {
    let ours = json!({
        "in_meh": "claude", "speaks": ["messages"],
        "sign_in": {"at": {"name": "Claude", "hosts": ["claude.ai"], "code": "shown_there"},
            "ways": ["subscription", "cloud"], "sandbox_file": ".sign-in.json"},
        "local": {"accounts": {"bedrock": {"name": "Amazon Bedrock", "on_a_plan": false}}},
    });
    assert_eq!(package(&ours).is_all_known(), Ok(()));
    let and = |part: &str, name: &str, its: Value| {
        let mut ours = ours.clone();
        ours[part][name] = its;
        package(&ours).is_all_known()
    };
    for (part, name, its) in [
        ("sign_in", "login_args", json!(["login"])),
        ("sign_in", "logout_args", json!(["logout"])),
        ("sign_in", "home_env", json!("ACME_HOME")),
        ("sign_in", "watched_files", json!(["auth.json"])),
        ("sign_in", "single_account", json!(true)),
        ("local", "home", json!(".acme")),
    ] {
        let why = and(part, name, its).unwrap_err();
        assert!(why.contains(name) && why.contains("adapter"), "{why}");
    }
    assert!(and("sign_in", "ways", json!(["key"])).is_err());
    assert!(and("sign_in", "ways", json!(["cheque"])).is_err());
    assert!(and("sign_in", "sandbox_file", json!("a/b")).is_err());
    let why = with("/sign_in/ways", json!(["plan"])).unwrap_err();
    assert!(why.contains("in meh"), "{why}");
}

#[test]
fn any_agent_can_say_that_it_doesnt_run_in_a_sandbox() {
    let mut its = agent();
    its["sandbox"] = json!(false);
    its["speaks"] = json!(["messages"]);
    let acme = package(&its);
    assert_eq!(acme.is_all_known(), Ok(()));
    let ways = Kept::without_files(&acme).agent_with_an_adapter();
    let ways = ways.unwrap().ways();
    let key = Account::at_provider("acme", crate::id::KeyId::made_at(1), "sk-1234");
    assert!(ways.takes(&key));
    assert_eq!(ways.in_a_sandbox(&key), InASandbox::CantRun);
    its["sign_in"]["sandbox_file"] = json!("auth.json");
    assert!(package(&its).is_all_known().is_err(), "it says both");
}

#[test]
fn what_is_new_for_agents_in_meh_needs_the_new_shape() {
    let agent = json!({"in_meh": "codex", "speaks": ["responses"],
        "signs_in": {"at": {"name": "ChatGPT", "hosts": ["chatgpt.com"], "code": "shown_there"},
            "with": [], "out": []}});
    let its = json!({"api": 10, "name": "Codex", "agent": agent});
    let its = json!({"extensions": {"tools.meh": its}}).to_string();
    let why = Package::new(its, "").is_all_known().unwrap_err();
    assert!(why.contains("11"), "{why}");
}

#[test]
fn where_an_agent_in_meh_comes_from_needs_a_newer_api() {
    let program = agent()["program"].clone();
    let made_for = |api: u32| {
        let its = json!({"in_meh": "codex", "speaks": ["responses"], "program": program});
        let its = json!({"api": api, "name": "Codex", "agent": its});
        let its = json!({"extensions": {"tools.meh": its}}).to_string();
        Package::new(its, "").is_all_known()
    };
    assert_eq!(made_for(12), Ok(()));
    let why = made_for(11).unwrap_err();
    assert!(why.contains(r#""api": 12"#), "{why}");
}

#[test]
fn a_program_that_meh_cant_find_newer_ones_of_is_refused() {
    let at = |urls: &[(&str, &str)]| {
        let all = urls.iter().map(|(system, url)| {
            let its = json!({"url": url, "sha256": "0".repeat(64), "file": "acme/acme"});
            ((*system).to_owned(), its)
        });
        with("/program/get", Value::Object(all.collect()))
    };
    let github = "https://github.com/acme/agent/releases/download/v1.2.0/it.tar.gz";
    let npm = "https://registry.npmjs.org/@acme/agent-mac/-/agent-mac-1.2.0.tgz";
    assert_eq!(at(&[("linux-x64", github)]), Ok(()));
    assert_eq!(at(&[("darwin-x64", npm), ("darwin-arm64", npm)]), Ok(()));
    for odd in [
        "https://acme.dev/v1.2.0/it.tar.gz",
        "https://github.com/acme/agent/releases/download/latest/it.tar.gz",
        "https://github.com/acme/agent/releases/download/v1.1.0/it.tar.gz",
        "https://github.com/acme/agent/archive/v1.2.0.tar.gz",
        "https://registry.npmjs.org/@acme/agent/-/agent-1.1.0.tgz",
    ] {
        let why = at(&[("linux-x64", odd)]).unwrap_err();
        assert!(why.contains("at GitHub or npm"), "{why}");
    }
    assert!(at(&[("linux-x64", github), ("darwin-x64", npm)]).is_err());
}
