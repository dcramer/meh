use super::*;
use meh_link::api::views::WaitForViews;
use meh_proto::event::EventKind;
use std::slice::from_ref;

fn reads() -> Desk {
    let desk = Desk::with(toy(&json!({"scopes": {"read": true}}), READS));
    desk.has("a", "one");
    desk
}

#[tokio::test]
async fn a_file_that_changes_ends_the_wait_and_only_for_what_read_it() {
    let desk = reads();
    let looked = desk.looks().await.unwrap();
    let toy = desk.panel(TOY, &looked);
    let changes = desk.the_tabs(desk.on_the_phone(), Some("changes")).await;
    let on_screen = [changes, toy.clone()];
    let waits = [desk.on_the_phone(), desk.on_the_laptop()].map(|by| desk.begins(by, &on_screen));
    meh_testing::comes_to_rest().await;
    desk.has("a", "two");
    for waited in waits {
        assert_eq!(meh_testing::soon(waited).await.unwrap().unwrap(), [1]);
    }
    let read_it = desk.there.lock().unwrap().watching;
    assert_eq!(read_it, 2, "one for each view, however many apps show it");
    assert_eq!(desk.waits(desk.on_the_phone(), &[toy]).await.unwrap(), [0]);
    let again = desk.looks().await.unwrap();
    assert!(says(again).contains("two"));
}

#[tokio::test]
async fn what_it_was_given_ends_the_wait_and_other_things_dont() {
    let desk = Desk::with(toy(
        &json!({"scopes": {"say": true}}),
        "render(thread) { return ui.text(thread.title); }",
    ));
    let toy = desk.panel(TOY, &desk.looks().await.unwrap());
    let phone = || desk.on_the_phone();
    assert!(desk.still_waits(phone(), from_ref(&toy)).await);
    desk.goes_on([EventKind::TurnStarted]);
    assert!(desk.still_waits(phone(), from_ref(&toy)).await);
    let waited = desk.begins(phone(), &[toy]);
    meh_testing::comes_to_rest().await;
    let title = "Another".to_owned();
    desk.goes_on([EventKind::Renamed { title }]);
    let waited = meh_testing::soon(waited).await.unwrap();
    assert_eq!(waited.unwrap(), [0]);
    let toy = desk.panel(TOY, &desk.looks().await.unwrap());
    let its = json!({});
    let new = super::toy(&its, "render() { return ui.text(\"New\"); }");
    desk.keeps(new);
    assert_eq!(desk.waits(phone(), &[toy]).await.unwrap(), [0]);
}

#[tokio::test]
async fn mehs_own_is_looked_at_again_while_the_agent_works_but_not_all_the_time() {
    let desk = reads();
    let laptop = || desk.on_the_laptop();
    let looked = desk.looks_by(laptop(), PULL_REQUEST_PANEL, Value::Null);
    let own = desk.panel(PULL_REQUEST_PANEL, &looked.await.unwrap());
    assert!(
        desk.waits(desk.on_the_phone(), from_ref(&own))
            .await
            .is_err()
    );
    desk.goes_on([EventKind::TurnStarted]);
    let waited = desk.begins(laptop(), &[own]);
    meh_testing::lives_through(Duration::from_secs(1)).await;
    assert!(!waited.is_finished());
    let waited = meh_testing::quickly(waited).await.unwrap();
    assert_eq!(waited.unwrap(), [0]);
}

#[tokio::test]
async fn while_the_device_is_away_nothing_is_different_and_then_what_is() {
    let desk = reads();
    let toy = desk.panel(TOY, &desk.looks().await.unwrap());
    let phone = || desk.on_the_phone();
    let tabs = desk.the_tabs(phone(), None).await;
    desk.gateway.unlink(desk.worker.0, desk.worker.1);
    desk.has("a", "two");
    assert!(desk.still_waits(phone(), from_ref(&toy)).await);
    assert_eq!(desk.waits(phone(), &[toy, tabs]).await.unwrap(), [1]);
    let away = desk.the_tabs(phone(), None).await;
    assert!(desk.still_waits(phone(), from_ref(&away)).await);
    let _back = desk.gateway.link(desk.worker.0);
    assert_eq!(desk.waits(phone(), &[away]).await.unwrap(), [0]);
}

#[tokio::test]
async fn one_it_doesnt_know_is_different_at_once_and_too_many_are_refused() {
    let desk = reads();
    let looked = desk.looks().await.unwrap();
    let unknown = Looked {
        as_of: "older".to_owned(),
        ..looked.clone()
    };
    let on_screen = [desk.panel(TOY, &looked), desk.panel(TOY, &unknown)];
    let phone = || desk.on_the_phone();
    assert_eq!(desk.waits(phone(), &on_screen).await.unwrap(), [1]);
    let many = vec![on_screen[0].clone(); WaitForViews::MOST_AT_ONCE + 1];
    assert!(desk.waits(phone(), &many).await.is_err());
    let removed = Change::RemoveExtension {
        extension: TOY.to_owned(),
    };
    desk.gateway.set(removed).unwrap();
    assert_eq!(desk.waits(phone(), &on_screen[..1]).await.unwrap(), [0]);
}
