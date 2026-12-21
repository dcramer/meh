use super::*;
use crate::gateway::{
    Keep, While,
    base::secrets::SecretId,
    bench::{Bench, allow, project},
    components::github::{
        self, follow,
        tests::{HOUR, Pretend, is_signed_in, shows_no_token},
    },
    http,
    shared::{
        access::Moving,
        sign_ins::{githubs_own_is_its_extensions, keep_unsaved, renew_now},
    },
};
use crate::now_ms;
use axum::{body::Body, http::Request};
use meh_link::api::{
    Scope, endpoint,
    github::GetRepositories,
    moving::SendGateway,
    settings::Change,
    work::{Key, Kind},
};
use meh_link::shared::GITHUB_IS_OFF;
use meh_proto::id::{DeviceId, ProjectId};
use serde_json::Value;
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
    format!("{REDIRECT}?code=the-code&state={}", state.1)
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

fn its() -> SecretId {
    SecretId::SignIn { whose: whose() }
}

fn kept_token(bench: &Bench) -> Option<String> {
    let kept: Value = serde_json::from_str(&bench.holds(&its())?).unwrap();
    Some(kept["tokens"]["access"].as_str()?.to_owned())
}

fn job() -> Key {
    Key::new(Kind::SignIns, "github")
}

fn token(bench: &Bench) -> Option<String> {
    Some(bench.gateway.github_token()?.0)
}

fn tries_again(bench: &Bench) {
    bench.gateway.with(|core| {
        core.view().work(|work| work.at(&job(), now_ms(), now_ms()));
    });
}

async fn has_asked(github: &Pretend, renewals: usize) {
    let asked = async || github.seen.lock().unwrap().renewals.len();
    meh_testing::until(asked, |asked| *asked == renewals).await;
}

async fn has_revoked(github: &Pretend, wanted: &[&str]) {
    let revoked = async || github.seen.lock().unwrap().revoked.clone();
    meh_testing::until(revoked, |all| all == wanted).await;
}

async fn it_ends(bench: &Bench) {
    let is_over = async || {
        let under_way = |view: &mut View| view.work(|work| work.joins(&job()));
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
    tries_again(&bench);
    let renewed = async || kept_token(&bench);
    meh_testing::until(renewed, |it| *it == has("gho-2")).await;
    assert_eq!(token(&bench), has("gho-2"));
    it_ends(&bench).await;
    assert_eq!(github.seen.lock().unwrap().renewals, ["ghr-1"]);
}

fn is_moved_from_before(bench: &Bench, ends_ms: u64) {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE secrets (name TEXT, value TEXT, since_ms INTEGER);
         CREATE TABLE settings (kind TEXT, id TEXT, json TEXT);",
    )
    .unwrap();
    let before = serde_json::json!({
        "who": "dana", "access": "gho-1", "refresh": "ghr-1", "ends_ms": ends_ms,
    });
    let add = "INSERT INTO secrets VALUES ('github', ?1, 1)";
    db.execute(add, [before.to_string()]).unwrap();
    let tx = db.transaction().unwrap();
    githubs_own_is_its_extensions(&tx).unwrap();
    let all = "SELECT value FROM secrets WHERE name = 'account/github'";
    let moved: String = tx.query_row(all, [], |row| row.get(0)).unwrap();
    bench.is_given(&its(), &moved).unwrap();
}

#[tokio::test]
async fn one_moved_from_before_is_left_alone_until_it_has_to_be_renewed() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + HOUR);
    is_moved_from_before(&bench, now_ms() + HOUR);
    renew_now(&bench.gateway).await;
    assert_eq!(github.seen.lock().unwrap().renewals.len(), 0);
    assert_eq!(kept_token(&bench), has("gho-1"));

    is_moved_from_before(&bench, now_ms() + HOUR / 4);
    renew_now(&bench.gateway).await;
    assert_eq!(github.seen.lock().unwrap().renewals, ["ghr-1"]);
    assert_eq!(token(&bench), has("gho-2"));
}

fn takes_only_the_first(bench: &Bench) -> rusqlite::Connection {
    bench.refuse("INSERT ON secrets WHEN NEW.value NOT LIKE '%gho-1%'")
}

#[tokio::test]
async fn a_renewed_one_that_cant_be_saved_is_saved_later_and_not_renewed_twice() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let database = takes_only_the_first(&bench);
    is_signed_in(&bench, now_ms() + HOUR / 4);
    tries_again(&bench);
    has_asked(&github, 1).await;
    it_ends(&bench).await;
    assert_eq!(kept_token(&bench), has("gho-1"));
    shows_no_token(&bench);
    assert!(keep_unsaved(&bench.gateway).is_err());
    allow(&database);
    tries_again(&bench);
    let used = async || token(&bench);
    meh_testing::until(used, |it| *it == has("gho-2")).await;
    it_ends(&bench).await;
    assert_eq!(kept_token(&bench), has("gho-2"));
    assert_eq!(github.seen.lock().unwrap().renewals, ["ghr-1"]);
}

#[tokio::test]
async fn one_that_isnt_saved_yet_is_saved_before_the_gateway_goes() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let database = takes_only_the_first(&bench);
    is_signed_in(&bench, now_ms() + HOUR / 4);
    tries_again(&bench);
    has_asked(&github, 1).await;
    it_ends(&bench).await;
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
    let sent = endpoint::write(&SendGateway {
        from,
        name,
        size: None,
    })
    .unwrap();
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
    github.set(|seen| seen.refuses = Some("bad_refresh_token"));
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + HOUR / 4);
    let is_over = async || bench.gateway.index().github.is_over;
    meh_testing::until(is_over, |over| *over).await;
    assert!(bench.holds(&its()).is_some());
    assert_eq!(kept_token(&bench), None);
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
async fn signing_out_during_a_renewal_waits_for_it_and_ends_what_it_brings() {
    for ends_ms in [now_ms() + HOUR / 4, now_ms() - HOUR] {
        let github = Pretend::starts().await;
        let bench = github.bench();
        github.answers_nothing_yet();
        is_signed_in(&bench, ends_ms);
        has_asked(&github, 1).await;
        let answers = async {
            let is_out = async || bench.holds(&its()).is_none();
            meh_testing::until(is_out, |is_out| *is_out).await;
            github.may_answer.add_permits(1);
        };
        let (left, ()) = tokio::join!(leaves(&bench), answers);
        assert!(!left.may_still_be_live);
        let seen = github.seen.lock().unwrap();
        assert_eq!(seen.revoked, ["grant gho-2"]);
        assert_eq!(seen.renewals, ["ghr-1"]);
        assert_eq!((bench.holds(&its()), to_end(&bench)), (None, None));
    }
}

fn to_end(bench: &Bench) -> Option<(u64, String)> {
    let all = bench.gateway.with(|core| {
        let all = core.view().secrets().to_end().clone();
        all.into_iter()
            .map(|(id, its)| (id, its.value.reveal().to_owned()))
            .collect::<Vec<_>>()
    });
    assert!(all.len() < 2, "one session ends once");
    all.into_iter().next()
}

async fn ends_it_now(bench: &Bench) {
    let (id, _) = to_end(bench).expect("there's one to end");
    let key = Key::new(Kind::EndingSignIns, id.to_string());
    let gateway = &bench.gateway;
    let ending = gateway.with(|core| core.view().work(|work| work.now(&key, now_ms())));
    meh_testing::soon(ending.ends()).await.unwrap();
}

async fn runs_out_while_github_is_down(github: &Pretend, bench: &Bench) {
    github.set(|seen| seen.is_down = true);
    is_signed_in(bench, now_ms() - HOUR);
    has_asked(github, 1).await;
    it_ends(bench).await;
    github.set(|seen| seen.is_down = false);
}

#[tokio::test]
async fn one_renewed_to_end_it_is_kept_until_it_is_ended() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    runs_out_while_github_is_down(&github, &bench).await;
    github.set(|seen| seen.cant_end = true);
    assert!(leaves(&bench).await.may_still_be_live);
    let (_, kept) = to_end(&bench).unwrap();
    assert!(kept.contains("gho-3"), "it can be renewed only once");

    github.set(|seen| seen.cant_end = false);
    ends_it_now(&bench).await;
    has_revoked(&github, &["grant gho-3"]).await;
    assert_eq!(github.seen.lock().unwrap().renewals, ["ghr-1", "ghr-1"]);
    assert!(!leaves(&bench).await.may_still_be_live);
}

#[tokio::test]
async fn the_gateway_waits_for_one_that_is_renewed_to_end_it() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    runs_out_while_github_is_down(&github, &bench).await;
    github.set(|seen| seen.cant_end = true);
    github.answers_nothing_yet();
    let goes = async {
        has_asked(&github, 2).await;
        let goes = async { drop(bench.gateway.stands_still().await.unwrap()) };
        let answers = async { github.may_answer.add_permits(1) };
        tokio::join!(goes, answers);
    };
    tokio::join!(leaves(&bench), goes);
    assert!(to_end(&bench).unwrap().1.contains("gho-3"));
}

#[tokio::test]
async fn an_old_one_ends_everything_unless_somebody_signed_in_since() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let leaves_one = async |number| {
        github.set(|seen| seen.cant_end = true);
        bench.is_in_github("dana", number, now_ms() + 8 * HOUR);
        assert!(leaves(&bench).await.may_still_be_live);
    };
    leaves_one(7).await;
    let given_up = begins(&bench).await;
    github.set(|seen| seen.cant_end = false);
    ends_it_now(&bench).await;
    has_revoked(&github, &["grant gho-7"]).await;
    drop(given_up);

    leaves_one(8).await;
    let back = begins(&bench).await;
    finishes_with(&bench, &back).await.unwrap();
    github.set(|seen| seen.cant_end = false);
    ends_it_now(&bench).await;
    has_revoked(&github, &["grant gho-7", "token gho-8"]).await;
    assert_eq!(token(&bench), has("gho-1"));
}

#[tokio::test]
async fn a_wrong_app_ends_nothing_and_says_so() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    github.set(|seen| seen.refuses = Some("incorrect_client_credentials"));
    is_signed_in(&bench, now_ms() - HOUR);
    has_asked(&github, 1).await;
    it_ends(&bench).await;
    assert_eq!(kept_token(&bench), has("gho-1"));
    assert!(!bench.gateway.index().github.is_over);
    assert!(leaves(&bench).await.may_still_be_live);
    assert!(to_end(&bench).unwrap().1.contains("ghr-1"));

    github.set(|seen| seen.refuses = None);
    ends_it_now(&bench).await;
    has_revoked(&github, &["grant gho-4"]).await;
}

#[tokio::test]
async fn a_sign_in_waits_for_what_ships_with_meh() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    let edits = |change: &dyn Fn(&mut State)| {
        let saved = bench.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    change(state);
                    Ok(())
                })
            })
        });
        saved.unwrap();
    };
    let kept = bench.gateway.index().state.extensions[GITHUB].clone();
    edits(&|state| drop(state.extensions.remove(GITHUB)));
    assert_eq!(token(&bench), None);
    assert_eq!(kept_token(&bench), has("gho-1"));
    edits(&|state| drop(state.extensions.insert(GITHUB.to_owned(), kept.clone())));
    assert_eq!(token(&bench), has("gho-1"));
    assert_eq!(to_end(&bench), None);
}

#[tokio::test]
async fn a_build_without_an_app_keeps_the_sign_in() {
    let github = Pretend::starts().await;
    let bench = github.bench_with(None);
    is_signed_in(&bench, now_ms() - HOUR);
    renew_now(&bench.gateway).await;
    assert_eq!(kept_token(&bench), has("gho-1"));
    let account = bench.gateway.index().github.clone();
    assert!(account.cannot_sign_in && !account.is_over);
    let why = "This build of meh can't sign in to GitHub";
    assert_eq!(asks(&bench).await, why);
    assert!(leaves(&bench).await.may_still_be_live);
    assert!(to_end(&bench).unwrap().1.contains("ghr-1"));
    let seen = github.seen.lock().unwrap();
    assert!(seen.renewals.is_empty() && seen.revoked.is_empty());
}

#[tokio::test]
async fn signing_out_says_when_github_couldnt_be_told() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    github.set(|seen| seen.is_down = true);
    assert!(leaves(&bench).await.may_still_be_live);
    assert_eq!(bench.holds(&its()), None);
    assert!(leaves(&bench).await.may_still_be_live, "it still is");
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
    let other = finishes_with(&bench, &back.replace("the-code", "other")).await;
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
async fn one_that_cant_be_kept_is_ended_and_whoever_is_signed_in_stays() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let database = bench.refuse("INSERT ON secrets WHEN NEW.value LIKE '%gho-1%'");
    let back = begins(&bench).await;
    finishes_with(&bench, &back).await.unwrap_err();
    has_revoked(&github, &["grant gho-1"]).await;
    bench.is_in_github("dana", 7, now_ms() + 8 * HOUR);
    let back = begins(&bench).await;
    finishes_with(&bench, &back).await.unwrap_err();
    has_revoked(&github, &["grant gho-1", "token gho-1"]).await;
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
    assert_eq!(bench.holds(&its()), None);
    has_revoked(&github, &["grant gho-1"]).await;
}

fn is_turned(bench: &Bench, on: bool) {
    let extension = GITHUB.to_owned();
    let turns = Change::TurnExtension { extension, on };
    bench.gateway.set(turns).unwrap();
}

async fn asks(bench: &Bench) -> String {
    let asked = GetRepositories::default();
    let answer = github::get_repositories(bench.gateway.clone(), you(bench), asked);
    answer.await.unwrap_err().to_string()
}

#[tokio::test]
async fn off_is_like_signed_out_but_says_so_and_the_sign_in_is_kept() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    assert_eq!(
        asks(&bench).await,
        "GitHub isn't signed in. Sign in under Settings > Extensions"
    );
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    let signed_in = bench.gateway.index().github.clone();
    is_turned(&bench, false);
    let off = Account {
        cannot_sign_in: true,
        ..Account::default()
    };
    assert_eq!(bench.gateway.index().github, off, "no app asks for it");
    assert_eq!(token(&bench), None);
    assert_eq!(asks(&bench).await, GITHUB_IS_OFF);
    assert_eq!(kept_token(&bench), has("gho-1"));
    assert_eq!(bench.opened_again().github_token(), None);

    is_turned(&bench, true);
    assert_eq!(bench.gateway.index().github, signed_in);
    assert_eq!(token(&bench), has("gho-1"));
    assert!(github.seen.lock().unwrap().revoked.is_empty());
}

#[tokio::test]
async fn what_it_may_do_is_known_and_stays_so_when_a_renewal_doesnt_say() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    let back = begins(&bench).await;
    let back = format!("{back}&iss=https%3A%2F%2Fgithub.com%2Flogin%2Foauth");
    finishes_with(&bench, &back).await.unwrap();
    let scopes = || {
        let its = bench
            .gateway
            .with(|core| sign_ins::of(&core.view(), whose()));
        its.unwrap().scopes
    };
    assert_eq!(scopes(), ["repo", "workflow"]);
    bench.gateway.lose_github_token();
    bench.gateway.with(|core| follow(&mut core.view()));
    let renewed = async || token(&bench);
    meh_testing::until(renewed, |it| *it == has("gho-2")).await;
    assert_eq!(scopes(), ["repo", "workflow"]);
}

#[tokio::test]
async fn a_no_that_comes_with_a_200_is_a_no() {
    let github = Pretend::starts().await;
    let bench = github.bench();
    for (why, says) in [
        ("bad_verification_code", "took too long"),
        ("redirect_uri_mismatch", "refused that sign-in"),
    ] {
        github.set(|seen| seen.refuses = Some(why));
        let back = begins(&bench).await;
        let said = finishes_with(&bench, &back).await.unwrap_err().to_string();
        assert!(said.contains(says), "{said}");
    }
}

#[tokio::test]
async fn nobody_is_signed_in_until_github_says_who_it_is() {
    let github = Pretend::starts().await;
    github.set(|seen| seen.forgets_who = true);
    let bench = github.bench();
    is_signed_in(&bench, now_ms() + 8 * HOUR);
    let back = begins(&bench).await;
    let why = finishes_with(&bench, &back).await.unwrap_err().to_string();
    assert!(why.contains("couldn't reach"), "{why}");
    has_revoked(&github, &["token gho-1"]).await;
    assert_eq!(bench.gateway.index().github.who.as_deref(), Some("dana"));
    assert!(token(&bench).is_some());
}
