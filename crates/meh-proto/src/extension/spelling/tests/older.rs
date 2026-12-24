use crate::{
    extension::*,
    profile::{Account as Paying, Harness, InASandbox},
};
use serde_json::{Value, json};

#[test]
fn a_new_one_is_refused_for_a_field_that_a_kept_one_may_have() {
    let package = |its: Value| {
        let manifest = json!({"homepage": "", "extensions": {"tools.meh": its, "other": {}}});
        Package::new(manifest.to_string(), "")
    };
    let known = package(json!({"api": 1, "may": {}, "tags": ["ready"], "checks": true}));
    assert_eq!(known.is_all_known(), Ok(()));
    let typo = package(json!({"api": 1, "pannel": {"name": "Toy", "icon": "box"}}));
    assert!(typo.is_all_known().unwrap_err().contains("pannel"));
    assert!(ours_in(&typo.manifest).is_ok(), "one kept since before");
    let newer = package(json!({"api": API + 1, "microphone": true}));
    let why = "it's made for a newer meh".to_owned();
    assert_eq!(newer.is_all_known(), Err(why));
}

fn sentry(its: &Value, url: &str) -> Package {
    let manifest = json!({"extensions": {"tools.meh": its}});
    let server = json!({"mcpServers": {"sentry": {"type": "http", "url": url}}});
    let mut it = Package::new(manifest.to_string(), "");
    it.files
        .insert(SERVERS.to_owned(), server.to_string().into());
    it
}

#[test]
fn one_with_an_account_or_a_service_says_that_it_needs_a_newer_meh() {
    let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
        "client": "1", "hosts": {"mcp.acme.dev": "Bearer"}});
    let its = json!({"api": 2, "name": "Acme", "icon": "acme", "account": account});
    let at = "https://mcp.acme.dev/mcp";
    let it = sentry(&its, at);
    assert_eq!(it.is_all_known(), Ok(()));
    let ours = ours_in(&it.manifest).unwrap();
    assert_eq!((&*ours.shown_as().name, ours.needs_code()), ("Acme", false));
    let kept = Kept::without_files(&it);
    assert_eq!(kept.service.as_ref().unwrap().url, at);
    assert!(kept.account().is_some());

    let elsewhere = sentry(&its, "https://mcp.other.dev/mcp");
    assert_eq!(elsewhere.is_all_known(), Ok(()));
    let with_a_key = sentry(&its, "https://mcp.acme.dev/mcp?key=1");
    assert!(
        with_a_key
            .is_all_known()
            .unwrap_err()
            .contains("without a ?")
    );
    let mut without = it;
    without.files.clear();
    let why = without.can_be_yours().unwrap_err();
    assert!(why.contains("nothing uses it"), "{why}");

    let mut older = its.clone();
    older["api"] = json!(1);
    for its in [older, json!({"api": 1})] {
        let why = sentry(&its, at).is_all_known().unwrap_err();
        assert!(why.contains(r#""api": 2"#), "{why}");
    }
    let mut nobody = its;
    nobody["account"]["client"] = json!("");
    let why = sentry(&nobody, at).is_all_known().unwrap_err();
    assert!(why.contains("client is empty"), "{why}");
}

#[test]
fn settings_use_an_account_and_only_they_say_where_threads_go() {
    let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
        "client": "1", "hosts": {"acme.dev": "Bearer"}});
    let known = |api: u32, account: &Value, settings: bool, sends_threads: bool| {
        let its = json!({"api": api, "account": account, "settings": settings,
            "sends_threads": sends_threads});
        let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
        assert!(!settings || ours_in(&manifest).unwrap().needs_code());
        Package::new(manifest, "").can_be_yours()
    };
    assert_eq!(known(2, &account, true, false), Ok(()));
    assert_eq!(known(2, &account, true, true), Ok(()));
    for (it, why) in [
        (known(2, &account, false, false), "nothing uses it"),
        (known(2, &Value::Null, true, false), "needs an account"),
        (known(2, &account, false, true), "needs settings"),
        (known(1, &Value::Null, true, false), r#""api": 2"#),
    ] {
        let said = it.unwrap_err();
        assert!(said.contains(why), "{said}");
    }
}

#[test]
fn settings_that_write_need_settings_and_an_older_meh_gets_them_without() {
    let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
        "client": "1", "hosts": {"acme.dev": "Bearer"}});
    let its = |api: u32, settings: bool| {
        let its = json!({"api": api, "account": account, "settings": settings,
            "settings_writes": true});
        let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
        Package::new(manifest, "")
    };
    assert_eq!(its(3, true).can_be_yours(), Ok(()));
    for (it, why) in [
        (its(2, true), r#""api": 3"#),
        (its(3, false), "needs settings"),
    ] {
        let said = it.is_all_known().unwrap_err();
        assert!(
            said.contains("settings_writes") && said.contains(why),
            "{said}"
        );
    }
    let kept = Kept::without_files(&its(3, true)).with_files_of(&its(3, true));
    let older = kept.as_known_to(2).unwrap();
    assert!(older.has_settings() && !ours_in(&older.manifest).unwrap().settings_write());
}

#[test]
fn an_older_meh_gets_one_without_its_options_and_each_needs_a_name() {
    let its = |api: u32, options: Value| {
        let panel = json!({"name": "Toy", "icon": "box"});
        let its = json!({"api": api, "panel": panel, "options": options});
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    };
    let auto_fix = || json!({"auto_fix": {"name": "Auto-fix"}});
    for (package, why) in [
        (its(15, auto_fix()), r#""api": 16"#),
        (
            its(16, json!({"Auto fix": {"name": "Auto-fix"}})),
            "lowercase",
        ),
        (its(16, json!({"auto_fix": {"name": " "}})), "needs a name"),
        (
            its(16, json!({"auto_fix": {"name": "A", "on": true}})),
            "on",
        ),
    ] {
        let said = package.is_all_known().unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    let package = its(16, auto_fix());
    assert_eq!(package.is_all_known(), Ok(()));
    let kept = Kept::without_files(&package).with_files_of(&package);
    assert_eq!(kept.options()["auto_fix"].name, "Auto-fix");
    let older = kept.as_known_to(15).unwrap();
    assert!(older.is_known_to(15) && older.options().is_empty());
}

fn with_a_page_of_its_account(also: Value) -> Package {
    let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
        "client": "1", "hosts": {"acme.dev": "Bearer"}});
    let page = json!({"name": "Over time", "icon": "box", "of": "account"});
    let mut its = json!({"api": 3, "name": "Acme", "account": account, "page": page});
    let also = also.as_object().unwrap().clone();
    its.as_object_mut().unwrap().extend(also);
    Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
}

#[test]
fn a_page_of_an_account_needs_one_and_no_settings() {
    let its = with_a_page_of_its_account(json!({}));
    assert_eq!(its.can_be_yours(), Ok(()));
    let ours = ours_in(&its.manifest).unwrap();
    assert!(ours.reads_its_account() && ours.settings.is_none() && ours.needs_code());
    for (also, why) in [
        (json!({"account": null}), "needs an account"),
        (json!({"api": 2}), r#""api": 3"#),
        (json!({"page": {"of": "account", "every": 5}}), "every"),
        (json!({"page": {"of": "device"}}), "device"),
    ] {
        let said = with_a_page_of_its_account(also).is_all_known().unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    let of_a_project = json!({"page": {"name": "Issues"}});
    let its = with_a_page_of_its_account(of_a_project);
    let page = ours_in(&its.manifest).unwrap().page.unwrap();
    assert_eq!((&*page.named.name, page.of), ("Issues", PageOf::Project));
    let why = its.can_be_yours().unwrap_err();
    assert!(why.contains("nothing uses it"), "{why}");
}

#[test]
fn an_older_meh_gets_no_page_of_an_account_but_every_other_one() {
    let older = |also: Value| {
        let its = with_a_page_of_its_account(also);
        let kept = Kept::without_files(&its).with_files_of(&its);
        kept.as_known_to(2)
    };
    assert_eq!(older(json!({})), None, "nothing is left of it");
    let kept = older(json!({"settings": true})).unwrap();
    assert!(kept.has_settings() && ours_in(&kept.manifest).unwrap().page.is_none());
    let kept = older(json!({"settings": true, "page": {"name": "Issues"}}));
    assert!(ours_in(&kept.unwrap().manifest).unwrap().page.is_some());
}

#[test]
fn one_that_says_which_programs_it_needs_is_checked_and_is_for_a_newer_meh() {
    let says = |api: u32, programs: Value| {
        let its = json!({"api": api, "checks": false, "programs": programs});
        let mut its = Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "");
        let server = json!({"mcpServers": {"toy": {"command": "node"}}}).to_string();
        its.files.insert(SERVERS.to_owned(), server.into());
        its
    };
    let is_checked = |its: &Package| ours_in(&its.manifest).unwrap().server.has_to_be_checked();
    let uv = |name: &str| json!([{"program": name, "from": "https://docs.astral.sh/uv/"}]);
    let needs_uv = says(SINCE_PROGRAMS, uv("uv"));
    assert_eq!(needs_uv.is_all_known(), Ok(()));
    assert!(is_checked(&needs_uv) && !is_checked(&says(SINCE_PROGRAMS, json!([]))));
    let why = says(SINCE_PROGRAMS - 1, uv("uv")).is_all_known();
    assert!(why.unwrap_err().contains(r#""api": 6"#));
    let why = says(SINCE_PROGRAMS, uv("/bin/uv")).is_all_known();
    assert!(why.unwrap_err().contains("names, not paths"));
    let kept = Kept::without_files(&needs_uv).with_files_of(&needs_uv);
    assert!(kept.as_known_to(SINCE_PROGRAMS).is_some());
    assert!(kept.as_known_to(SINCE_PROGRAMS - 1).is_none());
}

#[test]
fn only_one_from_meh_runs_on_the_device_and_an_older_meh_doesnt_get_it() {
    let on_device = |api: u32| {
        let its = json!({"api": api, "on_device": true});
        Package::new(
            json!({"extensions": {"tools.meh": its}}).to_string(),
            "code",
        )
    };
    let its = on_device(4);
    assert!(its.is_all_known().is_ok() && its.runs_on_the_device());
    let why = its.can_be_yours().unwrap_err();
    assert!(why.contains("come with meh"), "{why}");
    let why = on_device(3).is_all_known().unwrap_err();
    assert!(why.contains(r#""api": 4"#), "{why}");
    let kept = Kept::without_files(&its).with_files_of(&its);
    assert_eq!(kept.as_known_to(3), None);
    assert_eq!(kept.as_known_to(4).unwrap().package(), Some(its));
}

fn with_a_command(service: &str) -> Value {
    let account = json!({"authorize": "https://acme.dev/a", "token": "https://acme.dev/t",
        "client": "1", "hosts": {"acme.dev": "Bearer", "mcp.acme.dev": "Bearer"}});
    let get = json!({"linux-x64": {"url": "https://acme.dev/a", "sha256": "0a".repeat(32)}});
    let env = json!({"http_proxy": "${DOOR}"});
    json!({"api": 3, "name": "Acme", "account": account,
        "commands": {service: {"version": "1.2.3", "get": get, "env": env}}})
}

#[test]
fn a_command_needs_an_account_and_a_newer_meh() {
    let known = |its: &Value| {
        let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
        Package::new(manifest, "").is_all_known()
    };
    let its = with_a_command("acme");
    assert_eq!(known(&its), Ok(()), "its account needs no server");
    for (field, value, why) in [
        ("api", json!(2), r#""api": 3"#),
        ("account", Value::Null, "need an account"),
    ] {
        let mut its = its.clone();
        its[field] = value;
        let said = known(&its).unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    let odd = known(&with_a_command("a/b")).unwrap_err();
    assert!(odd.contains("lowercase"), "{odd}");
}

#[test]
fn an_older_meh_gets_one_without_its_command_and_keeps_the_rest() {
    let its = with_a_command("acme");
    let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
    let mut package = Package::new(manifest, "");
    let server = json!({"type": "http", "url": "https://mcp.acme.dev/mcp"});
    let servers = json!({"mcpServers": {"acme": server}}).to_string();
    package.files.insert(SERVERS.to_owned(), servers.into());
    let mut kept = Kept::without_files(&package).with_files_of(&package);
    kept.installation = Some("one".to_owned());
    assert_eq!(kept.commands().keys().collect::<Vec<_>>(), ["acme"]);
    let older = kept.as_known_to(2).unwrap();
    assert!(older.is_known_to(2) && older.commands().is_empty());
    assert_eq!(
        (&older.installation, &older.service, older.account()),
        (&kept.installation, &kept.service, kept.account())
    );
    assert_eq!(older.mark, older.package().unwrap().mark());
    assert_eq!(kept.as_known_to(1), None, "it has an account");
    assert_eq!(kept.as_known_to(3).unwrap().commands(), kept.commands());

    let mut its = with_a_command("acme");
    its["api"] = json!(API);
    let at_npm = json!({"npm": "acme", "since": "1.2.3"});
    its["commands"]["acme-too"] = at_npm;
    its["commands"]["acme-three"] =
        json!({"github": "acme/cli", "since": "1.2.3", "file": {"linux-x64": "acme"}});
    let commands = its.as_object_mut().unwrap().remove("commands");
    its["account"]["commands"] = commands.unwrap();
    let mut both = package.clone();
    both.manifest = json!({"extensions": {"tools.meh": its}}).to_string().into();
    assert_eq!(both.is_all_known(), Ok(()));
    let both = Kept::without_files(&both).with_files_of(&both);
    for (api, has) in [(API, 3), (14, 2), (13, 1), (3, 1), (2, 0)] {
        assert_eq!(both.as_known_to(api).unwrap().commands().len(), has);
    }

    let only_a_command = Package::new(package.manifest.clone(), "");
    let kept = Kept::without_files(&only_a_command).with_files_of(&only_a_command);
    assert_eq!(kept.as_known_to(2), None, "nothing is left of it");

    let mut its = with_a_command("acme");
    its["api"] = json!(API);
    let commands = its.as_object_mut().unwrap().remove("commands");
    its["account"]["commands"] = commands.unwrap();
    its["account"]["commands"]["acme"] =
        json!({"github": "acme/cli", "since": "1.2.3", "file": {"linux-x64": "acme"}});
    let its = Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "");
    let kept = Kept::without_files(&its).with_files_of(&its);
    let older = kept.as_known_to(14).unwrap();
    assert!(
        older.commands().is_empty(),
        "its account stays for what else uses it"
    );
    assert_eq!(older.account(), kept.account());
}

#[test]
fn only_one_from_meh_brings_an_agent_and_only_one_that_meh_has() {
    let brings = |api: u32, agent: &str| {
        let its = json!({"api": api, "agent": {"in_meh": agent, "speaks": ["responses"]}});
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    };
    let codex = brings(5, "codex");
    assert_eq!(codex.is_all_known(), Ok(()));
    assert!(codex.brings().agent);
    let why = codex.can_be_yours().unwrap_err();
    assert!(why.contains("come with meh"), "{why}");
    let why = brings(4, "codex").is_all_known().unwrap_err();
    assert!(why.contains(r#""api": 5"#), "{why}");
    let why = brings(5, "clippy").is_all_known().unwrap_err();
    assert!(why.contains("no such agent"), "{why}");
    let kept = Kept::without_files(&codex).with_files_of(&codex);
    assert_eq!(kept.agent("codex"), Some(Harness::Codex));
    assert!(kept.runs_on_devices() && !kept.runs_a_program());
    assert_eq!(kept.as_known_to(4), None);
    assert_eq!(
        kept.as_known_to(5).unwrap().agent("codex"),
        kept.agent("codex")
    );
}

#[test]
fn an_older_meh_doesnt_get_one_that_brings_an_agent_with_an_adapter() {
    let system = json!({"url": "https://github.com/acme/agent/releases/download/v1.2.0/it.tar.gz", "sha256": "0".repeat(64),
        "file": "acme/acme"});
    let brings = |api: u32, without: &str| {
        let mut agent = json!({"speaks": ["messages"], "protocol": 1, "command": "node",
            "args": ["${PLUGIN_ROOT}/adapter.mjs"], "version": "1.2.0",
            "get": {"linux-x64": system}});
        agent.as_object_mut().unwrap().remove(without);
        let its = json!({"api": api, "name": "Acme", "agent": agent});
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    };
    let acme = brings(7, "");
    assert_eq!(acme.is_all_known(), Ok(()));
    assert!(acme.can_be_yours().unwrap_err().contains("come with meh"));
    assert!(
        brings(6, "")
            .is_all_known()
            .unwrap_err()
            .contains(r#""api": 7"#)
    );
    for needed in ["protocol", "command", "version", "get"] {
        assert!(
            brings(7, needed).is_all_known().is_err(),
            "without {needed}"
        );
    }
    let kept = Kept::without_files(&acme).with_files_of(&acme);
    assert_eq!(kept.agent("acme"), Harness::added("acme"));
    assert!(kept.agent_with_an_adapter().is_some() && kept.runs_on_devices());
    assert_eq!(kept.as_known_to(6), None);
    assert_eq!(
        kept.as_known_to(7).unwrap().agent("acme"),
        kept.agent("acme")
    );
}

#[test]
fn only_one_from_meh_brings_a_provider_and_it_runs_nothing() {
    let brings = |api: u32| {
        let place = json!({"at": "https://acme.dev/v1/models"});
        let provider = json!({"apis": {"messages": {"at": "https://acme.dev"}},
            "models": place, "check": place});
        let its = json!({"api": api, "name": "Acme", "provider": provider});
        Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
    };
    let acme = brings(5);
    assert_eq!(acme.is_all_known(), Ok(()));
    assert!(acme.brings().provider && !acme.brings().agent);
    let why = acme.can_be_yours().unwrap_err();
    assert!(
        why.contains("provider") && why.contains("come with meh"),
        "{why}"
    );
    let why = brings(4).is_all_known().unwrap_err();
    assert!(why.contains(r#""api": 5"#), "{why}");
    let kept = Kept::without_files(&acme).with_files_of(&acme);
    assert!(kept.provider().is_some() && !kept.runs_on_devices());
    assert_eq!(kept.as_known_to(4), None);
    assert_eq!(kept.as_known_to(5).unwrap().provider(), kept.provider());
}

#[test]
fn a_provider_with_a_plan_needs_the_api_that_knows_plans() {
    let said = |api: u32, also: Value| {
        let at = json!({"at": "https://acme.dev/v1"});
        let mut its = json!({"apis": {"responses": at}, "models": at, "check": at});
        let also = also.as_object().unwrap().clone();
        its.as_object_mut().unwrap().extend(also);
        let ours = json!({"api": api, "name": "Acme", "provider": its});
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
        Package::new(manifest.to_string(), "").is_all_known()
    };
    let limits = json!({"limits": {"at": "https://acme.dev/used",
        "windows": {"week": "/week"}, "used": "/used", "resets": "/resets"}});
    let older = SINCE_PLANS_OF_PROVIDERS - 1;
    for plan in [limits, json!({"session": "x-acme-session"})] {
        assert!(said(older, plan.clone()).is_err());
        assert_eq!(said(SINCE_PLANS_OF_PROVIDERS, plan), Ok(()));
    }
    assert_eq!(said(older, json!({})), Ok(()));
}

#[test]
fn an_older_meh_gets_an_agent_without_the_kinds_of_api_it_doesnt_know() {
    let system = json!({"url": "https://github.com/acme/agent/releases/download/v1.0.0/acme.tar.gz", "sha256": "0".repeat(64), "file": "acme"});
    let agent = json!({"protocol": 1, "command": "node", "version": "1.0.0",
        "speaks": ["messages", "pi_messages"], "get": {"linux-x64": system}});
    let at = json!({"at": "https://acme.dev/v1"});
    let sells = |apis: Value| json!({"apis": apis, "models": at, "check": at});
    let kept = |api: u32, field: &str, its: Value| {
        let ours = json!({"api": api, "name": "Acme", field: its});
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
        let package = Package::new(manifest.to_string(), "");
        let known = package.is_all_known();
        let kept = Kept::without_files(&package).with_files_of(&package);
        (kept, known)
    };
    let older = SINCE_PI_MESSAGES - 1;
    assert!(kept(older, "agent", agent.clone()).1.is_err());

    let (its, known) = kept(SINCE_PI_MESSAGES, "agent", agent.clone());
    assert_eq!(known, Ok(()));
    assert!(!its.is_known_to(older) && its.can_be_known_to(older));
    let for_older = its.as_known_to(older).unwrap();
    assert!(for_older.is_known_to(older));
    assert_ne!(for_older.mark, its.mark);
    let spoken = |kept: &Kept| -> Vec<Api> {
        let agent = kept.agent_with_an_adapter().unwrap();
        agent.all_it_speaks().collect()
    };
    assert_eq!(spoken(&its), [Api::Messages, Api::PiMessages]);
    assert_eq!(spoken(&for_older), [Api::Messages]);

    let both = json!({"api": SINCE_PI_MESSAGES, "name": "Acme", "icon": "acme", "agent": agent.clone(),
        "provider": {"name": "Acme Cloud", "icon": "cloud", "apis": {"pi_messages": at}, "models": at, "check": at}});
    let with_both = |ours: &Value| {
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": ours}});
        let package = Package::new(manifest.to_string(), "");
        assert_eq!(package.is_all_known(), Ok(()));
        Kept::without_files(&package).with_files_of(&package)
    };
    let called = |its: &Kept| {
        [
            its.name(),
            its.provider_name(),
            its.icon(),
            its.provider_icon(),
        ]
        .map(Option::unwrap)
    };
    let its = with_both(&both);
    assert_eq!(called(&its), ["Acme", "Acme Cloud", "acme", "cloud"]);
    assert!(its.provider_known_to(SINCE_PI_MESSAGES).is_some());
    assert_eq!(its.provider_known_to(older), None);
    assert_eq!(its.provider_known_to(API + 1), its.provider());
    let mut later = both.clone();
    later["api"] = json!(API + 1);
    later["provider"]["thinks"] = json!(true);
    let manifest = json!({"extensions": {"tools.meh": later}}).to_string();
    let later = Kept::without_files(&Package::new(manifest, ""));
    assert_eq!(later.provider(), None);
    assert_eq!(called(&later), called(&its));
    let for_older = its.as_known_to(older).unwrap();
    assert!(for_older.is_an_agent() && for_older.provider().is_none());

    let mut also_sells_others = both;
    also_sells_others["provider"]["apis"]["messages"] = at.clone();
    let its = with_both(&also_sells_others);
    let for_older = its.as_known_to(older).unwrap();
    assert_eq!(for_older.provider(), its.provider_known_to(older));
    assert_eq!(called(&for_older), ["Acme", "Acme", "acme", "acme"]);

    let mut only_newer = agent;
    only_newer["speaks"] = json!(["pi_messages"]);
    let (its, known) = kept(SINCE_PI_MESSAGES, "agent", only_newer);
    assert_eq!(known, Ok(()));
    assert!(!its.can_be_known_to(older));

    let only_newer = sells(json!({"pi_messages": at}));
    let (its, known) = kept(SINCE_PI_MESSAGES, "provider", only_newer);
    assert_eq!(known, Ok(()));
    assert!(!its.can_be_known_to(older) && its.as_known_to(older).is_none());
    let both = sells(json!({"pi_messages": at, "messages": at}));
    let (its, _) = kept(SINCE_PI_MESSAGES, "provider", both);
    let sold = its.as_known_to(older).unwrap().provider().unwrap().apis;
    assert_eq!(sold.into_keys().collect::<Vec<_>>(), [Api::Messages]);
}

#[test]
fn what_an_account_says_since_api_3_needs_it() {
    let account = |also: Value| {
        let mut account = json!({"authorize": "https://acme.dev/a",
            "token": "https://acme.dev/t", "client": "1", "hosts": {"acme.dev": "Bearer"}});
        let also = also.as_object().unwrap().clone();
        account.as_object_mut().unwrap().extend(also);
        account
    };
    let known = |api: u32, account: &Value| {
        let its = json!({"api": api, "account": account, "settings": true});
        let manifest = json!({"extensions": {"tools.meh": its}}).to_string();
        Package::new(manifest, "").is_all_known()
    };
    let who = json!({"who": {"url": "https://acme.dev/user", "at": "/login"}});
    let basic = json!({"hosts": {"acme.dev": "Basic x-access-token"}});
    for account in [account(who), account(basic)] {
        let why = known(2, &account).unwrap_err();
        assert!(why.contains(r#""api": 3"#), "{why}");
        assert_eq!(known(3, &account), Ok(()));
    }
}

fn one_that_signs_in() -> Value {
    json!({
        "protocol": 2, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"],
        "version": "1.2.0",
        "get": {"linux-x64": {"url": "https://github.com/acme/agent/releases/download/v1.2.0/it.tar.gz", "sha256": "0".repeat(64),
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

fn an_agent(api: u32, agent: &Value) -> Package {
    let its = json!({"api": api, "name": "Acme", "agent": agent});
    Package::new(json!({"extensions": {"tools.meh": its}}).to_string(), "")
}

#[test]
fn an_older_meh_doesnt_get_one_that_signs_in_or_speaks_a_newer_protocol() {
    assert_eq!(
        an_agent(8, &one_that_signs_in())
            .is_all_known()
            .unwrap_err(),
        {
            let what = "an agent that signs in, or speaks protocol 2,";
            format!(r#"plugin.json: {what} need "api": 9"#)
        }
    );
    let mut only_newer = one_that_signs_in();
    let its = only_newer.as_object_mut().unwrap();
    for field in ["signs_in", "keeps", "as_it_is"] {
        its.remove(field);
    }
    its.insert("speaks".to_owned(), json!(["messages"]));
    for agent in [one_that_signs_in(), only_newer] {
        let acme = an_agent(9, &agent);
        assert_eq!(acme.is_all_known(), Ok(()));
        let kept = Kept::without_files(&acme).with_files_of(&acme);
        assert_eq!(kept.as_known_to(8), None);
        assert!(kept.as_known_to(9).is_some());
    }
}

#[test]
fn an_older_meh_isnt_sent_a_field_it_doesnt_know_in_any_spelling() {
    let mut keys_only = one_that_signs_in();
    let its = keys_only.as_object_mut().unwrap();
    for field in ["signs_in", "keeps", "as_it_is"] {
        its.remove(field);
    }
    its.insert("protocol".to_owned(), json!(1));
    its.insert("speaks".to_owned(), json!(["messages"]));
    let to_an_older_one = |agent: &Value| {
        let its = an_agent(9, agent);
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
fn an_older_meh_only_gets_an_agent_that_runs_in_a_sandbox() {
    let program = one_that_signs_in()["get"].clone();
    let to_an_older_one = |sandbox: bool| {
        let its = json!({"speaks": ["messages"], "sandbox": sandbox,
            "adapter": {"protocol": 1, "command": "node", "args": ["${PLUGIN_ROOT}/adapter.mjs"]},
            "program": {"version": "1.2.0", "get": program}});
        let its = an_agent(11, &its);
        assert_eq!(its.is_all_known(), Ok(()));
        Kept::without_files(&its).with_files_of(&its).as_known_to(8)
    };
    let older = to_an_older_one(true).unwrap();
    assert!(older.agent_with_an_adapter().is_some());
    assert!(!older.manifest.contains("sandbox"), "{}", older.manifest);
    assert_eq!(to_an_older_one(false), None);
}

#[test]
fn a_plan_works_in_a_sandbox_if_its_sign_in_is_one_file() {
    let person = Paying::Subscription {
        email: Some("dana@acme.dev".into()),
        plan: None,
        organization: None,
    };
    let in_a_sandbox = |package: &Package| {
        let kept = Kept::without_files(package).with_files_of(package);
        let ways = kept.agent_with_an_adapter().unwrap().ways();
        ways.in_a_sandbox(&person)
    };
    let without = an_agent(9, &one_that_signs_in());
    assert_eq!(in_a_sandbox(&without), InASandbox::CantRun);
    let mut its = one_that_signs_in();
    its["signs_in"]["for_sandboxes"] = json!("auth.json");
    let acme = an_agent(10, &its);
    assert_eq!(acme.is_all_known(), Ok(()));
    assert_eq!(in_a_sandbox(&acme), InASandbox::SignsInApart);
    let refused = an_agent(9, &its).is_all_known().unwrap_err();
    assert!(refused.contains(r#""api": 10"#), "{refused}");
    let kept = Kept::without_files(&acme).with_files_of(&acme);
    assert_eq!(kept.as_known_to(9), None);
}
