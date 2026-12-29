use super::*;
use meh_daemon_common::secrets::heard;
use meh_link::api::connectors::{Act, WayIn};

const LET_IN: bool = true;
const REFUSED: bool = false;

impl Office {
    fn hears(&self, number: usize, is_let_in: bool) {
        let gateway = &self.bench.gateway;
        let says = gateway
            .with(|core| hears(&core.view(), connector().into()))
            .unwrap();
        says(heard(&format!("access-{number}"), is_let_in));
    }

    fn asks_for_a_sign_in(&self) -> bool {
        let its = self.bench.gateway.index().connectors[&connector()].clone();
        matches!(its.way_in, WayIn::SignedIn { .. }) && its.can.contains(&Act::SignIn)
    }

    async fn until_it_asks(&self) {
        let asks = async || self.asks_for_a_sign_in();
        meh_testing::until(asks, |asks| *asks).await;
    }

    async fn until_renewed(&self) {
        meh_testing::soon(until_renewed(&self.bench.gateway, connector().into())).await;
    }
}

#[tokio::test]
async fn a_refused_token_is_renewed_once_and_whoever_asks_meanwhile_waits() {
    let office = Office::new().await;
    office.holds(office.service.session(7, in_an_hour(), true));
    office.service.seen.lock().unwrap().lasts = 60 * 60;
    let held = office.service.may_answer.clone();
    held.forget_permits(1000);
    let _works = office.works();
    office.hears(7, REFUSED);
    let gateway = office.bench.gateway.clone();
    let waits = tokio::spawn(async move { until_renewed(&gateway, connector().into()).await });
    meh_testing::until(async || office.renewals(), |all| !all.is_empty()).await;
    office.hears(7, REFUSED);
    meh_testing::comes_to_rest().await;
    assert!(!waits.is_finished() && !office.asks_for_a_sign_in());
    held.add_permits(1000);
    meh_testing::soon(waits).await.unwrap();
    assert_eq!(office.lent().as_deref(), Some("access-1"));
    office.hears(7, REFUSED);
    assert!(!office.asks_for_a_sign_in(), "that's the one from before");

    office.hears(1, REFUSED);
    assert!(office.asks_for_a_sign_in());
    office.until_renewed().await;
    assert_eq!(office.renewals(), ["refresh-7"], "it doesn't go round");
    assert_eq!(
        office.lent().as_deref(),
        Some("access-1"),
        "it's still sent"
    );
    office.hears(7, LET_IN);
    assert!(office.asks_for_a_sign_in());
    office.hears(1, LET_IN);
    assert!(!office.asks_for_a_sign_in());
    office.hears(1, REFUSED);
    assert!(!office.asks_for_a_sign_in(), "it's about what was asked");
}

#[tokio::test]
async fn a_server_that_cant_read_who_meh_is_right_now_is_asked_again() {
    let office = Office::new().await;
    let session = |client| office.service.session_of(client, 7, in_an_hour(), true);
    office.holds(session(PUBLISHED_AT));
    let grants = |grants| office.service.seen.lock().unwrap().grants = grants;
    grants(Grants::Refuses("invalid_client"));
    let _works = office.works();
    office.hears(7, REFUSED);
    office.until_renewed().await;
    assert_eq!(office.renewals(), ["refresh-7"]);
    assert!(!office.asks_for_a_sign_in());

    grants(Grants::Another);
    meh_testing::soon(renew_now(&office.bench.gateway)).await;
    assert_eq!(office.renewals(), ["refresh-7", "refresh-7"]);
    assert_eq!(office.lent().as_deref(), Some("access-2"));
    assert!(!office.asks_for_a_sign_in());
}

#[tokio::test]
async fn one_that_cant_be_renewed_stays_and_asks_for_a_sign_in() {
    let office = Office::new().await;
    office.holds(office.service.session(0, in_an_hour(), false));
    let _works = office.works();
    office.hears(0, REFUSED);
    assert!(office.asks_for_a_sign_in());
    assert_eq!(office.lent().as_deref(), Some("access-0"));
    office.signs_in().await;
    assert!(!office.asks_for_a_sign_in());
    office.hears(1, LET_IN);
    office.signs_out().await;
    office.holds(office.service.session(2, in_an_hour(), false));
    office.hears(2, REFUSED);
    assert!(
        office.asks_for_a_sign_in(),
        "nothing's left of the last one"
    );
}

#[tokio::test]
async fn a_renewal_that_doesnt_help_asks_for_a_sign_in_and_keeps_the_token() {
    let refuses = ["invalid_client", "unknown_to_meh"].map(Grants::Refuses);
    for how in refuses.into_iter().chain([Grants::TheSame]) {
        let office = Office::new().await;
        office.service.seen.lock().unwrap().grants = how;
        office.holds(office.service.session(3, in_an_hour(), true));
        let _works = office.works();
        office.hears(3, REFUSED);
        office.until_it_asks().await;
        assert_eq!(office.lent().as_deref(), Some("access-3"));
        assert_eq!(office.renewals().len(), 1);
    }
}

#[tokio::test]
async fn one_thats_over_is_over_and_one_nobody_answers_for_is_still_used() {
    let office = Office::new().await;
    office.service.seen.lock().unwrap().grants = Grants::Refuses("invalid_grant");
    office.holds(office.service.session(3, in_an_hour(), true));
    let _works = office.works();
    office.hears(3, REFUSED);
    let is_over = |way: &WayIn| matches!(way, WayIn::Expired { .. });
    meh_testing::until(async || office.way_in(), is_over).await;
    assert_eq!(office.lent(), None);

    let office = Office::new().await;
    office.service.seen.lock().unwrap().is_down = true;
    office.holds(office.service.session(3, in_an_hour(), true));
    let _works = office.works();
    office.hears(3, REFUSED);
    office.until_renewed().await;
    office.until_renewed().await;
    assert_eq!(office.renewals().len(), 1, "it's tried again later");
    assert_eq!(office.lent().as_deref(), Some("access-3"));
    assert!(!office.asks_for_a_sign_in());
}

#[tokio::test]
async fn nobody_waits_for_a_renewal_thats_held_on_trial() {
    let office = Office::new().await;
    office.holds(office.service.session(3, in_an_hour(), true));
    let on_trial = office.bench.gateway.holds_what_cant_go_back();
    let _works = office.works();
    office.hears(3, REFUSED);
    office.until_renewed().await;
    assert_eq!(office.renewals(), Vec::<String>::new());
    drop(on_trial);
    meh_testing::until(async || office.renewals(), |all| all == &["refresh-3"]).await;

    let office = Office::new().await;
    office.holds(office.service.session(4, now_ms() - 1, true));
    let on_trial = office.bench.gateway.holds_what_cant_go_back();
    let _works = office.works();
    office.until_renewed().await;
    assert_eq!(office.renewals(), Vec::<String>::new(), "it's over already");
    drop(on_trial);
    meh_testing::until(async || office.renewals(), |all| all == &["refresh-4"]).await;
}

#[tokio::test]
async fn one_thats_refused_isnt_asked_for_sooner_and_is_fine_once_its_renewed() {
    let office = Office::new().await;
    let grants = |grants| office.service.seen.lock().unwrap().grants = grants;
    grants(Grants::Refuses("unknown_to_meh"));
    office.holds(office.service.session(3, now_ms() + 60_000, true));
    let _works = office.works();
    meh_testing::until(async || office.renewals(), |all| !all.is_empty()).await;
    meh_testing::comes_to_rest().await;
    let before = office.renewals().len();
    office.hears(3, REFUSED);
    assert!(office.asks_for_a_sign_in());
    office.until_renewed().await;
    assert_eq!(office.renewals().len(), before);

    grants(Grants::Another);
    let database = office.bench.refuse("INSERT ON secrets");
    let gateway = &office.bench.gateway;
    meh_testing::soon(renew_now(gateway)).await;
    assert_eq!(office.lent().as_deref(), Some("access-3"));
    assert!(office.asks_for_a_sign_in(), "the new one isn't saved yet");
    allow(&database);
    keep_unsaved(gateway).unwrap();
    assert_ne!(office.lent().as_deref(), Some("access-3"));
    assert!(!office.asks_for_a_sign_in());
}

#[tokio::test]
async fn what_becomes_of_the_sign_in_before_says_nothing_about_this_one() {
    let office = Office::new().await;
    let (gateway, whose) = (&office.bench.gateway, connector().into());
    let [before, now] = [3, 4].map(|number| office.service.session(number, now_ms() - 1, true));
    office.holds(now.clone());
    let [before, now] = [before, now].map(Secret::new);
    let refused = || {
        let mut core = gateway.core();
        auth_feedback::was_refused(&core.view(), whose, &now)
    };
    auth_feedback::wasnt_renewed(gateway, whose, &before);
    assert!(!refused());
    auth_feedback::wasnt_renewed(gateway, whose, &now);
    assert!(refused());
    auth_feedback::wasnt_renewed(gateway, whose, &before);
    assert!(refused());
}

#[tokio::test]
async fn one_whose_renewal_is_refused_says_so_once_its_over_and_is_asked_for_less_and_less() {
    let office = Office::new().await;
    let grants = |grants| office.service.seen.lock().unwrap().grants = grants;
    grants(Grants::Refuses("unknown_to_meh"));
    office.holds(office.service.session(3, now_ms() + 60_000, true));
    let _works = office.works();
    meh_testing::until(async || office.renewals(), |all| !all.is_empty()).await;
    meh_testing::comes_to_rest().await;
    assert_eq!(office.lent().as_deref(), Some("access-3"));
    assert!(!office.asks_for_a_sign_in(), "it still works for a minute");

    office.holds(office.service.session(4, now_ms() - 1, true));
    let over = |way: &WayIn| matches!(way, WayIn::Expired { .. });
    assert!(!over(&office.way_in()), "that's another one");
    meh_testing::soon(renew_now(&office.bench.gateway)).await;
    meh_testing::until(async || office.way_in(), over).await;
    let before = office.renewals().len();
    for _ in 0..5 {
        office.until_renewed().await;
    }
    assert_eq!(office.renewals().len(), before);

    grants(Grants::Another);
    meh_testing::soon(renew_now(&office.bench.gateway)).await;
    assert!(matches!(office.way_in(), WayIn::SignedIn { .. }));
    assert!(!office.asks_for_a_sign_in());
}
