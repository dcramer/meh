use super::*;
use crate::{
    store::Store,
    test_harness::{Adds, Bench, allow},
};
use meh_daemon_common::internet::Internet;
use meh_link::{
    api::{
        Scope,
        connectors::{NewConnector, RemoveConnector},
    },
    pairing::Bytes,
};
use meh_proto::id::ConnectorId;
use serde_json::{from_value, json};
use std::net::SocketAddr;

const HOUR_MS: u64 = 60 * 60 * 1000;

fn drawn() -> Drawn {
    let icon = Icon {
        sum: "abc".into(),
        fades_on_dark: false,
        fades_on_light: false,
    };
    let png = Bytes(vec![1]);
    Drawn { png, icon }
}

fn held(is: Option<Drawn>, hours_old: u64) -> Held {
    let as_of_ms = now_ms() - hours_old * HOUR_MS;
    Held { is, as_of_ms }
}

fn gone() -> Internet {
    let gone = SocketAddr::from(([127, 0, 0, 1], 1));
    Internet::pretend(gone, meh_link::tls::internet())
}

fn rows(bench: &Bench) -> Vec<String> {
    let store = Store::open(&bench.database()).unwrap();
    let values = store.load_values::<String, serde_json::Value>(ValueKind::Icon);
    values.unwrap().into_keys().collect()
}

fn is_found(gateway: &Gateway, site: &str, is: Held) {
    let mut core = gateway.core();
    let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
        found(step, site, is)
    });
    saved.unwrap();
}

#[tokio::test]
async fn an_icon_goes_with_its_connector_and_isnt_kept_if_it_comes_later() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let id = ConnectorId::made_at(1);
    let server = json!({"type": "http", "url": "https://gone.dev/mcp"});
    let (name, server) = ("One".to_owned(), from_value(server).unwrap());
    gateway.set(Adds::Connector { id, name, server }).unwrap();
    is_found(gateway, "gone.dev", held(Some(drawn()), 0));
    is_found(gateway, "linear.app", held(Some(drawn()), 0));
    assert_eq!(rows(&bench), ["gone.dev", "linear.app"]);
    gateway.set(RemoveConnector { connector: id }).unwrap();
    assert_eq!(rows(&bench), ["linear.app"]);
    is_found(gateway, "gone.dev", held(Some(drawn()), 0));
    assert_eq!(rows(&bench), ["linear.app"]);
    let core = gateway.core();
    let known: Vec<_> = core.parts.connectors.icons.held.keys().collect();
    assert_eq!(known, ["linear.app"]);
}

#[tokio::test]
async fn a_row_that_cannot_be_read_is_dropped_and_the_gateway_opens() {
    let bench = Bench::new();
    let store = Store::open(&bench.database()).unwrap();
    let as_before = json!({"is": drawn(), "as_of_ms": now_ms(), "mark": "at 1"});
    store
        .set_value(ValueKind::Icon, &"linear.app", Some(&as_before))
        .unwrap();
    store
        .set_value(ValueKind::Icon, &"sentry.io", Some(&"broken"))
        .unwrap();
    let has_only_linears = || {
        let gateway = bench.opened_again();
        let core = gateway.core();
        let icons = &core.parts.connectors.icons;
        assert_eq!(icons.drawn("linear.app"), Some(&drawn()));
        assert_eq!(icons.drawn("sentry.io"), None);
        assert!(core.index.icons.contains_key("linear.app"));
    };
    let database = bench.refuse("DELETE ON kept");
    has_only_linears();
    assert_eq!(rows(&bench).len(), 2, "the disk is full");
    allow(&database);
    has_only_linears();
    assert_eq!(rows(&bench), ["linear.app"]);
}

#[test]
fn an_icon_is_good_for_a_month_and_none_for_a_day() {
    let month = 30 * 24;
    let ahead = |is| Held {
        is,
        as_of_ms: now_ms() + 1000 * HOUR_MS,
    };
    let all = [
        ("new.dev", held(Some(drawn()), month - 1), false),
        ("old.dev", held(Some(drawn()), month + 1), true),
        ("none.dev", held(None, 23), false),
        ("long-none.dev", held(None, 25), true),
        ("its-clock-was-ahead.dev", ahead(None), true),
        ("so-was-this-ones.dev", ahead(Some(drawn())), true),
    ];
    let mut icons = Icons::default();
    for (site, held, _) in &all {
        icons.held.insert((*site).to_owned(), held.clone());
    }
    for (site, _, is_due) in &all {
        assert_eq!(icons.is_due(site, now_ms()), *is_due, "{site}");
    }
    assert!(icons.is_due("never.dev", now_ms()));

    let (site, now) = ("never.dev".to_owned(), now_ms());
    icons.not_before_ms.insert(site.clone(), after(now, DAY));
    assert!(!icons.is_due(&site, now));
    icons
        .not_before_ms
        .insert(site.clone(), after(now, DAY * 2));
    assert!(icons.is_due(&site, now), "the clock was ahead then");
}

#[tokio::test]
async fn a_site_that_cannot_be_reached_is_tried_again_soon_and_keeps_its_icon() {
    let bench = Bench::on(gone());
    let gateway = &bench.gateway;
    is_found(gateway, "linear.app", held(Some(drawn()), 31 * 24));
    let caller = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
    let asked = look_for_icons(gateway.clone(), caller, LookForIcons {});
    asked.await.unwrap();
    looks(gateway.clone(), "linear.app".to_owned())
        .await
        .unwrap();
    let core = gateway.core();
    let icons = &core.parts.connectors.icons;
    assert_eq!(icons.drawn("linear.app"), Some(&drawn()));
    let now = now_ms();
    assert!(!icons.is_due("linear.app", now));
    assert!(icons.is_due("linear.app", after(now, TRY_AGAIN_AFTER)));
}

#[test]
fn only_so_many_are_wanted_and_the_popular_ones_always_are() {
    let mut state = shared::State::default();
    for at in 0..100 {
        let server = json!({"type": "http", "url": format!("https://mcp{at}.acme.dev/")});
        let one = NewConnector {
            connector: ConnectorId::made_at(at),
            name: format!("One {at}"),
            server: from_value(server).unwrap(),
            used_in: shared::ProjectScope::default(),
        };
        state.show(&one, 1).unwrap();
    }
    let wanted = wanted(&state);
    assert_eq!(wanted.len(), MOST_SITES);
    assert!(popular_sites().all(|site| wanted.contains(site)));
    assert!(wanted.contains("mcp0.acme.dev"), "the first ones stay");
    assert!(!wanted.contains("mcp99.acme.dev"));
}
