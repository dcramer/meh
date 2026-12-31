use super::{super::requests, *};
use crate::{
    Gateway, Result, now_ms,
    shared::account,
    test_harness::acme::{Acme, Asked, package},
};
use meh_link::{
    api::{
        exports::{EndDestination, GoesTo, SendThreadsTo},
        extensions::{WriteToAccount, Written},
        settings::Change,
    },
    shared::Destination,
};
use meh_proto::id::ClickId;
use rusqlite::Connection;
use serde_json::{Value, json};

const SHOP: &str = "https://acme.dev/shop/keys";
const DESK: &str = "https://acme.dev/desk/keys";
const TO_SHOP: &str = "https://o1.ingest.acme.dev/api/42/integration/otlp/v1/traces";
const TO_DESK: &str = "https://o1.ingest.acme.dev/api/43/integration/otlp/v1/traces";

fn keys(dsn: &str) -> Value {
    let key =
        json!({"secret": "hush", "dsn": {"secret": "https://a:hush@acme.dev/1", "public": dsn}});
    json!([key])
}

struct Desk {
    acme: Acme,
    office: Office,
}

impl Desk {
    async fn opens() -> Self {
        let (acme, bench) = Acme::opens().await;
        acme.signs_in().await;
        acme.says(SHOP, 200, None, keys("https://shop@o1.ingest.acme.dev/42"));
        acme.says(DESK, 200, None, keys("https://desk@o1.ingest.acme.dev/43"));
        acme.says(TO_SHOP, 200, None, "");
        acme.says(TO_DESK, 200, None, "");
        let office = Office::on(bench);
        acme.asked();
        Self { acme, office }
    }

    fn picking(&self, url: &str) -> impl Future<Output = Result<()>> + use<> {
        let asked = self.asking(url);
        requests::send_threads_to(self.gateway(), self.acme.caller(), asked)
    }

    fn asking(&self, url: &str) -> SendThreadsTo {
        SendThreadsTo {
            extension: self.acme.id,
            drawn_for: self.acme.drawn_for(),
            url: url.to_owned(),
            pointer: "/0/dsn/public".to_owned(),
            label: url.to_owned(),
            value: json!(url),
            click: None,
        }
    }

    fn picking_after(&self, click: ClickId, url: &str) -> impl Future<Output = Result<()>> + use<> {
        let asked = SendThreadsTo {
            click: Some(click),
            ..self.asking(url)
        };
        requests::send_threads_to(self.gateway(), self.acme.caller(), asked)
    }

    fn that_writes(&self) {
        self.acme.keeps(package(|its| {
            its["settings"]["writes"] = json!(true);
        }));
    }

    async fn writes(&self, click: ClickId) {
        let wrote = self.writing(click).await;
        assert!(matches!(wrote, Ok(Written::Answered { .. })), "{wrote:?}");
    }

    fn writing(&self, click: ClickId) -> impl Future<Output = Result<Written>> + use<> {
        let extension = self.acme.id;
        let kept = self.gateway().index().state.extensions[extension.as_str()].clone();
        let asked = WriteToAccount {
            extension,
            drawn_for: self.acme.drawn_for(),
            mark: kept.mark,
            click,
            url: DESK.to_owned(),
            body: json!({}),
        };
        let gateway = self.gateway();
        async move { account::write(&gateway, asked).await }
    }

    async fn ends_after(&self, click: ClickId, all: bool) -> Result<()> {
        let (gateway, by, click) = (self.gateway(), self.acme.caller(), Some(click));
        if all {
            return requests::remove_export(gateway, by, RemoveExport { click }).await;
        }
        let asked = EndDestination {
            extension: self.acme.id,
            drawn_for: self.acme.drawn_for(),
            click,
        };
        requests::end_destination(gateway, by, asked).await
    }

    async fn picks(&self, url: &str) {
        self.picking(url).await.unwrap();
        self.acme.asked();
    }

    async fn why_not(&self, url: &str) -> String {
        let why = self.picking(url).await.unwrap_err().to_string();
        assert_eq!(self.destination(), None);
        why
    }

    fn gateway(&self) -> Gateway {
        self.acme.gateway.clone()
    }

    fn destination(&self) -> Option<Destination> {
        destination(&self.acme.gateway, &self.acme)
    }

    fn ends(&self, seq: u64, began_ms: u64) {
        let ended_ms = began_ms + 1000;
        self.office.ends(TurnUsed {
            seq,
            began_ms,
            ended_ms,
            ..a_turn()
        });
    }

    fn has_one_waiting(&self, seq: u64) {
        self.ends(seq, now_ms());
        assert_eq!(self.office.waiting(), 1);
    }
}

fn destination(gateway: &Gateway, acme: &Acme) -> Option<Destination> {
    let state = gateway.index().state;
    state.destinations.get(&acme.id).cloned()
}

fn goes_somewhere(gateway: &Gateway) -> bool {
    gateway.index().state.threads_go_to().is_some()
}

#[tokio::test]
async fn a_turn_goes_to_the_project_that_was_picked_without_the_accounts_token() {
    let mut desk = Desk::opens().await;
    desk.ends(1, now_ms());
    assert_eq!(desk.office.waiting(), 0, "it's off until somebody picks");
    desk.picking(SHOP).await.unwrap();
    let [
        Asked {
            url, authorization, ..
        },
    ] = &desk.acme.asked()[..]
    else {
        panic!("it asks for the keys once")
    };
    assert_eq!(url, SHOP);
    assert_eq!(authorization.as_deref(), Some("Bearer access-1"));
    let is = desk.destination().unwrap();
    assert_eq!((is.label.as_str(), &is.value), (SHOP, &json!(SHOP)));
    assert_eq!(is.dsn, "https://shop@o1.ingest.acme.dev/42");
    let kept = std::fs::read(desk.office.bench.database()).unwrap();
    assert!(!kept.windows(4).any(|its| its == b"hush"));

    desk.has_one_waiting(4);
    assert_eq!(desk.office.sends().await, Ok(Next::Usual));
    let sent = Asked {
        url: TO_SHOP.to_owned(),
        authorization: None,
        sentry: Some("sentry sentry_key=shop".to_owned()),
        idempotency_key: None,
    };
    assert_eq!(desk.acme.asked(), [sent]);
    assert_eq!(desk.office.waiting(), 0);
}

#[tokio::test]
async fn it_takes_only_a_public_dsn_at_one_of_the_accounts_hosts() {
    let desk = Desk::opens().await;
    for (dsn, why) in [
        ("https://a@evilacme.dev/1", "isn't one of the hosts"),
        ("https://a@acme.dev.evil.dev/1", "isn't one of the hosts"),
        ("https://a:hush@acme.dev/1", "no public DSN"),
        ("http://a@acme.dev/1", "no public DSN"),
        ("https://a@acme.dev:8443/1", "no public DSN"),
        ("https://acme.dev/1", "no public DSN"),
        ("", "no public DSN"),
    ] {
        desk.acme.says(SHOP, 200, None, keys(dsn));
        let said = desk.why_not(SHOP).await;
        assert!(
            said.contains(why) && !said.contains("hush"),
            "{dsn}: {said}"
        );
    }
    desk.acme.says(SHOP, 200, None, json!([]));
    assert!(desk.why_not(SHOP).await.contains("no public DSN"));
    desk.acme.says(SHOP, 403, None, "");
    assert_eq!(desk.why_not(SHOP).await, "acme.dev answered 403");
    let elsewhere = desk.why_not("https://evil.dev/keys").await;
    assert!(elsewhere.contains("isn't one of the hosts"), "{elsewhere}");

    desk.acme.asked();
    desk.acme.turned(false);
    assert_eq!(desk.why_not(SHOP).await, "it was removed");
    desk.acme.turned(true);
    desk.acme.signs_in().await;
    desk.acme.asked();
    desk.acme.keeps(package(|its| its["settings"] = json!({})));
    assert!(desk.why_not(SHOP).await.contains("didn't say"));
    assert!(desk.acme.asked().is_empty());
}

#[tokio::test]
async fn what_waited_goes_with_the_choice_it_waited_for() {
    let mut desk = Desk::opens().await;
    desk.picks(SHOP).await;
    desk.has_one_waiting(2);
    desk.picks(SHOP).await;
    assert_eq!(desk.office.waiting(), 1, "it's the same one");
    desk.picks(DESK).await;
    assert_eq!(desk.office.waiting(), 0);
    desk.has_one_waiting(4);
    assert_eq!(desk.office.sends().await, Ok(Next::Usual));
    let asked = desk.acme.asked();
    assert!(asked.iter().all(|it| it.url == TO_DESK), "{asked:?}");

    let extension = desk.acme.id;
    let ends: [&dyn Fn(&Desk); 3] = [
        &|desk| {
            let drawn_for = desk.acme.drawn_for();
            let end = EndDestination {
                extension,
                drawn_for,
                click: None,
            };
            at_once(requests::end_destination(
                desk.gateway(),
                desk.acme.caller(),
                end,
            ))
            .unwrap();
        },
        &|desk| {
            let removes = requests::remove_export(
                desk.gateway(),
                desk.acme.caller(),
                RemoveExport::default(),
            );
            at_once(removes).unwrap();
        },
        &|desk| desk.acme.keeps(package(|its| its["settings"] = json!({}))),
    ];
    for (number, end) in (10..).zip(ends) {
        desk.picks(SHOP).await;
        desk.has_one_waiting(number);
        end(&desk);
        assert_eq!((desk.office.waiting(), desk.destination()), (0, None));
        assert!(!goes_somewhere(&desk.acme.gateway));
    }
}

#[tokio::test]
async fn it_ends_when_somebody_signs_out_or_removes_it() {
    let desk = Desk::opens().await;
    desk.picks(SHOP).await;
    desk.has_one_waiting(2);
    desk.acme.signs_out().await;
    assert_eq!((desk.office.waiting(), desk.destination()), (0, None));
    assert_eq!(desk.why_not(SHOP).await, "sign in again");

    desk.acme.signs_in().await;
    assert_eq!(desk.destination(), None, "somebody picks again");
    desk.picks(SHOP).await;
    desk.has_one_waiting(4);
    desk.acme.removes();
    assert_eq!((desk.office.waiting(), desk.destination()), (0, None));
}

#[tokio::test]
async fn off_forgets_the_choice_and_only_what_begins_after_the_next_one_is_sent() {
    let desk = Desk::opens().await;
    desk.picks(SHOP).await;
    desk.has_one_waiting(4);
    let before = now_ms();
    desk.acme.turned(false);
    assert_eq!(desk.office.waiting(), 0);
    assert!(!goes_somewhere(&desk.acme.gateway));
    desk.ends(5, before);
    assert_eq!(desk.office.waiting(), 0);

    desk.acme.turned(true);
    desk.acme.signs_in().await;
    assert_eq!(desk.destination(), None, "somebody picks again");
    desk.picks(SHOP).await;
    desk.ends(6, before - 1);
    assert_eq!(desk.office.waiting(), 0, "it began before it was on again");
    desk.ends(7, now_ms());
    assert_eq!(desk.office.waiting(), 1);

    desk.picks(DESK).await;
    desk.ends(8, before - 1);
    assert_eq!(desk.office.waiting(), 0, "nor for another choice");
    desk.ends(9, now_ms());
    assert_eq!(desk.office.waiting(), 1);
}

#[tokio::test]
async fn turning_it_off_ends_a_choice_thats_under_way() {
    let desk = Desk::opens().await;
    desk.acme.holds_its_answers();
    let late = tokio::spawn(desk.picking(SHOP));
    desk.acme.is_asked().await;
    desk.acme.turned(false);
    desk.acme.turned(true);
    desk.acme.answers_again();
    let why = meh_testing::soon(late).await.unwrap().unwrap_err();
    assert_eq!(why.to_string(), "sign in again");
    assert_eq!(desk.destination(), None);
}

#[tokio::test]
async fn signing_in_again_keeps_the_choice_only_for_the_same_person() {
    let desk = Desk::opens().await;
    let dana = Some("dana@acme.dev");
    desk.acme.signs_in_as(dana).await;
    desk.picks(SHOP).await;
    let picked = desk.destination();
    desk.has_one_waiting(4);
    desk.acme.signs_in_as(dana).await;
    assert_eq!((desk.office.waiting(), desk.destination()), (1, picked));
    for (seq, somebody_else) in (5..).zip([Some("kim@acme.dev"), None, None]) {
        desk.acme.signs_in_as(somebody_else).await;
        assert_eq!((desk.office.waiting(), desk.destination()), (0, None));
        desk.picks(SHOP).await;
        desk.has_one_waiting(seq);
    }
}

#[tokio::test]
async fn it_goes_on_once_the_sign_in_expired() {
    let mut desk = Desk::opens().await;
    desk.acme.signs_in_as(Some("dana@acme.dev")).await;
    desk.picks(SHOP).await;
    desk.acme.signs_in_for(0).await;
    assert_eq!(
        desk.picking(SHOP).await.unwrap_err().to_string(),
        "sign in again"
    );
    desk.has_one_waiting(4);
    assert_eq!(desk.office.sends().await, Ok(Next::Usual));
    assert_eq!(desk.acme.asked().len(), 1);
}

#[tokio::test]
async fn whats_read_for_one_choice_never_goes_to_the_next() {
    let mut desk = Desk::opens().await;
    desk.picks(SHOP).await;
    let later = now_ms() + 60 * 60 * 1000;
    desk.ends(4, later);
    desk.ends(5, later);
    assert_eq!(desk.office.waiting(), 2);
    let acme = &desk.acme;
    let to = collector("localhost:4318", None);
    let elsewhere = SetExport { to, key: None };
    acme.holds_its_answers();
    let changes = async {
        acme.is_asked_for(TO_SHOP).await;
        let sets = requests::set_export(acme.gateway.clone(), acme.caller(), elsewhere);
        at_once(sets).unwrap();
        acme.answers_again();
    };
    let (did, ()) = tokio::join!(desk.office.sends(), changes);
    assert!(matches!(did, Ok(Next::At(_))), "{did:?}");
    assert_eq!(desk.acme.asked().len(), 1);
    assert_eq!(desk.office.waiting(), 0);
}

#[tokio::test]
async fn a_choice_in_general_and_one_of_an_extension_replace_each_other() {
    let desk = Desk::opens().await;
    let elsewhere = collector("localhost:4318", None);
    desk.office.sets(elsewhere.clone(), None).unwrap();
    desk.has_one_waiting(4);
    desk.picks(SHOP).await;
    assert_eq!(desk.office.waiting(), 0);
    assert_eq!(desk.gateway().index().state.export, None);
    desk.ends(2, now_ms());
    desk.office.sets(elsewhere, None).unwrap();
    assert_eq!((desk.office.waiting(), desk.destination()), (0, None));
}

#[tokio::test]
async fn the_last_of_two_choices_counts_and_none_from_a_sign_in_thats_over() {
    let desk = Desk::opens().await;
    desk.acme.holds_its_answers();
    let first = tokio::spawn(desk.picking(SHOP));
    desk.acme.is_asked().await;
    let second = tokio::spawn(desk.picking(DESK));
    desk.acme.is_asked_for(DESK).await;
    desk.acme.answers_again();
    let older = meh_testing::soon(first).await.unwrap().unwrap_err();
    assert!(older.to_string().contains("picked meanwhile"), "{older}");
    meh_testing::soon(second).await.unwrap().unwrap();
    assert_eq!(desk.destination().unwrap().value, json!(DESK));

    desk.acme.asked();
    desk.acme.holds_its_answers();
    let late = tokio::spawn(desk.picking(SHOP));
    desk.acme.is_asked().await;
    desk.acme.signs_out().await;
    desk.acme.signs_in().await;
    desk.acme.answers_again();
    let why = meh_testing::soon(late).await.unwrap().unwrap_err();
    assert!(why.to_string().contains("changed meanwhile"), "{why}");
    assert_eq!(desk.destination(), None);
}

#[tokio::test]
async fn a_choice_after_a_change_counts_unless_somebody_chose_since_that_click() {
    let desk = Desk::opens().await;
    desk.that_writes();
    let click = ClickId::made_at(1);
    let unknown = desk.picking_after(click, SHOP).await.unwrap_err();
    assert!(unknown.to_string().contains("changed meanwhile"));
    desk.writes(click).await;
    for _ in 0..2 {
        desk.picking_after(click, DESK).await.unwrap();
        assert_eq!(desk.destination().unwrap().value, json!(DESK));
    }

    let click = ClickId::made_at(2);
    desk.writes(click).await;
    desk.picks(SHOP).await;
    let why = desk.picking_after(click, DESK).await.unwrap_err();
    assert_eq!(why.to_string(), "somewhere else was picked meanwhile");
    assert_eq!(desk.destination().unwrap().value, json!(SHOP));

    let click = ClickId::made_at(3);
    desk.writes(click).await;
    let off = requests::remove_export(desk.gateway(), desk.acme.caller(), RemoveExport::default());
    off.await.unwrap();
    desk.picking_after(click, DESK).await.unwrap_err();
    assert_eq!(desk.destination(), None, "off was the newer choice");
}

#[tokio::test]
async fn a_click_has_its_place_before_its_sign_in_is_renewed() {
    let desk = Desk::opens().await;
    desk.that_writes();
    desk.acme.renews();
    desk.acme.signs_in_for(0).await;
    desk.acme.grants_for(9999);
    let click = ClickId::made_at(1);
    let writes = tokio::spawn(desk.writing(click));
    meh_testing::comes_to_rest().await;
    assert!(!writes.is_finished(), "it waits for a new token");
    let to = collector("localhost:4318", None);
    desk.office.sets(to.clone(), None).unwrap();
    let wrote = desk.acme.while_it_works(writes).await.unwrap();
    assert!(matches!(wrote, Ok(Written::Answered { .. })), "{wrote:?}");
    let why = desk.picking_after(click, DESK).await.unwrap_err();
    assert_eq!(why.to_string(), "somewhere else was picked meanwhile");
    assert_eq!(desk.gateway().index().state.export.unwrap().to, to);
}

#[tokio::test]
async fn off_after_a_change_leaves_whats_newer_than_its_click() {
    let desk = Desk::opens().await;
    desk.that_writes();
    for (at, all) in (1..).zip([true, false]) {
        let click = ClickId::made_at(at);
        desk.writes(click).await;
        desk.picks(SHOP).await;
        let why = desk.ends_after(click, all).await.unwrap_err();
        assert_eq!(why.to_string(), "somewhere else was picked meanwhile");
        assert_eq!(desk.destination().unwrap().value, json!(SHOP));

        let click = ClickId::made_at(at + 10);
        desk.writes(click).await;
        desk.ends_after(click, all).await.unwrap();
        assert_eq!(desk.destination(), None);
        desk.picking_after(click, DESK).await.unwrap();
    }
}

#[tokio::test]
async fn an_update_of_the_extension_ends_what_a_click_of_the_older_one_began() {
    let desk = Desk::opens().await;
    let updates = |code: &str| {
        let mut newer = package(|its| {
            its["settings"]["writes"] = json!(true);
        });
        newer.code = code.into();
        desk.acme.keeps(newer);
    };
    updates("export default { first: true };");
    let click = ClickId::made_at(1);
    desk.writes(click).await;
    updates("export default { second: true };");
    let changed = "that changed meanwhile. Look again";
    let picked = desk.picking_after(click, DESK).await.unwrap_err();
    assert_eq!(picked.to_string(), changed);
    for all in [true, false] {
        let ended = desk.ends_after(click, all).await.unwrap_err();
        assert_eq!(ended.to_string(), changed);
    }

    let click = ClickId::made_at(2);
    desk.writes(click).await;
    desk.acme.asked();
    desk.acme.holds_its_answers();
    let late = tokio::spawn(desk.picking_after(click, DESK));
    desk.acme.is_asked().await;
    updates("export default { third: true };");
    desk.acme.answers_again();
    let why = meh_testing::soon(late).await.unwrap().unwrap_err();
    assert_eq!(why.to_string(), changed);
    assert_eq!(desk.destination(), None);
}

#[tokio::test]
async fn the_audit_log_says_the_host_and_never_what_its_called() {
    let desk = Desk::opens().await;
    desk.picks(SHOP).await;
    let database = Connection::open(desk.office.bench.database()).unwrap();
    let last = "SELECT what FROM audit ORDER BY id DESC LIMIT 1";
    let what: String = database.query_row(last, [], |row| row.get(0)).unwrap();
    assert_eq!(what, "sends threads to o1.ingest.acme.dev");
}

#[tokio::test]
async fn nothing_more_is_sent_once_it_goes_elsewhere() {
    let mut desk = Desk::opens().await;
    desk.picks(SHOP).await;
    desk.has_one_waiting(4);
    let part = "x".repeat(3 * 1024 * 1024);
    let mut events = desk.office.turn.clone();
    let last = events.pop().unwrap();
    for seq in 4..8 {
        let id = MessageId::made_at(seq);
        let content = vec![Block::text(&part)];
        let kind = EventKind::AgentMessage { id, content };
        events.push(Event {
            seq,
            kind,
            ..last.clone()
        });
    }
    events.push(Event { seq: 8, ..last });
    desk.office.turn = events;
    desk.acme.holds_its_answers();
    let acme = &desk.acme;
    let changes = async {
        acme.is_asked().await;
        acme.turned(false);
        acme.answers_again();
    };
    let (did, ()) = tokio::join!(desk.office.sends(), changes);
    assert!(matches!(did, Ok(Next::At(_))), "{did:?}");
    assert_eq!(desk.acme.asked().len(), 1, "what's under way ends");
}

#[tokio::test]
async fn an_older_mehd_neither_sends_nor_deletes_it() {
    let desk = Desk::opens().await;
    desk.picks(SHOP).await;
    let database = Connection::open(desk.office.bench.database()).unwrap();
    let renames = |from: &str, to: &str| {
        let sql = "UPDATE settings SET kind = ?2 WHERE kind = ?1";
        assert_eq!(database.execute(sql, [from, to]).unwrap(), 1);
    };
    renames("destination", "of later");
    let older = desk.office.bench.opened_again();
    assert!(!goes_somewhere(&older));
    older.set(project(ProjectId::made_at(9), "desk")).unwrap();
    renames("of later", "destination");
    let again = desk.office.bench.opened_again();
    assert_eq!(destination(&again, &desk.acme), desk.destination());
    assert!(goes_somewhere(&again));

    renames("destination", "of later");
    let extension = desk.acme.id.to_string();
    let older = desk.office.bench.opened_again();
    older.set(Change::RemoveExtension { extension }).unwrap();
    renames("of later", "destination");
    let again = desk.office.bench.opened_again();
    assert_eq!(destination(&again, &desk.acme), None);
}

#[tokio::test]
async fn of_two_the_one_that_was_chosen_last_counts() {
    let desk = Desk::opens().await;
    desk.picks(SHOP).await;
    let picked = desk.destination().unwrap();
    let database = Connection::open(desk.office.bench.database()).unwrap();
    for (since_ms, is_the_extensions) in [(picked.since_ms - 1, true), (picked.since_ms + 1, false)]
    {
        let to = collector("localhost:4318", None);
        let export = json!({"to": to, "since_ms": since_ms}).to_string();
        let sql = "INSERT OR REPLACE INTO settings VALUES ('export', '', ?1)";
        database.execute(sql, [export]).unwrap();
        let again = desk.office.bench.opened_again();
        let goes_to = again.index().state.threads_go_to();
        let is = matches!(goes_to, Some(GoesTo::Extension { .. }));
        assert_eq!(is, is_the_extensions, "{goes_to:?}");
        let state = again.index().state;
        assert_eq!(state.destinations.is_empty(), !is);
        assert_eq!(state.export.is_none(), is);
    }
}

#[tokio::test]
async fn what_waits_never_goes_out_as_somebody_elses_with_the_same_address() {
    let desk = Desk::opens().await;
    let dana = Some("dana@acme.dev");
    desk.acme.has_user_id(Some("7"));
    desk.acme.signs_in_as(dana).await;
    desk.picks(SHOP).await;
    desk.has_one_waiting(4);
    desk.acme.signs_in_as(dana).await;
    assert!(desk.destination().is_some());
    assert_eq!(desk.office.waiting(), 1);
    desk.acme.has_user_id(Some("8"));
    desk.acme.signs_in_as(dana).await;
    assert_eq!(desk.destination(), None);
    assert_eq!(desk.office.waiting(), 0);
}

#[tokio::test]
async fn a_turn_is_of_whoever_is_signed_in_where_it_goes() {
    let desk = Desk::opens().await;
    let whose = || {
        let gateway = desk.gateway();
        gateway.with(|core| super::super::user_id(&core.view()))
    };
    for (who, id) in [("dana@acme.dev", "7"), ("kim@acme.dev", "8")] {
        desk.acme.has_user_id(Some(id));
        desk.acme.signs_in_as(Some(who)).await;
        assert_eq!(whose(), None, "nothing goes there yet");
        desk.picks(SHOP).await;
        assert_eq!(whose().as_deref(), Some(id));
    }
    let elsewhere = collector("localhost:4318", None);
    desk.office.sets(elsewhere, None).unwrap();
    assert_eq!(whose(), None, "that isn't an account's");
}

#[tokio::test]
async fn user_name_only_resolves_for_extension_destination() {
    let desk = Desk::opens().await;
    let whose_name = || {
        let gateway = desk.gateway();
        gateway.with(|core| super::super::user_name(&core.view()))
    };
    desk.acme.has_user_id(Some("7"));
    desk.acme.has_user_name(Some("Dana Dev"));
    desk.acme.signs_in_as(Some("dana@acme.dev")).await;
    assert_eq!(whose_name(), None);
    desk.picks(SHOP).await;
    assert_eq!(whose_name().as_deref(), Some("Dana Dev"));
    let elsewhere = collector("localhost:4318", None);
    desk.office.sets(elsewhere, None).unwrap();
    assert_eq!(whose_name(), None, "never resolved for GoesTo::Yours");
}
