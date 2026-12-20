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
    let from = From {
        version: "1.0.0",
        device: "atlas",
    };
    let mut packer = Packer::new(dialect, &from);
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
            (CACHE_WRITTEN, Said::Count(3)),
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
    assert_eq!(sentry[0], (SENTRY_CACHE_WRITTEN.to_owned(), Any::Count(3)));
    let Any::Text(said) = &sentry[1].1 else {
        panic!("{sentry:?}")
    };
    let said: Value = serde_json::from_str(said).unwrap();
    assert_eq!(said, json!([{"role": "user", "n": 1.5}]));
    assert_eq!(sentry[2].1, text("it printed"));

    let standard = of(Dialect::Standard);
    assert_eq!(standard[0].0, CACHE_WRITTEN);
    let Any::List(List { values }) = &standard[1].1 else {
        panic!("{standard:?}")
    };
    let Some(Any::Map(Map { values })) = &values[0].is else {
        panic!("{values:?}")
    };
    assert_eq!(values.len(), 2);
}

#[test]
fn a_long_turn_goes_in_parts() {
    let long = || span(vec![("said", "x".repeat(MOST_AT_ONCE / 2).into())]);
    let requests = packed(Dialect::Sentry, vec![long(), long(), long()]);
    let counts: Vec<_> = requests.iter().map(|its| spans(its).len()).collect();
    assert_eq!(counts, [1, 1, 1]);
    assert_eq!(packed(Dialect::Sentry, vec![]), []);
}
