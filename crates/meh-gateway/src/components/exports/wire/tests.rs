use super::super::span::{COST, USAGE_OF};
use super::super::turn::tests::priced_traces;
use super::*;
use serde_json::json;

fn span(about: Vec<(&'static str, Said)>) -> Span {
    Span {
        trace: [1; 16],
        id: [2; 8],
        parent: None,
        name: "chat big".into(),
        kind: Kind::Client,
        start_ms: 5,
        end_ms: 7,
        about,
        failed: None,
        links: vec![],
    }
}

fn packed(dialect: Dialect, spans: Vec<Span>) -> Vec<Request> {
    let mut packer = Packer::new(dialect, "atlas");
    let full = packer.takes(spans);
    let all = full.into_iter().chain(packer.packs());
    all.map(|pack| Request::decode(&*pack).unwrap()).collect()
}

fn spans(request: &Request) -> &[WireSpan] {
    &request.resources[0].scopes[0].spans
}

#[test]
fn each_receiver_gets_what_it_can_read() {
    let about = || {
        vec![
            ("gen_ai.usage.cache_creation.input_tokens", Said::Count(3)),
            (COST, Said::Amount(1.5)),
            ("said", json!([{"role": "user", "n": 1.5}]).into()),
            ("result", json!({"value": "it printed"}).into()),
        ]
    };
    let of = |dialect| {
        let requests = packed(dialect, vec![span(about())]);
        let [request] = &requests[..] else {
            panic!("{requests:?}")
        };
        let [span] = spans(request) else {
            panic!("{request:?}")
        };
        assert_eq!((span.start, span.end, span.kind), (5_000_000, 7_000_000, 3));
        let about = span.attributes.iter().map(|its| {
            let is = its.value.as_ref().unwrap().is.clone();
            (its.key.clone(), is.unwrap())
        });
        about.collect::<Vec<_>>()
    };
    let sentry = of(Dialect::Sentry);
    let text = |text: &str| Any::Text(text.to_owned());
    assert_eq!(
        sentry[0],
        (
            "gen_ai.usage.cache_creation.input_tokens".to_owned(),
            Any::Count(3)
        )
    );
    assert_eq!(
        sentry[1],
        ("gen_ai.cost.total_tokens".to_owned(), Any::Amount(1.5))
    );
    let Any::Text(said) = &sentry[2].1 else {
        panic!("{sentry:?}")
    };
    let said: Value = serde_json::from_str(said).unwrap();
    assert_eq!(said, json!([{"role": "user", "n": 1.5}]));
    assert_eq!(sentry[3].1, text("it printed"));
    assert_eq!(sentry[4], (SENTRY_RELEASE.to_owned(), text(&release())));

    let standard = of(Dialect::Standard);
    let names: Vec<_> = standard.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "gen_ai.usage.cache_creation.input_tokens",
            "meh.cost_usd",
            "said",
            "result"
        ]
    );
    let Any::List(List { values }) = &standard[2].1 else {
        panic!("{standard:?}")
    };
    let Some(Any::Map(Map { values })) = &values[0].is else {
        panic!("{values:?}")
    };
    assert_eq!(values.len(), 2);
}

#[test]
fn it_says_which_meh_sent_it() {
    for dialect in [Dialect::Standard, Dialect::Sentry] {
        let requests = packed(dialect, vec![span(vec![])]);
        let resource = requests[0].resources[0].resource.as_ref().unwrap();
        let said = |name: &str| {
            let its = resource.attributes.iter().find(|its| its.key == name);
            its.and_then(|its| its.value.clone()?.is)
        };
        let text = |text: &str| Some(Any::Text(text.to_owned()));
        assert_eq!(said("service.version"), text(VERSION));
        assert_eq!(said("deployment.environment.name"), text("development"));
        assert_eq!(said("host.name"), text("atlas"));
    }
}

#[test]
fn every_attribute_is_unique_and_canonical_in_both_dialects() {
    for turn in priced_traces() {
        for dialect in [Dialect::Standard, Dialect::Sentry] {
            let requests = packed(dialect, turn.clone());
            let all: Vec<_> = requests
                .iter()
                .flat_map(|request| spans(request).iter())
                .collect();
            assert!(!all.is_empty());
            for span in &all {
                let mut keys: Vec<_> = span.attributes.iter().map(|kv| kv.key.clone()).collect();
                let count = keys.len();
                keys.sort();
                keys.dedup();
                assert_eq!(
                    keys.len(),
                    count,
                    "duplicate attribute in {dialect:?}: {span:?}"
                );
            }
            let names: Vec<_> = all
                .iter()
                .flat_map(|span| span.attributes.iter())
                .map(|kv| kv.key.as_str())
                .collect();
            let cost = match dialect {
                Dialect::Standard => "meh.cost_usd",
                Dialect::Sentry => "gen_ai.cost.total_tokens",
            };
            assert!(names.contains(&cost), "{dialect:?} has no {cost}");
            let other = match dialect {
                Dialect::Standard => "gen_ai.cost.total_tokens",
                Dialect::Sentry => "meh.cost_usd",
            };
            assert!(!names.contains(&other), "{dialect:?} has {other}");
            assert!(
                names.contains(&"gen_ai.usage.cache_creation.input_tokens"),
                "{dialect:?} has no canonical cache write attribute"
            );
            assert!(
                !names.contains(&"gen_ai.usage.cache_write.input_tokens"),
                "{dialect:?} has the old cache write attribute"
            );
        }
    }
}

#[test]
fn kept_cost_and_usage_of_are_the_only_attributes_on_a_response_span() {
    let traces = priced_traces();
    let response = traces[0]
        .iter()
        .find(|span| span.said(USAGE_OF) == Some(&Said::from("response")))
        .unwrap();
    assert_eq!(
        response
            .about
            .iter()
            .filter(|(key, _)| *key == COST)
            .count(),
        1
    );
}

#[test]
fn a_long_turn_goes_in_parts() {
    let long = || span(vec![("said", "x".repeat(MOST_AT_ONCE / 2).into())]);
    let requests = packed(Dialect::Sentry, vec![long(), long(), long()]);
    let counts: Vec<_> = requests.iter().map(|its| spans(its).len()).collect();
    assert_eq!(counts, [1, 1, 1]);
    assert_eq!(packed(Dialect::Sentry, vec![]), []);
}
