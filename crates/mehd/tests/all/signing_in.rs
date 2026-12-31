use crate::asks::{Asks, change};
use crate::place::{Place, Said, is_signed_in, now_ms};
use meh_proto::{
    id::ProfileId,
    profile::{Account, Harness},
    thread::{Mark, Summary},
};
use serde_json::json;

fn danas_profile() -> Asks {
    Asks::Profile {
        id: ProfileId::made_at(now_ms()),
        harness: Harness::ClaudeCode,
        account: Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: Some("max".into()),
            organization: None,
        },
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_or_out_outside_meh_is_noticed() {
    let place = Place::new();
    let signed_out = place.folder.join("home/signed-out");
    let about_the_account = place.claudes_folder().join(".claude.json");
    std::fs::write(&signed_out, "").unwrap();
    let mut place = place.start_as_a_gateway().await;
    let (client, _) = place.client("app").await;
    place.person = Some(client.clone());
    change(&client, [danas_profile()]).await;
    let heard = async || {
        let heard = std::fs::read_to_string(place.folder.join("home/heard"));
        heard.unwrap_or_default()
    };
    let has_asked = |heard: &String| heard.contains(r#""method":"inspect""#);
    meh_testing::until(heard, has_asked).await;
    let says = |words: &'static str| move |said: &Said| said.out.contains(words);
    place
        .until("meh doctor", says(", with no sign-in of its own"))
        .await;
    assert!(!is_signed_in(&place.index().await));

    std::fs::remove_file(&signed_out).unwrap();
    let account = json!({"oauthAccount": {"accountUuid": "dana"}});
    std::fs::write(&about_the_account, account.to_string()).unwrap();
    place.until_index(is_signed_in).await;
    place
        .until("meh doctor", says("(Claude Code), signed in\n"))
        .await;

    std::fs::write(&signed_out, "").unwrap();
    std::fs::write(&about_the_account, "{}").unwrap();
    place.until_index(|index| !is_signed_in(index)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_in_while_an_agent_is_asked_and_out_again_is_noticed() {
    let place = Place::new();
    let holds_inspect = place.folder.join("home/holds-inspect");
    let signed_out = place.folder.join("home/signed-out");
    let about_the_account = place.claudes_folder().join(".claude.json");
    std::fs::write(&signed_out, "").unwrap();
    let mut place = place.start_as_a_gateway().await;
    let (client, _) = place.client("app").await;
    place.person = Some(client.clone());
    change(&client, [danas_profile()]).await;
    let says = |words: &'static str| move |said: &Said| said.out.contains(words);
    place
        .until("meh doctor", says(", with no sign-in of its own"))
        .await;

    let is_of = |who: &str| {
        let account = json!({"oauthAccount": {"accountUuid": who}});
        std::fs::write(&about_the_account, account.to_string()).unwrap();
    };
    let times_asked = async || {
        let heard = std::fs::read_to_string(place.folder.join("home/heard"));
        let heard = heard.unwrap_or_default();
        heard.matches(r#""method":"inspect""#).count()
    };
    std::fs::write(&holds_inspect, "").unwrap();
    let before = times_asked().await;
    is_of("nobody");
    meh_testing::until(times_asked, |now| *now > before).await;

    is_of("dana");
    std::fs::remove_file(&signed_out).unwrap();
    std::fs::remove_file(&holds_inspect).unwrap();
    place.until_index(is_signed_in).await;
    std::fs::write(&signed_out, "").unwrap();
    is_of("nobody");
    place.until_index(|index| !is_signed_in(index)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_where_nobody_is_signed_in_waits_for_that_and_starts_by_itself() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let signed_out = place.folder.join("home/signed-out");
    let about_the_account = place.claudes_folder().join(".claude.json");
    std::fs::write(&signed_out, "").unwrap();
    let account = json!({"oauthAccount": {"accountUuid": "nobody"}});
    std::fs::write(&about_the_account, account.to_string()).unwrap();
    place.until_index(|index| !is_signed_in(index)).await;

    let thread = place.start_a_thread("Look around", "Look around").await;
    let asks = |its: &Summary| its.sign_in.is_some();
    let waiting = place.until_thread(thread, asks).await;
    assert_eq!(waiting.mark(), Mark::NeedsYou);
    assert_eq!(waiting.sign_in.unwrap(), "Sign in to Claude on atlas");

    std::fs::remove_file(&signed_out).unwrap();
    std::fs::write(&about_the_account, "{}").unwrap();
    let runs = |its: &Summary| its.now().is_running() && its.sign_in.is_none();
    place.until_thread(thread, runs).await;
    let heard = std::fs::read_to_string(place.folder.join("home/heard")).unwrap();
    assert!(heard.contains("Look around"), "{heard}");
}
