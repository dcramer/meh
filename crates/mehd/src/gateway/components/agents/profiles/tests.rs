use super::*;
use crate::gateway::{
    Gateway, Keep, While,
    bench::{Adds, Bench, allow, project},
};
use meh_link::api::{Report, WorkerInfo, profiles::RemoveProfile};
use meh_proto::{id::ProjectId, profile::Organization};

const CLAUDE: Harness = Harness::ClaudeCode;

fn person(email: &str) -> Account {
    Account::Subscription {
        email: Some(email.into()),
        plan: Some("max".into()),
        organization: None,
    }
}

fn adds(bench: &Bench, id: ProfileId, account: Account, key: Option<&str>) -> Result<ProfileId> {
    let new = New {
        id,
        group: Some("Work".into()),
        harness: CLAUDE,
        account,
        secret: key.map(|key| Secret::new(key.into())),
    };
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::ForSure, |step| takes(step, new))
}

#[test]
fn each_account_becomes_one_profile_with_a_name_of_its_own() {
    let bench = Bench::new();
    let state = || bench.gateway.index().state.clone();
    let accounts = [
        "dana@acme.dev",
        "dana@client.co",
        "sam@client.co",
        "Dana@acme.dev",
    ];
    let new = || accounts.map(|_| ProfileId::made_at(1));
    let all = |new: [ProfileId; 4]| {
        let all = new.into_iter().zip(accounts.map(person));
        all.map(|(id, account)| adds(&bench, id, account, None).unwrap())
            .collect::<Vec<_>>()
    };
    let first = new();
    let ids = all(first);
    assert_eq!(ids[..3], first[..3]);
    assert_eq!(ids[3], ids[0], "one account, twice in the list");
    let of = |id: &ProfileId| {
        (
            state().profiles[id].name.clone(),
            state().profiles[id].group.clone(),
        )
    };
    let work = |name: &str| (name.to_owned(), Some("Work".to_owned()));
    assert_eq!(of(&ids[0]), work("Claude"));
    assert_eq!(of(&ids[1]), work("Claude (client.co)"));
    assert_eq!(of(&ids[2]), work("Claude (sam@client.co)"));

    let before = state();
    assert_eq!(all(first), ids);
    assert_eq!(all(new()), ids, "they're there already");
    assert_eq!(state(), before);
}

#[test]
fn a_brought_profile_keeps_its_name_unless_another_has_it() {
    let bench = Bench::new();
    let state = || bench.gateway.index().state.clone();
    let brought = |name: &str| Profile {
        name: name.into(),
        harness: Harness::ClaudeCode,
        account: person("sam@client.co"),
        group: None,
    };
    assert_eq!(free_name(&state(), &brought("Claude")), "Claude");
    let dana = person("dana@acme.dev");
    adds(&bench, ProfileId::made_at(1), dana, None).unwrap();
    assert_eq!(free_name(&state(), &brought("Sam's")), "Sam's");
    assert_eq!(
        free_name(&state(), &brought("Claude")),
        "Claude (client.co)"
    );
}

fn plan_in(id: &str, name: &str) -> Account {
    Account::Subscription {
        email: Some("dana@acme.dev".into()),
        plan: None,
        organization: Some(Organization {
            id: id.into(),
            name: name.into(),
        }),
    }
}

#[test]
fn a_plan_of_your_own_and_a_companys_seat_with_one_address_are_two_profiles() {
    let bench = Bench::new();
    let (own, seat) = (ProfileId::made_at(1), ProfileId::made_at(2));
    let personal = plan_in("1", "dana@acme.dev's Organization");
    assert_eq!(adds(&bench, own, personal, None).unwrap(), own);
    let companys = || plan_in("2", "Acme");
    assert_eq!(adds(&bench, seat, companys(), None).unwrap(), seat);
    assert_eq!(
        adds(&bench, ProfileId::made_at(3), companys(), None).unwrap(),
        seat
    );
    let profiles = bench.gateway.index().state.profiles;
    assert_eq!(profiles[&own].name, "Claude");
    assert_eq!(profiles[&seat].name, "Claude (Acme)");
    let why = adds(&bench, own, companys(), None).unwrap_err().to_string();
    assert_eq!(why, "that's another organization, not the one Claude uses");
}

#[test]
fn a_profile_from_before_gets_the_organization_its_device_found_once() {
    let bench = Bench::new();
    let (gateway, id) = (&bench.gateway, ProfileId::made_at(1));
    adds(&bench, id, person("dana@acme.dev"), None).unwrap();
    let (link, _orders) = gateway.link(gateway.id());
    let found = |id: ProfileId, organization: &str| {
        let its = plan_in(organization, "Acme").organization().cloned();
        let mut info = WorkerInfo::default();
        info.agents.organizations = [(id, its.unwrap())].into();
        let reported = gateway.report(gateway.id(), link, vec![Report::Info { info }]);
        assert!(reported.unwrap());
    };
    let has = |id: ProfileId| {
        let account = gateway.index().state.profiles[&id].account.clone();
        account.organization().map(|its| its.id.clone())
    };
    found(id, "1");
    assert_eq!(has(id).as_deref(), Some("1"));
    found(id, "2");
    assert_eq!(has(id).as_deref(), Some("1"), "another device has another");
    assert_eq!(bench.after_a_restart(), bench.shown());
}

#[test]
fn what_a_device_brings_is_taken_in_whole_or_asked_for_again() {
    let bench = Bench::new();
    let (gateway, before) = (&bench.gateway, bench.shown());
    let (own, id) = (gateway.id(), ProfileId::made_at(1));
    let account = Account::Subscription {
        email: None,
        plan: None,
        organization: None,
    };
    let profile = Profile {
        name: "Work".into(),
        harness: Harness::Codex,
        account,
        group: None,
    };
    let (link, _orders) = gateway.link(own);
    let hello = || Report::Hello {
        info: WorkerInfo::default(),
        threads: BTreeMap::new(),
        projects: BTreeMap::new(),
        profiles: [(id, profile.clone())].into(),
        there: Default::default(),
        parts: 0,
    };
    let database = bench.refuse("INSERT ON settings WHEN NEW.kind = 'profile'");
    gateway.report(own, link, vec![hello()]).unwrap_err();
    allow(&database);
    assert_eq!(bench.shown(), before);
    assert_eq!(bench.after_a_restart(), before);
    gateway.report(own, link, vec![hello()]).unwrap();
    assert_eq!(gateway.index().state.profiles[&id].name, "Work");
    assert_eq!(bench.after_a_restart(), bench.shown());
}

fn adds_a_key(bench: &Bench, id: ProfileId, key: &str) -> Result<ProfileId> {
    adds(bench, id, Account::key(key), Some(key))
}

fn key_of(bench: &Bench, profile: ProfileId) -> Option<String> {
    bench.holds(&SecretId::Key { profile })
}

fn is_removed(gateway: &Gateway, id: ProfileId) {
    gateway.set(RemoveProfile { profile: id }).unwrap();
}

#[test]
fn keys_that_end_alike_are_profiles_of_their_own() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let keys = ["sk-one-4f2a", "sk-two-4f2a", "sk-six-4f2a"];
    let new = || ProfileId::made_at(1);
    let ids = keys.map(|key| adds_a_key(&bench, new(), key).unwrap());
    for (id, key) in ids.iter().zip(keys) {
        assert_eq!(key_of(&bench, *id).as_deref(), Some(key));
    }
    let names = ids.map(|id| gateway.index().state.profiles[&id].name.clone());
    assert_eq!(
        names,
        ["Claude", "Claude (key 4f2a)", "Claude (key 4f2a) 2"]
    );

    let again = adds_a_key(&bench, new(), keys[1]).unwrap();
    assert_eq!(again, ids[1], "that key has a profile");
    is_removed(gateway, ids[1]);
    let left = ids.map(|id| key_of(&bench, id));
    assert_eq!(left, [Some(keys[0].into()), None, Some(keys[2].into())]);
}

#[test]
fn a_profile_and_its_key_are_one_save() {
    let bench = Bench::new();
    let id = ProfileId::made_at(1);
    let adds = || adds_a_key(&bench, id, "sk-one-4f2a").map(drop);
    assert!(bench.refused_at_each_write(adds) >= 2);
    assert_eq!(key_of(&bench, id).as_deref(), Some("sk-one-4f2a"));
    adds().unwrap();
}

#[test]
fn the_key_of_an_unread_profile_is_kept() {
    let bench = Bench::new();
    let gateway = bench.gateway.clone();
    let (unread, twin) = (ProfileId::made_at(1), ProfileId::made_at(2));
    let harness = Harness::Codex;
    let with_the_key = |id| Adds::Profile {
        id,
        harness,
        account: Account::key("sk-made-up-4f2a"),
    };
    gateway.set(with_the_key(unread)).unwrap();
    let name = SecretId::Key { profile: unread };
    bench.is_given(&name, "sk-made-up-4f2a").unwrap();
    let db = rusqlite::Connection::open(bench.database()).unwrap();
    let newer = "UPDATE settings SET json = json_set(json, '$.harness', 'a newer one')
                     WHERE id = ?1";
    assert_eq!(db.execute(newer, [unread.to_string()]).unwrap(), 1);
    let gateway = bench.opened_again();
    assert!(!gateway.index().state.profiles.contains_key(&unread));
    gateway.set(with_the_key(twin)).unwrap();
    gateway.set(RemoveProfile { profile: twin }).unwrap();
    assert!(gateway.core().secrets.get(&name).is_some());
}

#[test]
fn a_profile_of_an_agent_from_a_newer_meh_keeps_its_key() {
    let bench = Bench::new();
    let db = rusqlite::Connection::open(bench.database()).unwrap();
    let id = ProfileId::made_at(1).to_string();
    let profile =
        r#"{"name":"","harness":"later","account":{"type":"api_key","ends":"4f2a"},"group":null}"#;
    let add = "INSERT INTO settings VALUES ('profile', ?1, ?2)";
    db.execute(add, [&*id, profile]).unwrap();
    let add = "INSERT INTO secrets (name, value) VALUES ('later-key-4f2a', 'hush')";
    db.execute(add, []).unwrap();
    let gateway = bench.opened_again();
    gateway.set(project(ProjectId::made_at(1), "api")).unwrap();
    let count = |table: &str, what: &str| -> i64 {
        let sql = format!("SELECT count(*) FROM {table} WHERE {what}");
        db.query_row(&sql, [], |row| row.get(0)).unwrap()
    };
    assert_eq!(count("settings", "kind = 'profile'"), 1);
    assert_eq!(count("secrets", "name = 'later-key-4f2a'"), 1);
}

#[test]
fn a_removed_profile_takes_its_key_along_beside_one_that_cant_be_read() {
    let bench = Bench::new();
    let db = rusqlite::Connection::open(bench.database()).unwrap();
    let add = "INSERT INTO settings VALUES ('profile', ?1, '{\"from\": \"a newer one\"}')";
    let unread = ProfileId::made_at(2);
    db.execute(add, [unread.to_string()]).unwrap();
    let gateway = bench.opened_again();
    let id = ProfileId::made_at(1);
    let harness = Harness::Codex;
    let name = SecretId::Key { profile: id };
    let the_unreads = SecretId::Key { profile: unread };
    let account = Account::key("sk-made-up-4f2a");
    gateway
        .set(Adds::Profile {
            id,
            harness,
            account,
        })
        .unwrap();
    gateway
        .core()
        .save(While::ItsTheGateway, Keep::ForSure, |step| {
            let secrets = step.secrets();
            secrets.set(&name, "sk-made-up-4f2a".into(), None)?;
            Ok(secrets.set(&the_unreads, "sk-made-up-9c1d".into(), None)?)
        })
        .unwrap();
    gateway.set(RemoveProfile { profile: id }).unwrap();
    let core = gateway.core();
    assert!(core.secrets.get(&name).is_none());
    assert!(core.secrets.get(&the_unreads).is_some());
}
