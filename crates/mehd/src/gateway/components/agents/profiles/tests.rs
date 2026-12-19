use super::*;
use crate::gateway::{
    Gateway, Keep, While,
    bench::{Bench, allow},
    changes::Op,
};
use meh_link::api::{Report, WorkerInfo};
use std::sync::LazyLock;

const CLAUDE: Harness = Harness::ClaudeCode;

fn app() -> DeviceId {
    static APP: LazyLock<DeviceId> = LazyLock::new(|| DeviceId::made_at(9));
    *APP
}

fn person(email: &str) -> NewAccount {
    let account = Account::Subscription {
        email: Some(email.into()),
        plan: Some("max".into()),
    };
    NewAccount {
        id: ProfileId::made_at(1),
        harness: Harness::ClaudeCode,
        account,
    }
}

fn asks(bench: &Bench, accounts: &[NewAccount], group: Option<&str>) -> Result<Vec<ProfileId>> {
    let add = AddProfiles {
        accounts: accounts.to_vec(),
        group: group.map(str::to_owned),
    };
    let mut core = bench.gateway.core();
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        add_profiles(step, app(), add)
    })
}

fn add(bench: &Bench, accounts: &[NewAccount], group: Option<&str>) -> Vec<ProfileId> {
    asks(bench, accounts, group).unwrap()
}

#[test]
fn each_account_becomes_one_profile_with_a_name_of_its_own() {
    let bench = Bench::new();
    let state = || bench.gateway.index().state.clone();
    let accounts = [
        person("dana@acme.dev"),
        person("dana@client.co"),
        person("sam@client.co"),
        person("Dana@acme.dev"),
    ];
    let ids = add(&bench, &accounts, Some("Work"));
    assert_eq!(
        ids[..3],
        accounts[..3].iter().map(|it| it.id).collect::<Vec<_>>()
    );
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
    assert_eq!(add(&bench, &accounts, None), ids);
    let others = accounts.map(|it| NewAccount {
        id: ProfileId::made_at(2),
        ..it
    });
    assert_eq!(add(&bench, &others, None), ids, "they're there already");
    assert_eq!(state(), before);
}

#[test]
fn a_brought_profile_keeps_its_name_unless_another_has_it() {
    let bench = Bench::new();
    let state = || bench.gateway.index().state.clone();
    let brought = |name: &str| Profile {
        name: name.into(),
        harness: Harness::ClaudeCode,
        account: person("sam@client.co").account,
        group: None,
    };
    assert_eq!(free_name(&state(), &brought("Claude")), "Claude");
    add(&bench, &[person("dana@acme.dev")], None);
    assert_eq!(free_name(&state(), &brought("Sam's")), "Sam's");
    assert_eq!(
        free_name(&state(), &brought("Claude")),
        "Claude (client.co)"
    );
}

#[test]
fn what_a_device_brings_is_taken_in_whole_or_asked_for_again() {
    let bench = Bench::new();
    let (gateway, before) = (&bench.gateway, bench.shown());
    let (own, id) = (gateway.id(), ProfileId::made_at(1));
    let account = Account::Subscription {
        email: None,
        plan: None,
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

fn with_a_key(at: u64, key: &str) -> NewAccount {
    NewAccount {
        id: ProfileId::made_at(at),
        harness: CLAUDE,
        account: Account::key(key),
    }
}

fn key_of(bench: &Bench, profile: ProfileId) -> Option<String> {
    bench.holds(&SecretId::Key { profile })
}

fn is_removed(gateway: &Gateway, id: ProfileId) {
    gateway.set(Op::ProfileGone { id }).unwrap();
}

#[test]
fn keys_that_end_alike_are_profiles_of_their_own() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let keys = ["sk-one-4f2a", "sk-two-4f2a", "sk-six-4f2a"];
    let ids = keys.map(|key| {
        bench.tries(app(), CLAUDE, key).unwrap();
        add(&bench, &[with_a_key(1, key)], None)[0]
    });
    for (id, key) in ids.iter().zip(keys) {
        assert_eq!(key_of(&bench, *id).as_deref(), Some(key));
    }
    let names = ids.map(|id| gateway.index().state.profiles[&id].name.clone());
    assert_eq!(
        names,
        ["Claude", "Claude (key 4f2a)", "Claude (key 4f2a) 2"]
    );

    bench.tries(app(), CLAUDE, keys[1]).unwrap();
    let again = add(&bench, &[with_a_key(2, keys[1])], None);
    assert_eq!(again, [ids[1]], "that key has a profile");
    is_removed(gateway, ids[1]);
    let left = ids.map(|id| key_of(&bench, id));
    assert_eq!(left, [Some(keys[0].into()), None, Some(keys[2].into())]);
}

#[test]
fn a_profile_and_its_key_are_one_save() {
    let bench = Bench::new();
    let new = with_a_key(1, "sk-one-4f2a");
    bench.tries(app(), CLAUDE, "sk-one-4f2a").unwrap();
    let adds = || asks(&bench, std::slice::from_ref(&new), None).map(drop);
    assert!(bench.refused_at_each_write(adds) >= 2);
    assert_eq!(key_of(&bench, new.id).as_deref(), Some("sk-one-4f2a"));
    adds().unwrap();
}

#[test]
fn a_key_only_goes_to_a_profile_of_who_tried_it() {
    let bench = Bench::new();
    let new = with_a_key(1, "sk-one-4f2a");
    bench
        .tries(DeviceId::made_at(8), CLAUDE, "sk-one-4f2a")
        .unwrap();
    bench.tries(app(), Harness::Codex, "sk-one-4f2a").unwrap();
    let refused = asks(&bench, std::slice::from_ref(&new), None).unwrap_err();
    assert!(refused.to_string().contains("tried first"), "{refused}");
    assert!(!format!("{:?}", bench.everything()).contains("sk-one"));
}

#[test]
fn a_key_thats_changed_from_elsewhere_never_stays_with_another_account() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let id = ProfileId::made_at(1);
    let becomes = |key: &str| Op::Profile {
        id,
        harness: CLAUDE,
        account: Account::key(key),
    };
    let own = gateway.id();
    bench.tries(own, CLAUDE, "sk-one-4f2a").unwrap();
    gateway.set(becomes("sk-one-4f2a")).unwrap();
    assert_eq!(key_of(&bench, id).as_deref(), Some("sk-one-4f2a"));
    bench.tries(own, CLAUDE, "sk-two-9c1d").unwrap();
    gateway.set(becomes("sk-two-9c1d")).unwrap();
    assert_eq!(key_of(&bench, id).as_deref(), Some("sk-two-9c1d"));
    gateway.set(becomes("sk-six-0ff1")).unwrap();
    assert_eq!(key_of(&bench, id), None);
    bench.tries(own, CLAUDE, "sk-six-0ff1").unwrap();
    assert_eq!(key_of(&bench, id).as_deref(), Some("sk-six-0ff1"));
}

#[test]
fn a_profile_that_shares_a_key_from_elsewhere_gets_it_unless_that_brings_it_to_more_devices() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let key = "sk-one-4f2a";
    let named = |at| {
        let id = ProfileId::made_at(at);
        let account = Account::key(key);
        let harness = CLAUDE;
        gateway
            .set(Op::Profile {
                id,
                harness,
                account,
            })
            .unwrap();
        id
    };
    bench.tries(app(), CLAUDE, key).unwrap();
    let first = add(&bench, &[with_a_key(1, key)], None)[0];
    assert_eq!(key_of(&bench, named(2)).as_deref(), Some(key));
    is_removed(gateway, first);
    assert_eq!(key_of(&bench, named(3)).as_deref(), Some(key));

    let into_work = |state: &mut State| {
        let all = state.profiles.values_mut();
        all.for_each(|its| its.group = Some("work".into()));
    };
    bench.edits(into_work).unwrap();
    assert_eq!(key_of(&bench, named(4)), None);
}
