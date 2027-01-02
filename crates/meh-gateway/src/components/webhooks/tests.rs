use super::*;
use crate::{
    Gateway, Keep, While,
    test_harness::{Bench, connector},
};

fn purpose(account: &str) -> Purpose {
    Purpose::McpEvents {
        owner: connector().into(),
        account: account.to_owned(),
    }
}

fn keeps(gateway: &Gateway, used: &[&str], relay: &str) {
    let used: BTreeSet<_> = used.iter().map(|its| purpose(its)).collect();
    let saved = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            keep(step, &used, relay)
        })
    });
    saved.unwrap();
}

fn addresses(gateway: &Gateway) -> BTreeMap<Purpose, Address> {
    gateway.with(|core| core.view().mine::<State>().addresses.clone())
}

fn were_used(gateway: &Gateway, before_ms: u64) {
    gateway.with(|core| {
        let mut view = core.view();
        for its in view.mine_mut::<State>().addresses.values_mut() {
            its.used_ms -= before_ms;
        }
    });
}

#[test]
fn a_purpose_reads_as_it_was_written() {
    let its = purpose("a1");
    assert_eq!(its.to_string().parse(), Ok(its));
    assert!("github/1".parse::<Purpose>().is_err());
}

#[test]
fn an_address_stays_through_a_restart_and_goes_when_its_unused() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    keeps(gateway, &["a", "b"], "hooks.dev");
    let first = addresses(gateway);
    assert_eq!(first.len(), 2);
    assert_ne!(first[&purpose("a")].key, first[&purpose("b")].key);
    assert!(addresses(&bench.opened_again()) == first);
    keeps(gateway, &["a"], "hooks.dev");
    assert!(addresses(gateway) == first, "both may still get webhooks");
    were_used(gateway, KEPT_UNUSED_MS + 1);
    keeps(gateway, &["a"], "hooks.dev");
    let kept = addresses(gateway);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[&purpose("a")].key, first[&purpose("a")].key);
    assert!(addresses(&bench.opened_again()) == kept);
}

#[test]
fn another_relay_never_gets_the_key_of_the_first() {
    let bench = Bench::new();
    keeps(&bench.gateway, &["a"], "hooks.dev");
    let first = addresses(&bench.gateway);
    keeps(&bench.gateway, &["a"], "other.dev");
    let second = addresses(&bench.gateway);
    assert_ne!(first[&purpose("a")].key, second[&purpose("a")].key);
}

#[test]
fn each_subscription_has_its_own_secret_and_none_is_logged() {
    let bench = Bench::new();
    keeps(&bench.gateway, &["a", "b"], "hooks.dev");
    let (secrets, logged, keys) = bench.gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        let secret = |account, about| state.signing_key(&purpose(account), about).unwrap();
        assert_eq!(secret("a", "x"), secret("a", "x"));
        let all = [secret("a", "x"), secret("a", "y"), secret("b", "x")];
        let all: BTreeSet<_> = all.into_iter().collect();
        let keys = state.addresses.values();
        let keys = keys.flat_map(|its| [its.key.clone(), its.signing_key.clone()]);
        (all, format!("{state:?}"), keys.collect::<Vec<_>>())
    });
    assert_eq!(secrets.len(), 3);
    assert!(keys.iter().all(|key| !logged.contains(key)), "{logged}");
}

#[test]
fn a_delivery_is_taken_once() {
    let bench = Bench::new();
    bench.gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        assert!(state.is_new("d1") && state.is_new("d2") && !state.is_new("d1"));
    });
}
