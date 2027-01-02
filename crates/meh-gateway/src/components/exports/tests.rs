mod picked;

use super::{
    sending::send,
    turn::tests::used,
    wire::{Any, Request as Traces, WireSpan},
};
use crate::{
    GatewayError,
    base::{
        secrets::SecretId,
        work::{Failed, Next, Then},
    },
    test_harness::{Bench, Worker, at_once, hello, project, summary},
    workflows::for_agents::AgentGateway,
};
use axum::{
    Router,
    body::Bytes,
    extract::State as Shared,
    http::{HeaderMap, StatusCode, Uri},
};
use meh_link::{
    api::{
        GatewayRequest, Hidden, Scope, WorkerInfo,
        exports::{RemoveExport, SetExport, TryExport},
        usage::{Ended, TurnUsed},
        worker_rpc,
    },
    shared::{ExportTo, State},
};
use meh_proto::{
    compact_events::Turn,
    content::Block,
    event::{CheckedOut, Event, EventKind, TurnEnd, Usage},
    id::{MessageId, ProfileId, ProjectId, ThreadId},
};
use prost::Message;
use std::sync::{Arc, LazyLock, Mutex};
use tokio::net::TcpListener;

static NOW: LazyLock<u64> = LazyLock::new(crate::now_ms);

#[derive(Default)]
struct Took {
    says: Option<(StatusCode, &'static str)>,
    asked: Vec<(String, HeaderMap, Vec<WireSpan>)>,
}

#[derive(Clone, Default)]
struct Receiver(Arc<Mutex<Took>>);

impl Receiver {
    async fn starts() -> (Self, String) {
        let receiver = Self::default();
        let router = Router::new().fallback(takes).with_state(receiver.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(listener, router).await });
        (receiver, at)
    }

    fn says(&self, says: Option<(StatusCode, &'static str)>) {
        self.0.lock().unwrap().says = says;
    }

    fn took(&self) -> Vec<(String, HeaderMap, Vec<WireSpan>)> {
        std::mem::take(&mut self.0.lock().unwrap().asked)
    }
}

async fn takes(
    Shared(receiver): Shared<Receiver>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, [(&'static str, &'static str); 1], String) {
    let mut its = receiver.0.lock().unwrap();
    let sent = headers.get("x-key").map(|key| key.to_str().unwrap());
    let echo = format!("no team has {} here\nmore", sent.unwrap_or("this"));
    let traces = Traces::decode(body).unwrap();
    let scopes = traces.resources.into_iter().flat_map(|its| its.scopes);
    let spans = scopes.flat_map(|its| its.spans).collect();
    its.asked.push((uri.path().to_owned(), headers, spans));
    let (status, wait) = its.says.unwrap_or((StatusCode::OK, "0"));
    let says = match status {
        StatusCode::OK => String::new(),
        _ => echo,
    };
    (status, [("retry-after", wait)], says)
}

struct Office {
    bench: Bench,
    worker: Worker,
    thread: ThreadId,
    turn: Vec<Event>,
}

impl Office {
    fn opens() -> Self {
        Self::on(Bench::new())
    }

    fn on(bench: Bench) -> Self {
        let gateway = &bench.gateway;
        let worker = Worker::joins(gateway, 2);
        let TurnUsed { thread, target, .. } = a_turn();
        let shop = target.project().unwrap();
        gateway.set(project(shop, "shop")).unwrap();
        let its = [(thread, (shop, summary(ProfileId::made_at(1))))];
        worker.reports(gateway, hello(WorkerInfo::default(), its));
        let id = MessageId::made_at(1);
        let content = |text: &str| vec![Block::text(text)];
        let kinds = [
            EventKind::UserMessage {
                id,
                content: content("my key is sk-ant-1234567890"),
                device: None,
                queued: false,
                from: None,
                artifact: None,
                reply_to: None,
            },
            EventKind::TurnStarted,
            EventKind::AgentMessage {
                id,
                content: content("Done"),
            },
            EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
        ];
        let at = |(seq, kind)| Event {
            seq,
            at_ms: 1000 * seq,
            kind,
        };
        Self {
            bench,
            worker,
            thread,
            turn: (1..).zip(kinds).map(at).collect(),
        }
    }

    fn sets(&self, to: ExportTo, key: Option<&str>) -> Result<(), GatewayError> {
        let gateway = &self.bench.gateway;
        let you = gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
        let key = key.map(|key| Hidden(key.into()));
        at_once(super::requests::set_export(
            gateway.clone(),
            you,
            SetExport { to, key },
        ))?;
        self.bench.edits(|state| {
            if let Some(export) = &mut state.export {
                export.since_ms = *NOW - 100;
            }
        })
    }

    fn ends(&self, turn: TurnUsed) {
        let gateway = &self.bench.gateway;
        let turns = vec![TurnUsed {
            number: turn.seq,
            ..turn
        }];
        let ledger = "ledger".to_owned();
        let used = worker_rpc::TurnsUsed { ledger, turns };
        AgentGateway::new(gateway.clone(), self.worker.id)
            .record_turns(&used)
            .unwrap();
    }

    fn waiting(&self) -> usize {
        let count = "SELECT count(*) FROM exporting";
        let waiting: Result<i64, GatewayError> = (self.bench.gateway).with(|core| {
            core.view()
                .read(|db| Ok(db.query_row(count, [], |row| row.get(0))?))
        });
        usize::try_from(waiting.unwrap()).unwrap()
    }

    async fn sends(&mut self) -> Result<Next, Failed> {
        let turn = Turn {
            first: 1,
            last: 4,
            events: vec![],
            checked_out: None,
        };
        self.sends_what(turn, false).await
    }

    async fn sends_what(&mut self, turn: Turn, waits: bool) -> Result<Next, Failed> {
        let sending = tokio::spawn(send(self.bench.gateway.clone()));
        self.is_read(turn, waits).await;
        meh_testing::soon(sending).await.unwrap()
    }

    async fn is_read(&mut self, turn: Turn, waits: bool) {
        let gateway = self.bench.gateway.clone();
        let order = self
            .worker
            .is_asked(|it| matches!(it, GatewayRequest::Turn(_)));
        let order = order.await;
        self.worker.answers(&gateway, order, &Some(turn));
        if waits {
            return;
        }
        let read = self.worker.is_asked(|it| match it {
            GatewayRequest::Read(read) => !read.brief && read.after == 0,
            _ => false,
        });
        let order = read.await;
        self.worker.answers(&gateway, order, &self.turn);
    }
}

fn a_turn() -> TurnUsed {
    TurnUsed {
        seq: 4,
        ended_ms: *NOW,
        ..used(Ended::Finished, &[])
    }
}

fn collector(at: &str, header: Option<&str>) -> ExportTo {
    ExportTo::OpenTelemetry {
        address: format!("http://{at}"),
        header: header.map(Into::into),
    }
}

#[tokio::test]
async fn a_finished_turn_goes_to_sentry_once_and_in_its_own_words() {
    let (receiver, at) = Receiver::starts().await;
    let mut office = Office::opens();
    office.ends(TurnUsed {
        ended_ms: *NOW - 500,
        seq: 1,
        ..a_turn()
    });
    let dsn = format!("http://public@{at}/42");
    office.sets(ExportTo::Sentry { dsn }, None).unwrap();
    office.ends(TurnUsed {
        ended_ms: *NOW - 101,
        seq: 2,
        ..a_turn()
    });
    assert_eq!(office.waiting(), 0, "those ended before it was on");
    office.ends(a_turn());
    office.ends(a_turn());
    assert_eq!(office.waiting(), 1);
    assert_eq!(office.sends().await, Ok(Next::Usual));
    assert_eq!(office.waiting(), 0);
    office.ends(a_turn());
    assert_eq!(office.waiting(), 0, "it was sent before");

    let took = receiver.took();
    let [(path, headers, spans)] = &took[..] else {
        panic!("{took:?}")
    };
    assert_eq!(path, "/api/42/integration/otlp/v1/traces");
    assert_eq!(headers["x-sentry-auth"], "sentry sentry_key=public");
    assert_eq!(headers["content-type"], "application/x-protobuf");
    let root = spans.iter().find(|span| span.parent.is_empty()).unwrap();
    let said = |name: &str| {
        let its = root.attributes.iter().find(|its| its.key == name);
        match its.and_then(|its| its.value.clone()?.is) {
            Some(Any::Text(text)) => text,
            other => panic!("{name} is {other:?}"),
        }
    };
    assert_eq!(said("gen_ai.conversation.id"), office.thread.to_string());
    assert_eq!(said("meh.project"), "shop");
    let asked = said("gen_ai.input.messages");
    assert!(asked.contains("sk-ant-1234567890"), "nothing is taken out");
}

#[tokio::test]
async fn a_turn_waits_a_moment_to_hear_which_commit_it_ended_at() {
    let (receiver, at) = Receiver::starts().await;
    let a_while_ago = *NOW - 60_000;
    for (ended_ms, checked_out, waits) in [
        (*NOW, Some(vec![]), true),
        (*NOW, Some(vec![(2, "a1")]), true),
        (*NOW, Some(vec![(2, "a1"), (4, "b2")]), false),
        (*NOW, Some(vec![(4, "b2")]), false),
        (*NOW, None, false),
        (a_while_ago, Some(vec![(2, "a1")]), false),
    ] {
        let mut office = Office::opens();
        office.sets(collector(&at, None), None).unwrap();
        let since = |state: &mut State| state.export.as_mut().unwrap().since_ms = a_while_ago;
        office.bench.edits(since).unwrap();
        office.ends(TurnUsed {
            ended_ms,
            ..a_turn()
        });
        let found = |(at, commit): (u64, &str)| CheckedOut {
            at,
            commit: commit.into(),
            branch: None,
            repository: None,
        };
        let known: Vec<_> = checked_out.iter().flatten().copied().collect();
        let turn = Turn {
            first: 1,
            last: 4,
            events: office.turn.clone(),
            checked_out: checked_out.map(|all| all.into_iter().map(found).collect()),
        };
        let did = office.sends_what(turn, waits).await.unwrap();
        assert_eq!(matches!(did, Next::At(_)), waits, "{did:?}");
        assert_eq!(office.waiting(), usize::from(waits));
        let took = receiver.took();
        assert_eq!(took.is_empty(), waits);
        let Some((_, _, spans)) = took.first() else {
            continue;
        };
        let root = spans.iter().find(|span| span.parent.is_empty()).unwrap();
        let its = root.attributes.iter();
        let its = its.filter(|its| its.key.starts_with("vcs."));
        let its = its.map(|its| match its.value.clone().unwrap().is {
            Some(Any::Text(text)) => (its.key.clone(), text),
            other => panic!("{other:?}"),
        });
        let names = [(2, "vcs.ref.base.revision"), (4, "vcs.ref.head.revision")];
        let expected = known.into_iter().map(|(at, commit)| {
            let (_, name) = names.iter().find(|(seq, _)| *seq == at).unwrap();
            ((*name).to_owned(), commit.to_owned())
        });
        assert_eq!(its.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn a_turn_that_couldnt_be_sent_waits_and_one_thats_refused_doesnt() {
    let (receiver, at) = Receiver::starts().await;
    let mut office = Office::opens();
    let to = collector(&at, Some("authorization"));
    assert!(office.sets(to.clone(), None).is_err(), "it needs the key");
    office.sets(to.clone(), Some("hush")).unwrap();
    office.sets(to, None).unwrap();
    office.ends(a_turn());
    receiver.says(Some((StatusCode::TOO_MANY_REQUESTS, "60")));
    let failed = office.sends().await.unwrap_err();
    assert!(matches!(failed.then, Then::NotBefore(_)), "{failed:?}");
    for (says, why, waits) in [
        (StatusCode::UNAUTHORIZED, "didn't accept the key", 1),
        (StatusCode::NOT_FOUND, "doesn't accept traces", 1),
        (StatusCode::BAD_GATEWAY, "502", 1),
        (StatusCode::BAD_REQUEST, "rejected a turn", 0),
    ] {
        receiver.says(Some((says, "x")));
        let failed = office.sends().await.unwrap_err();
        assert!(failed.why.words.contains(why), "{failed:?}");
        assert_eq!(office.waiting(), waits, "{says}");
        assert_eq!((failed.then == Then::LessOften), waits == 1);
    }
    let took = receiver.took();
    let is_sent_with =
        |(_, headers, _): &(_, HeaderMap, _)| headers["authorization"] == "Bearer hush";
    assert!(took.len() == 5 && took.iter().all(is_sent_with));

    office.bench.edits(|state| state.export = None).unwrap();
    office.sets(collector(&at, None), None).unwrap();
    assert_eq!(office.bench.holds(&SecretId::Export), None);
}

#[tokio::test]
async fn a_device_thats_off_keeps_its_turns_until_its_back_and_a_deleted_thread_doesnt() {
    let (receiver, at) = Receiver::starts().await;
    let mut office = Office::opens();
    office.sets(collector(&at, None), None).unwrap();
    office.ends(a_turn());
    let gateway = office.bench.gateway.clone();
    gateway.unlink(office.worker.id, office.worker.link);
    assert_eq!(send(gateway.clone()).await, Ok(Next::Usual));
    assert_eq!((office.waiting(), receiver.took().len()), (1, 0));
    office.worker.comes_back(&gateway);
    let sending = tokio::spawn(send(gateway.clone()));
    office
        .worker
        .is_asked(|it| matches!(it, GatewayRequest::Turn(_)))
        .await;
    gateway.unlink(office.worker.id, office.worker.link);
    let did = meh_testing::soon(sending).await.unwrap();
    assert!(matches!(did, Ok(Next::At(_))), "{did:?}");
    assert_eq!(office.waiting(), 1);
    let database = rusqlite::Connection::open(office.bench.database()).unwrap();
    database.execute("DELETE FROM threads", []).unwrap();
    assert_eq!(office.waiting(), 0);
}

#[tokio::test]
async fn one_thats_refused_never_leaves_another_behind() {
    let (receiver, at) = Receiver::starts().await;
    let mut office = Office::opens();
    office.sets(collector(&at, None), None).unwrap();
    office.ends(a_turn());
    let another = TurnUsed { seq: 8, ..a_turn() };
    office.ends(another);
    assert_eq!(office.waiting(), 2);
    receiver.says(Some((StatusCode::BAD_REQUEST, "no")));
    let gateway = office.bench.gateway.clone();
    let sending = tokio::spawn(send(gateway.clone()));
    let turn = Turn {
        first: 1,
        last: 4,
        events: vec![],
        checked_out: None,
    };
    office.is_read(turn, false).await;
    let asked = office
        .worker
        .is_asked(|it| matches!(it, GatewayRequest::Turn(_)));
    asked.await;
    gateway.unlink(office.worker.id, office.worker.link);
    let failed = meh_testing::soon(sending).await.unwrap().unwrap_err();
    assert!(failed.why.words.contains("rejected a turn"), "{failed:?}");
    assert!(matches!(failed.then, Then::Next(Next::At(_))), "{failed:?}");
    assert_eq!(office.waiting(), 1);
}

#[tokio::test]
async fn a_test_goes_the_same_way_and_says_what_went_wrong() {
    let (receiver, at) = Receiver::starts().await;
    let office = Office::opens();
    let gateway = &office.bench.gateway;
    let you = || gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap();
    let tries = async || {
        let tried = super::requests::try_export(gateway.clone(), you(), TryExport {});
        tried.await.map_err(|error| error.to_string())
    };
    assert_eq!(
        tries().await.unwrap_err(),
        "Choose where to send threads first."
    );
    office.sets(collector(&at, None), None).unwrap();
    tries().await.unwrap();
    let took = receiver.took();
    assert_eq!((took[0].0.as_str(), took[0].2.len()), ("/v1/traces", 2));
    let mut all = took[0].2.iter().flat_map(|span| &span.attributes);
    let names_a_model = all.any(|its| its.key == "gen_ai.response.model");
    assert!(!names_a_model, "Over time would count it");
    receiver.says(Some((StatusCode::FORBIDDEN, "x")));
    assert_eq!(
        tries().await.unwrap_err(),
        "127.0.0.1 didn't accept the key"
    );
    let with_a_key = collector(&at, Some("x-key"));
    office
        .sets(with_a_key, Some("Acme key-of-acme team=7"))
        .unwrap();
    receiver.says(Some((StatusCode::BAD_REQUEST, "x")));
    let why = "127.0.0.1 rejected a turn: 400 no team has ••• here";
    assert_eq!(tries().await.unwrap_err(), why);
    let removes = super::requests::remove_export(gateway.clone(), you(), RemoveExport::default());
    at_once(removes).unwrap();
    assert_eq!(gateway.index().state.export, None);
}
