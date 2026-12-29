use super::*;
use crate::test_harness::acme::{Acme, package};
use meh_link::api::connectors::{Act, WayIn};
use serde_json::json;

const THINGS: &str = "https://acme.dev/things";

fn asks(acme: &Acme, url: &str) -> ReadAccount {
    ReadAccount {
        extension: acme.id,
        drawn_for: acme.drawn_for(),
        url: url.to_owned(),
        most_requests: 20,
        within_ms: 30_000,
        max_pages: None,
    }
}

async fn reads(acme: &Acme, url: &str) -> std::result::Result<AccountAnswer, String> {
    let read = meh_testing::soon(read(&acme.gateway, asks(acme, url))).await;
    match read.map_err(|error| error.to_string())? {
        AccountAnswer {
            failed: Some(why), ..
        } => Err(why),
        answered => Ok(answered),
    }
}

async fn why(acme: &Acme, url: &str) -> String {
    reads(acme, url).await.unwrap_err()
}

#[tokio::test]
async fn it_asks_with_the_word_for_that_host_and_passes_on_the_status() {
    let (acme, _bench) = Acme::opens().await;
    assert_eq!(why(&acme, THINGS).await, "sign in again");
    assert!(acme.asked().is_empty());
    acme.signs_in().await;
    let is_it = |status, json, requests| {
        Ok(AccountAnswer {
            status,
            json,
            requests,
            failed: None,
        })
    };
    acme.says(THINGS, 200, None, json!({"you": "sent access-1"}));
    let without = json!({"you": "sent •••"});
    assert_eq!(reads(&acme, THINGS).await, is_it(200, without, 1));
    for status in [302, 401, 403, 500] {
        acme.says("https://eu.acme.dev/a?b=c", status, None, "no");
        let read = reads(&acme, "https://eu.acme.dev/a?b=c").await;
        assert_eq!(read, is_it(status, Value::Null, 1));
    }
    let sent = acme.asked().into_iter();
    let sent: Vec<_> = sent.map(|it| it.authorization.unwrap()).collect();
    assert_eq!(sent[..2], ["Bearer access-1", "Acme-Bearer access-1"]);
    assert_eq!(sent.len(), 5);
}

#[tokio::test]
async fn it_says_the_id_of_who_signed_in_until_that_ends() {
    let (acme, _bench) = Acme::opens().await;
    let who = |drawn_for: String| {
        let extension = acme.id;
        let asked = GetAccountUser {
            extension,
            drawn_for,
        };
        let user = acme.gateway.with(|core| user(&core.view(), &asked));
        user.map(|it| it.user_id).map_err(|error| error.to_string())
    };
    assert_eq!(who(acme.drawn_for()).unwrap_err(), "sign in again");
    acme.has_user_id(None);
    acme.signs_in().await;
    assert_eq!(who(acme.drawn_for()), Ok(None), "it never said");
    acme.has_user_id(Some("7"));
    acme.signs_in().await;
    assert_eq!(who(acme.drawn_for()), Ok(Some("7".to_owned())));
    let before = who("the one before".to_owned()).unwrap_err();
    assert!(before.contains("changed meanwhile"), "{before}");
}

#[tokio::test]
async fn a_page_reads_its_account_without_settings() {
    let (acme, _bench) = Acme::opens().await;
    let only_a_page = |page: Value| {
        package(|its| {
            its["settings"] = Value::Null;
            its["page"] = page;
        })
    };
    acme.keeps(only_a_page(json!({"name": "Things", "of": "account"})));
    acme.signs_in().await;
    acme.says(THINGS, 200, None, json!([1]));
    assert_eq!(reads(&acme, THINGS).await.unwrap().json, json!([1]));
    acme.keeps(only_a_page(json!({"name": "Things"})));
    let why = why(&acme, THINGS).await;
    assert!(why.contains("nothing in it reads an account"), "{why}");
}

#[tokio::test]
async fn it_goes_to_the_hosts_of_the_account_and_nowhere_else() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in().await;
    for url in [
        "https://evil.dev/",
        "https://deep.eu.acme.dev/",
        "https://evilacme.dev/",
        "http://acme.dev/",
        "https://acme.dev:8443/",
        "https://you@acme.dev/",
        "https://acme.dev@evil.dev/",
        "https://127.0.0.1/",
        "file:///etc/passwd",
    ] {
        let why = why(&acme, url).await;
        assert!(why.contains("isn't one of the hosts"), "{url}: {why}");
    }
    assert!(why(&acme, "/things").await.contains("isn't an address"));
    assert!(acme.asked().is_empty());
}

#[tokio::test]
async fn it_never_reads_from_the_host_of_its_own_server() {
    let (acme, _bench) = Acme::opens().await;
    let mut its = package(|_| ());
    let server = json!({"type": "http", "url": "https://eu.acme.dev/mcp"});
    let servers = json!({"mcpServers": {"acme": server}}).to_string();
    its.files.insert("mcp.json".to_owned(), servers.into());
    acme.keeps(its);
    acme.signs_in().await;
    let next = "<https://eu.acme.dev/2>; rel=\"next\"";
    acme.says(THINGS, 200, Some(next), json!([1]));
    acme.asked();
    for url in ["https://eu.acme.dev/a", THINGS] {
        let why = why(&acme, url).await;
        assert!(why.contains("only for its server's tools"), "{why}");
    }
    let asked = acme.asked().into_iter().map(|it| it.url);
    let asked: Vec<_> = asked.filter(|url| !url.ends_with("/mcp")).collect();
    assert_eq!(asked, [THINGS]);
}

#[tokio::test]
async fn a_list_comes_with_every_page_on_the_accounts_hosts() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in().await;
    let next = |to: &str| format!("<{to}>; rel=\"next\"; results=\"true\"");
    let page = |at: usize| format!("{THINGS}?page={at}");
    acme.says(THINGS, 200, Some(&next(&page(2))), json!([1]));
    acme.says(&page(2), 200, Some(&next(&page(3))), json!([2]));
    acme.says(&page(3), 200, None, json!([3]));
    let read = reads(&acme, THINGS).await.unwrap();
    assert_eq!((read.json, read.requests), (json!([1, 2, 3]), 3));

    acme.says(&page(3), 503, None, "");
    let read = reads(&acme, THINGS).await.unwrap();
    assert_eq!(
        (read.status, read.json),
        (503, Value::Null),
        "half isn't all"
    );

    acme.asked();
    let in_europe = "https://eu.acme.dev/3";
    acme.says(&page(2), 200, Some(&next(in_europe)), json!([2]));
    acme.says(in_europe, 200, Some(&next(&page(4))), json!([3]));
    acme.says(&page(4), 200, None, json!([4]));
    let read = reads(&acme, THINGS).await.unwrap();
    assert_eq!((read.json, read.requests), (json!([1, 2, 3, 4]), 4));
    let sent = acme.asked().into_iter().map(|it| it.authorization.unwrap());
    let its = "Bearer access-1";
    let europes = "Acme-Bearer access-1";
    assert_eq!(sent.collect::<Vec<_>>(), [its, its, europes, its]);

    for elsewhere in [
        "https://evil.dev/3",
        "https://deep.eu.acme.dev/3",
        "http://acme.dev/3",
        "https://acme.dev:8443/3",
    ] {
        acme.says(&page(2), 200, Some(&next(elsewhere)), json!([2]));
        let why = why(&acme, THINGS).await;
        assert!(why.contains("isn't one of the hosts"), "{elsewhere}: {why}");
        assert_eq!(acme.asked().len(), 2, "{elsewhere}");
    }

    acme.says(THINGS, 200, Some(&next(THINGS)), json!([1]));
    let endless = why(&acme, THINGS).await;
    assert!(endless.contains("more than meh reads at once"), "{endless}");
    assert_eq!(acme.asked().len(), 20);
}

#[tokio::test]
async fn max_pages_caps_paginated_reads_cleanly_while_respecting_request_budget() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in().await;
    let next = |to: &str| format!("<{to}>; rel=\"next\"; results=\"true\"");
    let page = |at: usize| format!("{THINGS}?page={at}");
    acme.says(THINGS, 200, Some(&next(&page(2))), json!([1]));
    acme.says(&page(2), 200, Some(&next(&page(3))), json!([2]));
    acme.says(&page(3), 200, Some(&next(&page(4))), json!([3]));
    acme.says(&page(4), 200, None, json!([4]));

    let one = read(
        &acme.gateway,
        ReadAccount {
            most_requests: 5,
            max_pages: Some(1),
            ..asks(&acme, THINGS)
        },
    )
    .await
    .unwrap();
    assert_eq!(one.failed, None);
    assert_eq!((one.status, one.json, one.requests), (200, json!([1]), 1));
    assert_eq!(acme.asked().len(), 1);

    let two = read(
        &acme.gateway,
        ReadAccount {
            most_requests: 5,
            max_pages: Some(2),
            ..asks(&acme, THINGS)
        },
    )
    .await
    .unwrap();
    assert_eq!(two.failed, None);
    assert_eq!(
        (two.status, two.json, two.requests),
        (200, json!([1, 2]), 2)
    );
    assert_eq!(acme.asked().len(), 2);

    let over_budget = read(
        &acme.gateway,
        ReadAccount {
            most_requests: 2,
            max_pages: Some(5),
            ..asks(&acme, THINGS)
        },
    )
    .await
    .unwrap();
    assert!(
        over_budget
            .failed
            .as_deref()
            .is_some_and(|why| why.contains("more than meh reads at once")),
        "{over_budget:?}"
    );
    assert_eq!(over_budget.requests, 2);
    assert_eq!(acme.asked().len(), 2);

    let zero = read(
        &acme.gateway,
        ReadAccount {
            max_pages: Some(0),
            ..asks(&acme, THINGS)
        },
    )
    .await
    .unwrap_err();
    assert!(zero.to_string().contains("max_pages"), "{zero}");
}

#[tokio::test]
async fn an_answer_that_isnt_json_or_is_too_large_is_refused() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in().await;
    acme.says(THINGS, 200, None, "<html>");
    assert!(why(&acme, THINGS).await.contains("something else"));
    let next = format!("<{THINGS}?page=2>; rel=\"next\"");
    let large = json!(["x".repeat(LARGEST_ANSWER / 2)]);
    acme.says(THINGS, 200, Some(&next), &large);
    acme.says(&format!("{THINGS}?page=2"), 200, None, large);
    assert!(why(&acme, THINGS).await.contains("more than 2 MB"));
}

#[tokio::test]
async fn it_reads_nothing_for_one_thats_off_has_no_settings_or_went_meanwhile() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in().await;
    acme.says(THINGS, 200, None, json!([]));
    acme.turned(false);
    assert_eq!(why(&acme, THINGS).await, "it was removed");
    acme.turned(true);
    acme.signs_in().await;
    reads(&acme, THINGS).await.unwrap();

    acme.keeps(package(|its| its["settings"] = Value::Null));
    assert!(why(&acme, THINGS).await.contains("nothing in it reads"));
    acme.keeps(package(|_| ()));
    acme.asked();
    acme.holds_its_answers();
    let gateway = acme.gateway.clone();
    let asked = asks(&acme, THINGS);
    let reading = tokio::spawn(async move { read(&gateway, asked).await });
    acme.is_asked().await;
    acme.signs_out().await;
    acme.answers_again();
    let read_by_then = meh_testing::soon(reading).await.unwrap().unwrap();
    assert_eq!(read_by_then.failed.as_deref(), Some("sign in again"));
    acme.removes();
    acme.asked();
    let gone = read(&acme.gateway, asks(&acme, THINGS)).await.unwrap();
    assert!(gone.failed.is_some() && acme.asked().is_empty());
}

#[tokio::test]
async fn whats_read_for_one_sign_in_isnt_mixed_with_the_next() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in().await;
    let next = format!("<{THINGS}?page=2>; rel=\"next\"");
    acme.says(THINGS, 200, Some(&next), json!([1]));
    acme.says(&format!("{THINGS}?page=2"), 200, None, json!([2]));
    let asked = asks(&acme, THINGS);
    acme.holds_its_answers();
    let reading = tokio::spawn({
        let (gateway, asked) = (acme.gateway.clone(), asked.clone());
        async move { read(&gateway, asked).await }
    });
    acme.is_asked().await;
    acme.signs_in().await;
    acme.answers_again();
    let read_by_then = meh_testing::soon(reading).await.unwrap().unwrap();
    let why = read_by_then.failed.unwrap();
    assert!(why.contains("changed meanwhile"), "{why}");
    assert_eq!(read_by_then.requests, 1);

    acme.asked();
    let late = read(&acme.gateway, asked).await.unwrap();
    assert!(late.failed.unwrap().contains("changed meanwhile"));
    assert!(acme.asked().is_empty());
}

#[tokio::test]
async fn what_fails_says_how_often_it_asked_and_ends_in_time() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in().await;
    let next = format!("<{THINGS}?page=2>; rel=\"next\"");
    acme.says(THINGS, 200, Some(&next), json!([1]));
    acme.says(&format!("{THINGS}?page=2"), 200, None, "<html>");
    let failed = read(&acme.gateway, asks(&acme, THINGS)).await.unwrap();
    assert_eq!(failed.requests, 2);
    assert!(failed.failed.unwrap().contains("something else"));

    acme.holds_its_answers();
    let asked = ReadAccount {
        within_ms: 50,
        ..asks(&acme, THINGS)
    };
    let slow = meh_testing::soon(read(&acme.gateway, asked)).await.unwrap();
    assert_eq!(slow.failed.as_deref(), Some("acme.dev took too long"));
    assert_eq!(slow.requests, 1);
}

#[tokio::test]
async fn a_page_that_isnt_let_in_says_so_and_can_still_read_until_it_is() {
    let (acme, _bench) = Acme::opens().await;
    acme.signs_in().await;
    let asks_for_a_sign_in = || {
        let its = &acme.gateway.index().services[acme.id.as_str()];
        assert!(matches!(its.way_in, WayIn::SignedIn { .. }));
        its.can.contains(&Act::SignIn)
    };
    for (status, asks) in [(403, false), (401, true), (404, true), (200, false)] {
        acme.says(THINGS, status, None, "{}");
        let read = read(&acme.gateway, self::asks(&acme, THINGS))
            .await
            .unwrap();
        assert_eq!((read.status, asks_for_a_sign_in()), (status, asks));
    }
}
