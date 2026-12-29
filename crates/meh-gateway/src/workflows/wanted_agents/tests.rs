use crate::{
    Gateway,
    components::extensions::only_the_chosen,
    test_harness::{Adds, Bench},
};
use meh_link::{
    api::{
        extensions::{DeviceScope, TagMatch},
        profiles::RemoveProfile,
        settings::Change,
    },
    shared::setting::Setting,
};
use meh_proto::{
    extension::Package,
    id::{KeyId, ProfileId},
    profile::{Account, Harness},
};
use rusqlite::Connection;

const PI: &str = "pi";
const OWN: &str = "own:pi";

fn wanted(gateway: &Gateway) -> Vec<String> {
    let state = gateway.index().state;
    state.agents_wanted.into_iter().collect()
}

fn sets(gateway: &Gateway, what: impl Setting) -> Vec<String> {
    gateway.set(what).unwrap();
    wanted(gateway)
}

fn turned(id: &str, on: bool) -> Change {
    let extension = id.to_owned();
    Change::TurnExtension { extension, on }
}

fn removed(id: &str) -> Change {
    let extension = id.to_owned();
    Change::RemoveExtension { extension }
}

fn asked_on_its_page(id: &str) -> Change {
    let extension = id.to_owned();
    Change::WantAgent { extension }
}

fn the_key() -> KeyId {
    format!("{:026}", 1).parse().unwrap()
}

fn with_key(bench: &Bench, at: u64, agent: Harness) -> ProfileId {
    let id = ProfileId::made_at(at);
    let account = Account::at_provider("openrouter", the_key(), "sk-or-4f2a");
    let profile = Adds::Profile {
        id,
        harness: agent,
        account,
    };
    bench.gateway.set(profile).unwrap();
    bench
        .edits(|state| {
            state.keys.entry(the_key()).or_default();
        })
        .unwrap();
    id
}

fn an_agent_of_your_own(release: Option<&str>) -> Package {
    Package {
        release: release.map(str::to_owned),
        ..meh_bundle::package(PI)
    }
}

#[test]
fn whats_put_in_by_meh_waits_to_be_wanted() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    assert!(gateway.index().state.has_on(PI));
    assert!(wanted(gateway).is_empty(), "meh put it in");
    assert!(sets(gateway, turned(PI, true)).is_empty(), "it was on");
}

#[test]
fn one_thats_added_back_or_turned_on_from_anywhere_is_wanted() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    assert!(sets(gateway, removed(PI)).is_empty());
    assert_eq!(sets(gateway, turned(PI, true)), [PI]);
    let codex = Harness::Codex.slug();
    sets(gateway, turned(codex, false));
    assert_eq!(sets(gateway, turned(codex, true)), [codex, PI]);
    assert_eq!(wanted(&bench.opened_again()), [codex, PI]);
    sets(gateway, turned("github", false));
    let all = sets(gateway, turned("github", true));
    assert_eq!(all, [codex, PI], "that one has no agent");
}

#[test]
fn one_of_your_own_is_wanted_once_its_added_but_an_update_asks_for_nothing() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    gateway.keeps(OWN, an_agent_of_your_own(None));
    assert_eq!(wanted(gateway), [OWN]);
    let agent = Harness::added(OWN).unwrap();
    let profile = with_key(&bench, 1, agent);
    assert!(sets(gateway, RemoveProfile { profile }).is_empty());
    gateway.keeps(OWN, an_agent_of_your_own(Some("0.0.2")));
    assert!(wanted(gateway).is_empty(), "it was on already");
}

#[test]
fn going_on_from_its_page_asks_for_one_thats_on() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    assert_eq!(sets(gateway, asked_on_its_page(PI)), [PI]);
    assert!(gateway.set(asked_on_its_page("github")).is_err());
    assert!(sets(gateway, turned(PI, false)).is_empty());
    let gone = gateway.set(asked_on_its_page(PI));
    assert!(gone.is_err(), "an app that shows an old state");
    assert!(wanted(gateway).is_empty());
}

#[test]
fn a_key_thats_turned_on_or_off_and_where_it_runs_change_nothing() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let pi = Harness::added(PI).unwrap();
    let profile = with_key(&bench, 1, pi);
    let turns = |agent, profile, on| Change::KeyAgent {
        key: the_key(),
        agent,
        profile,
        on,
    };
    assert!(sets(gateway, turns(pi, profile, false)).is_empty());
    assert!(sets(gateway, turns(pi, profile, true)).is_empty());
    sets(gateway, asked_on_its_page(PI));
    assert_eq!(sets(gateway, turns(pi, profile, false)), [PI]);
    let mut but_one = DeviceScope::EVERY;
    but_one.turn_device(gateway.id(), false, |_| TagMatch::No);
    let runs = Change::RunExtensionOn {
        extension: PI.to_owned(),
        from: DeviceScope::EVERY,
        runs_on: but_one,
    };
    assert_eq!(sets(gateway, runs), [PI]);
    let index = gateway.index();
    let mut told = index.state.clone();
    only_the_chosen(&mut told, &index, gateway.id());
    assert!(told.agents_wanted.is_empty(), "it doesn't run there");
}

#[test]
fn its_last_profile_takes_it_along_and_one_key_can_be_the_last_of_two() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (codex, pi) = (Harness::Codex, Harness::added(PI).unwrap());
    sets(gateway, asked_on_its_page(PI));
    sets(gateway, asked_on_its_page(codex.slug()));
    let account = Account::key("sk-4f2a");
    let other = ProfileId::made_at(9);
    let own = Adds::Profile {
        id: other,
        harness: codex,
        account,
    };
    gateway.set(own).unwrap();
    let [first, second] = [(1, codex), (2, pi)].map(|(at, of)| with_key(&bench, at, of));
    let off = Change::KeyAgent {
        key: the_key(),
        agent: pi,
        profile: second,
        on: false,
    };
    gateway.set(off).unwrap();
    let still = sets(gateway, RemoveProfile { profile: other });
    assert_eq!(still, [codex.slug(), PI], "one is off, but there");
    assert!(sets(gateway, RemoveProfile { profile: first }).is_empty());
    assert!(gateway.index().state.profiles.is_empty());
}

#[test]
fn what_went_while_an_older_gateway_ran_is_forgotten() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    sets(gateway, asked_on_its_page(PI));
    sets(gateway, asked_on_its_page(Harness::Codex.slug()));
    let database = Connection::open(bench.database()).unwrap();
    let off = "UPDATE settings SET json = json_set(json, '$.off', json('true'))
         WHERE kind = 'extension' AND id = 'pi'";
    assert_eq!(database.execute(off, []).unwrap(), 1);
    assert_eq!(wanted(&bench.opened_again()), [Harness::Codex.slug()]);
    let unread = "UPDATE settings SET json = '7' WHERE kind = 'extension' AND id = 'codex'";
    assert_eq!(database.execute(unread, []).unwrap(), 1);
    let again = bench.opened_again();
    assert_eq!(wanted(&again), [Harness::Codex.slug()], "a later one's");
}
