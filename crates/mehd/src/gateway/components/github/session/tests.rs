use super::*;
use crate::gateway::{
    bench::{Bench, allow, project},
    components::github::tests::{HOUR, Pretend, is_signed_in, session, shows_no_token},
    http,
    shared::access::Moving,
};
use axum::{body::Body, http::Request};
use meh_link::api::{endpoint, moving::SendGateway};
use meh_proto::id::{DeviceId, ProjectId};
use std::task::{Context, Waker};
use tower_service::Service;

const REDIRECT: &str = "http://127.0.0.1:5000/auth/callback";

fn you(bench: &Bench) -> Caller {
    let gateway = &bench.gateway;
    gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap()
}

async fn begins(bench: &Bench) -> String {
    let asked = StartGitHubSignIn {
        redirect: REDIRECT.into(),
    };
    let started = start(bench.gateway.clone(), you(bench), asked).await;
    let url = url::Url::parse(&started.unwrap().url).unwrap();
    let state = url.query_pairs().find(|(name, _)| name == "state").unwrap();
    format!("{REDIRECT}?code=c0de&state={}", state.1)
}

async fn finishes_with(bench: &Bench, back: &str) -> Result<()> {
    let back = Hidden(back.to_owned());
    finish(
        bench.gateway.clone(),
        you(bench),
        FinishGitHubSignIn { back },
    )
    .await
}

async fn leaves(bench: &Bench) -> SignedOutOfGitHub {
    let left = sign_out(bench.gateway.clone(), you(bench), SignOutOfGitHub {});
    left.await.unwrap()
}

fn kept(bench: &Bench) -> Option<Session> {
    Session::read(&bench.holds(&GITHUB)?)
}

fn kept_token(bench: &Bench) -> Option<String> {
    Some(kept(bench)?.access()?.0)
}

fn token(bench: &Bench) -> Option<String> {
    Some(bench.gateway.github_token()?.0)
}

fn tries_again(bench: &Bench) {
    bench.gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().sign_ins.tried_ms = None;
        plan(&mut view);
    });
}

async fn has_asked(github: &Pretend, renewals: usize) {
    let asked = async || github.seen.lock().unwrap().renewals.len();
    meh_testing::until(asked, |asked| *asked == renewals).await;
}

async fn it_ends(bench: &Bench) {
    let is_over = async || {
        let under_way = |view: &mut View| view.work(|work| work.joins(&renewing::key()));
        let running = bench.gateway.with(|core| under_way(&mut core.view()));
        running.is_none()
    };
    meh_testing::until(is_over, |over| *over).await;
}

fn has(token: &str) -> Option<String> {
    Some(token.to_owned())
}

#[tokio::test]
async fn it_renews_itself_before_it_ends_and_not_sooner() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + HOUR);
    bench
        .gateway
        .set(project(ProjectId::made_at(1), "api"))
        .unwrap();
    renew_now(&bench.gateway).await;
    assert_eq!(github.seen.lock().unwrap().renewals.len(), 0);
    is_signed_in(&bench, now_ms() + HOUR / 4);
    let renewed = async || kept_token(&bench);
    meh_testing::until(renewed, |it| *it == has("gho-2")).await;
    assert_eq!(token(&bench), has("gho-2"));
    it_ends(&bench).await;
    assert_eq!(github.seen.lock().unwrap().renewals, ["ghr-1"]);
}

fn takes_only_the_first(bench: &Bench) -> rusqlite::Connection {
    bench.refuse("INSERT ON secrets WHEN NEW.value NOT LIKE '%gho-1%'")
}

#[tokio::test]
async fn a_renewed_one_that_cant_be_saved_is_used_and_saved_later() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let database = takes_only_the_first(&bench);
    is_signed_in(&bench, now_ms() + HOUR / 4);
    let used = async || token(&bench);
    meh_testing::until(used, |it| *it == has("gho-2")).await;
    it_ends(&bench).await;
    assert_eq!(kept_token(&bench), has("gho-1"));
    shows_no_token(&bench);
    bench
        .gateway
        .set(project(ProjectId::made_at(1), "api"))
        .unwrap();
    assert_eq!(token(&bench), has("gho-2"), "whatever else is saved");
    assert!(keep_unsaved(&bench.gateway).is_err());
    allow(&database);
    tries_again(&bench);
    let saved = async || kept_token(&bench);
    meh_testing::until(saved, |it| *it == has("gho-2")).await;
    it_ends(&bench).await;
    assert_eq!(github.seen.lock().unwrap().renewals, ["ghr-1"]);
}

#[tokio::test]
async fn one_that_isnt_saved_yet_is_saved_before_the_gateway_goes() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let database = takes_only_the_first(&bench);
    is_signed_in(&bench, now_ms() + HOUR / 4);
    let used = async || token(&bench);
    meh_testing::until(used, |it| *it == has("gho-2")).await;
    allow(&database);
    drop(bench.gateway.stands_still().await.unwrap());
    assert_eq!(kept_token(&bench), has("gho-2"));
}

#[tokio::test]
async fn the_gateway_waits_for_a_renewal_before_it_goes() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    github.answers_nothing_yet();
    is_signed_in(&bench, now_ms() + HOUR / 4);
    has_asked(&github, 1).await;
    let goes = async { drop(bench.gateway.stands_still().await.unwrap()) };
    let answers = async { github.may_answer.add_permits(1) };
    tokio::join!(goes, answers);
    assert_eq!(kept_token(&bench), has("gho-2"));
}

#[tokio::test]
async fn a_gateway_whose_sender_gave_up_while_this_one_waited_isnt_taken() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    github.answers_nothing_yet();
    is_signed_in(&bench, now_ms() + HOUR / 4);
    has_asked(&github, 1).await;
    let (app, from) = (bench.gateway.id(), DeviceId::made_at(2));
    let ticket = bench.gateway.core().access.expect(app, from);
    let name = "atlas".to_owned();
    let sent = endpoint::write(&SendGateway { from, name }).unwrap();
    let request = Request::put(sent.path)
        .header("authorization", format!("Bearer {}", ticket.0))
        .body(Body::from("a database"))
        .unwrap();
    let mut router = http::router(bench.gateway.clone());
    let mut asking = Box::pin(router.call(request));
    let mut nothing_wakes = Context::from_waker(Waker::noop());
    let answer = asking.as_mut().poll(&mut nothing_wakes);
    assert!(answer.is_pending(), "it waits for the renewal");
    drop(asking);
    github.may_answer.add_permits(1);
    it_ends(&bench).await;
    drop(bench.gateway.stands_still().await.unwrap());
    let core = bench.gateway.core();
    assert!(core.access.expects(&ticket));
    assert!(matches!(core.access.moving(), Moving::No));
}

#[tokio::test]
async fn github_being_down_ends_nothing_and_it_rests_before_it_tries_again() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.is_down = true);
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + HOUR / 4);
    has_asked(&github, 1).await;
    it_ends(&bench).await;
    for at in 1..4 {
        let other = project(ProjectId::made_at(at), "other");
        bench.gateway.set(other).unwrap();
    }
    let account = bench.gateway.index().github.clone();
    assert!(account.is_signed_in());
    assert_eq!(token(&bench), has("gho-1"));
    github.set(|seen| seen.is_down = false);
    assert_eq!(github.seen.lock().unwrap().renewals.len(), 1, "it rests");
    tries_again(&bench);
    let renewed = async || kept_token(&bench);
    meh_testing::until(renewed, |it| *it == has("gho-3")).await;
}

#[tokio::test]
async fn one_that_github_ended_is_over_and_isnt_tried_again() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.refuses = true);
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + HOUR / 4);
    let is_over = async || bench.gateway.index().github.is_over;
    meh_testing::until(is_over, |over| *over).await;
    assert_eq!(kept(&bench).unwrap().access(), None);
    assert_eq!(token(&bench), None);
    renew_now(&bench.gateway).await;
    assert_eq!(github.seen.lock().unwrap().renewals.len(), 1);
    let left = leaves(&bench).await;
    assert!(!left.may_still_be_live, "GitHub ended it");
}

#[tokio::test]
async fn a_token_github_refuses_is_renewed_and_not_used_again() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    github.answers_nothing_yet();
    bench.gateway.lose_github_token();
    bench
        .gateway
        .set(project(ProjectId::made_at(1), "api"))
        .unwrap();
    has_asked(&github, 1).await;
    assert_eq!(token(&bench), None);
    github.may_answer.add_permits(1);
    let renewed = async || token(&bench);
    meh_testing::until(renewed, |it| *it == has("gho-2")).await;
}

#[tokio::test]
async fn signing_out_waits_for_a_renewal_and_ends_what_it_brought() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    github.answers_nothing_yet();
    is_signed_in(&bench, now_ms() + HOUR / 4);
    has_asked(&github, 1).await;
    let answers = async { github.may_answer.add_permits(1) };
    let (left, ()) = tokio::join!(leaves(&bench), answers);
    assert!(!left.may_still_be_live);
    assert_eq!(bench.holds(&GITHUB), None);
    assert_eq!(token(&bench), None);
    assert_eq!(github.seen.lock().unwrap().revoked, ["gho-2"]);
    assert!(!bench.gateway.index().github.is_signed_in());
}

#[tokio::test]
async fn signing_out_says_when_github_couldnt_be_told() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    github.set(|seen| seen.is_down = true);
    assert!(leaves(&bench).await.may_still_be_live);
    assert_eq!(bench.holds(&GITHUB), None);
    assert!(!leaves(&bench).await.may_still_be_live, "nobody was in");
}

#[tokio::test]
async fn finishing_twice_with_the_same_answer_signs_in_once() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let back = begins(&bench).await;
    let (one, two) = tokio::join!(finishes_with(&bench, &back), finishes_with(&bench, &back));
    one.and(two).unwrap();
    finishes_with(&bench, &back).await.unwrap();
    assert_eq!(github.seen.lock().unwrap().codes, 1);
    let account = bench.gateway.index().github.clone();
    assert_eq!(account.who.as_deref(), Some("dana"));
    let other = finishes_with(&bench, &back.replace("c0de", "other")).await;
    let other = other.unwrap_err().to_string();
    assert!(other.contains("isn't open any more"), "{other}");
    leaves(&bench).await;
    finishes_with(&bench, &back).await.unwrap_err();
}

#[tokio::test]
async fn a_second_sign_in_isnt_answered_with_the_first() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let first = begins(&bench).await;
    github.answers_nothing_yet();
    let meanwhile = async {
        let asked = async |wanted| {
            let codes = async || github.seen.lock().unwrap().codes;
            meh_testing::until(codes, |codes| *codes == wanted).await;
        };
        asked(1).await;
        let second = begins(&bench).await;
        let both = async {
            asked(2).await;
            github.may_answer.add_permits(2);
        };
        tokio::join!(finishes_with(&bench, &second), both).0
    };
    let (first, second) = tokio::join!(finishes_with(&bench, &first), meanwhile);
    first.and(second).unwrap();
}

#[tokio::test]
async fn one_that_cant_be_kept_is_ended_unless_someone_is_signed_in() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let database = bench.refuse("INSERT ON secrets WHEN NEW.value LIKE '%gho-1%'");
    let back = begins(&bench).await;
    finishes_with(&bench, &back).await.unwrap_err();
    assert_eq!(github.seen.lock().unwrap().revoked, ["gho-1"]);
    let before = session(7, now_ms() + 8 * HOUR);
    bench.is_given(&GITHUB, &before).unwrap();
    let back = begins(&bench).await;
    finishes_with(&bench, &back).await.unwrap_err();
    assert_eq!(github.seen.lock().unwrap().revoked.len(), 1);
    assert_eq!(kept_token(&bench), has("gho-7"), "that one stays");
    assert_eq!(token(&bench), has("gho-7"));
    drop(database);
}

#[tokio::test]
async fn signing_out_while_someone_finishes_signs_them_out_too() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let back = begins(&bench).await;
    github.answers_nothing_yet();
    let meanwhile = async {
        let asked = async || github.seen.lock().unwrap().codes;
        meh_testing::until(asked, |codes| *codes == 1).await;
        leaves(&bench).await;
        github.may_answer.add_permits(1);
    };
    let (finished, ()) = tokio::join!(finishes_with(&bench, &back), meanwhile);
    let why = finished.unwrap_err().to_string();
    assert!(why.contains("you signed out meanwhile"), "{why}");
    assert_eq!(bench.holds(&GITHUB), None);
    assert_eq!(github.seen.lock().unwrap().revoked, ["gho-1"]);
}
