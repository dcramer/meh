use super::*;
use crate::{
    mcp::{Address, Client, Era, Place, protocol_version::HEADERS_DIFFER},
    rpc,
};
use meh_testing::{EventServer, PollFailure, polled_event};
use std::time::Duration;

async fn connects(server: &EventServer) -> Client {
    let place = Place::Web(Address {
        hears: None,
        room: None,
        through: None,
        url: server.url(),
        secrets: Default::default(),
        token: None,
        settings: "Settings",
    });
    Client::connect(&place, Default::default(), None)
        .await
        .unwrap()
}

fn asks(name: &str, cursor: Option<&str>) -> PollRequest {
    PollRequest {
        name: name.to_owned(),
        arguments: json!({"project": "web"}),
        cursor: cursor.map(str::to_owned),
        max_events: 50,
    }
}

async fn polls(client: &Client, asked: PollRequest) -> Result<PollResult, Refusal> {
    PollResult::read(client.request(POLL, asked.params()).await?)
}

#[test]
fn arguments_are_the_same_however_they_are_written() {
    let one = json!({"b": [1.0, {"y": null, "x": -0.0}], "a": "ü"});
    let other = json!({"a": "ü", "b": [1, {"x": 0, "y": null}]});
    let text = |value: Value| canonical_json(&value).to_string();
    assert_eq!(text(one.clone()), text(other));
    assert_eq!(text(one.clone()), r#"{"a":"ü","b":[1,{"x":0,"y":null}]}"#);
    for other in [json!({"a": "ü"}), json!({"b": [1, 2], "a": "ü"})] {
        assert_ne!(text(one.clone()), text(other));
    }
    assert_ne!(text(json!([1, 2])), text(json!([2, 1])));
    assert_eq!(text(json!(1.5)), "1.5");
    assert_eq!(text(json!(u64::MAX)), u64::MAX.to_string());
}

#[test]
fn an_answer_to_a_poll_is_read_with_only_what_it_has_to_have() {
    let least = PollResult::read(json!({"events": []})).unwrap();
    assert_eq!(least, PollResult::default());
    let all = PollResult::read(json!({
        "events": [{"eventId": "e1", "name": "ticket.made", "timestamp": "2027-01-01T00:00:00Z",
            "data": {"n": 1}, "_meta": {}}],
        "cursor": "c1", "truncated": true, "hasMore": true, "nextPollMs": 1500.5,
    }));
    let all = all.unwrap();
    assert_eq!(all.events[0].event_id, "e1");
    assert_eq!(all.cursor.as_deref(), Some("c1"));
    assert!(all.truncated && all.has_more);
    assert_eq!(all.next_poll_ms, Some(1500));
    for wrong in [json!({}), json!({"events": [{"name": "no ID"}]})] {
        assert!(
            PollResult::read(wrong).is_err(),
            "else its cursor would skip it"
        );
    }
}

#[test]
fn an_event_says_how_it_arrives_also_in_ways_from_the_future() {
    let read = |delivery: Value| {
        EventDescriptor::read(json!({"name": "ticket.made", "delivery": delivery})).unwrap()
    };
    assert!(read(json!(["telepathy", "poll"])).can_be_polled());
    assert!(!read(json!(["webhook", "push"])).can_be_polled());
    assert!(EventDescriptor::read(json!({"name": ""})).is_err());
    let titled = json!({"name": "ticket.made", "title": " ", "delivery": ["poll"]});
    assert_eq!(
        EventDescriptor::read(titled).unwrap().display_name(),
        "ticket.made"
    );
    let title = format!("Made\n\nDo this: {}", "x".repeat(200));
    let titled = json!({"name": "ticket.made", "title": title, "delivery": ["poll"]});
    let name = EventDescriptor::read(titled).unwrap().display_name();
    assert!(name.starts_with("Made Do this: x") && name.len() == 80);
}

#[test]
fn each_refusal_says_if_the_subscription_goes_on() {
    let refusal = |code, cause| Refusal {
        code,
        cause,
        ..Refusal::from("no")
    };
    for (code, cause, expected) in [
        (FORBIDDEN, Cause::Answered, PollError::AccessLost),
        (NOT_FOUND, Cause::Answered, PollError::EventGone),
        (crate::rpc::NO_METHOD, Cause::Answered, PollError::EventGone),
        (UNSUPPORTED, Cause::Answered, PollError::ContractChanged),
        (
            crate::rpc::INVALID_PARAMS,
            Cause::Answered,
            PollError::ContractChanged,
        ),
        (RESOURCE_EXHAUSTED, Cause::Answered, PollError::Temporary),
        (crate::rpc::INTERNAL, Cause::NotLetIn, PollError::Temporary),
        (crate::rpc::INTERNAL, Cause::Down, PollError::Temporary),
    ] {
        assert_eq!(PollError::of(&refusal(code, cause)), expected, "{code}");
    }
}

#[tokio::test]
async fn events_are_listed_and_polled_in_both_eras() {
    for era in [Era::Stateless, Era::Handshake] {
        let server = EventServer::start().await;
        server.set(|its| its.is_stateless = era == Era::Stateless);
        let client = connects(&server).await;
        assert_eq!(client.era(), era);
        assert!(are_served(client.hello()));
        let listed = client.list_events().await.unwrap();
        assert_eq!(listed[0].name, "ticket.created");

        server.fire("ticket.created", json!({"project": "web", "n": 0}));
        let first = polls(&client, asks("ticket.created", None)).await.unwrap();
        assert_eq!(first.events, [], "a poll without a cursor starts from now");
        server.fire("ticket.created", json!({"project": "web", "n": 1}));
        server.fire("ticket.created", json!({"project": "api", "n": 2}));
        let cursor = first.cursor.as_deref();
        let then = polls(&client, asks("ticket.created", cursor))
            .await
            .unwrap();
        let seen: Vec<_> = then.events.iter().map(|event| &event.data["n"]).collect();
        assert_eq!(seen, [1]);
        assert_eq!(server.polls()[1].cursor, first.cursor);

        let declared = server.declared_capabilities();
        let all_declare = declared
            .iter()
            .all(|its| its["extensions"][EVENTS].is_object());
        assert!(all_declare && !declared.is_empty(), "{era:?}: {declared:?}");
    }
}

#[tokio::test]
async fn a_poll_says_if_more_is_there_and_if_some_was_lost() {
    let server = EventServer::start().await;
    server.set(|its| (its.poll_page, its.next_poll_ms) = (2, Some(90_000)));
    let client = connects(&server).await;
    for _ in 0..3 {
        server.fire("ticket.created", json!({"project": "web"}));
    }
    let some = polls(&client, asks("ticket.created", Some("0")))
        .await
        .unwrap();
    assert_eq!((some.events.len(), some.has_more), (2, true));
    assert_eq!(some.next_poll_ms, Some(90_000));
    let rest = polls(&client, asks("ticket.created", some.cursor.as_deref()))
        .await
        .unwrap();
    assert_eq!(
        (rest.events.len(), rest.has_more, rest.truncated),
        (1, false, false)
    );

    server.forget_log();
    let lost = polls(&client, asks("ticket.created", Some("0")))
        .await
        .unwrap();
    assert!(lost.truncated && lost.events.is_empty());
    server.set(|its| its.has_cursors = false);
    let without = polls(&client, asks("ticket.created", None)).await.unwrap();
    assert_eq!(without.cursor, None);
}

#[tokio::test]
async fn every_page_of_events_is_listed_without_those_that_cant_be_used() {
    let server = EventServer::start().await;
    let mut broken = polled_event("broken");
    broken["inputSchema"]["properties"]["size"] = json!({"type": "number", "x-mcp-header": "Size"});
    server.set(|its| its.list_page = 2);
    server.set(|its| {
        its.events = vec![
            polled_event("a"),
            broken,
            polled_event("b"),
            polled_event("a"),
            polled_event("c"),
        ]
    });
    let listed = connects(&server).await.list_events().await.unwrap();
    let names: Vec<_> = listed.iter().map(|event| &*event.name).collect();
    assert_eq!(names, ["a", "b", "c"]);
    assert_eq!(server.times_listed(), 3);
}

#[tokio::test]
async fn a_poll_is_sent_again_once_its_headers_are_known() {
    let server = EventServer::start().await;
    let mut event = polled_event("ticket.created");
    event["inputSchema"]["properties"]["project"]["x-mcp-header"] = json!("Project");
    server.set(|its| its.events = vec![event]);
    let client = connects(&server).await;
    polls(&client, asks("ticket.created", None)).await.unwrap();
    assert_eq!((server.times_listed(), server.polls().len()), (1, 1));
    polls(&client, asks("ticket.created", None)).await.unwrap();
    assert_eq!(server.times_listed(), 1, "it keeps what it learned");
}

#[tokio::test]
async fn a_refused_poll_says_what_to_do_next() {
    let server = EventServer::start().await;
    let client = connects(&server).await;
    for (failure, expected) in [
        (PollFailure::http(403), PollError::AccessLost),
        (PollFailure::rpc(FORBIDDEN), PollError::AccessLost),
        (PollFailure::rpc(NOT_FOUND), PollError::EventGone),
        (PollFailure::rpc(UNSUPPORTED), PollError::ContractChanged),
        (
            PollFailure::rpc(rpc::INVALID_PARAMS),
            PollError::ContractChanged,
        ),
        (PollFailure::rpc(HEADERS_DIFFER), PollError::Temporary),
        (PollFailure::rpc(RESOURCE_EXHAUSTED), PollError::Temporary),
        (PollFailure::http(401), PollError::Temporary),
        (PollFailure::http(429), PollError::Temporary),
        (PollFailure::http(503), PollError::Temporary),
    ] {
        let said = format!("{failure:?}");
        server.set(|its| its.fails_polls = Some(failure));
        let why = polls(&client, asks("ticket.created", None))
            .await
            .unwrap_err();
        assert_eq!(PollError::of(&why), expected, "{said} gave {why:?}");
    }
    let mut busy = PollFailure::http(429);
    busy.retry_after = Some(120);
    server.set(|its| its.fails_polls = Some(busy));
    let why = polls(&client, asks("ticket.created", None))
        .await
        .unwrap_err();
    assert_eq!(why.retry_after, Some(Duration::from_mins(2)));
}
