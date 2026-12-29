use super::*;
use crate::test_harness::{Bench, Worker};
use meh_link::{api::worker_rpc, rpc::RpcError};

fn watch() -> gateway_rpc::Watch {
    gateway_rpc::Watch {
        thread: ThreadId::made_at(1),
        watch: true,
    }
}

#[test]
fn a_device_that_never_takes_its_orders_has_to_link_again() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let mut worker = Worker::joins(gateway, 2);
    let id = worker.id;
    let tells = |most: usize| {
        let mut core = gateway.core();
        (0..most).for_each(|_| core.view().send(id, watch()));
    };
    tells(MOST_ORDERS / 2);
    gateway.drop_silent();
    assert!(gateway.is_linked(id), "that much may wait");
    tells(MOST_ORDERS);
    gateway.drop_silent();
    assert!(!gateway.is_linked(id));

    worker.comes_back(gateway);
    tells(MOST_ORDERS + 1);
    let more = gateway.core().ask(id, None, watch());
    assert!(more.is_err_and(|error| error.is_off()));
    assert!(!gateway.is_linked(id), "who asks doesn't try again at once");
}

#[tokio::test]
async fn who_asks_a_device_that_owes_many_answers_waits_for_one() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let mut worker = Worker::joins(gateway, 2);
    let id = worker.id;
    let asks = || gateway.core().ask(id, None, watch());
    let mut awaited: Vec<_> = (0..MOST_AWAITED).map(|_| asks().unwrap()).collect();
    assert!(matches!(asks(), Err(GatewayError::Busy)));
    let reaches = || {
        let gateway = gateway.clone();
        let within = Duration::from_secs(5);
        async move { gateway.reaches(None, id, watch().into(), within).await }
    };
    let late = meh_testing::quickly(reaches()).await;
    assert!(matches!(
        late,
        Reached::Answered(Err(GatewayError::TooSlow(_)))
    ));

    assert!(worker.wasnt_asked(|_| false));
    let what = gateway_rpc::Lend::nothing();
    gateway.core().view().send(worker.id, what);
    assert!(!worker.wasnt_asked(|what| matches!(what, GatewayRequest::Lend(_))));

    let asking = tokio::spawn(reaches());
    meh_testing::comes_to_rest().await;
    awaited.pop();
    gateway.drop_silent();
    let order = worker.next_order().await.id;
    worker.answers(gateway, order, &());
    let answered = asking.await.unwrap();
    assert!(matches!(answered, Reached::Answered(Ok(_))));

    awaited.push(asks().unwrap());
    let asking = tokio::spawn(reaches());
    meh_testing::comes_to_rest().await;
    gateway.unlink(worker.id, worker.link);
    assert!(matches!(asking.await.unwrap(), Reached::Not));
}

#[test]
fn a_device_that_says_too_many_threads_doesnt_stay_linked() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let worker = Worker::joins(gateway, 2);
    let there = |from: usize, most: usize| {
        let ids = (from..from + most).map(|at| ThreadId::made_at(at as u64));
        let there = ids.map(|id| (id, There::default())).collect();
        Report::Threads {
            threads: BTreeMap::new(),
            there,
        }
    };
    let says = |report| {
        gateway
            .report(worker.id, worker.link, vec![report])
            .unwrap()
    };
    assert!(says(there(0, MOST_THREADS)));
    assert!(!says(there(MOST_THREADS, 1)));
    assert!(!gateway.is_linked(worker.id));
}

#[tokio::test]
async fn agents_that_never_stop_asking_hear_that_its_too_much() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let mut worker = Worker::joins(gateway, 2);
    let room = gateway.core().links[&worker.id].asks.clone();
    let taken = room.acquire_many_owned(MOST_ASKS as u32).await.unwrap();
    let asks = |ask| {
        let what = worker_rpc::GitHubToken {}.into();
        worker.reports(gateway, Report::Ask { ask, what });
    };
    asks(1);
    drop(taken);
    let told = loop {
        let order = worker.next_order().await;
        if let GatewayRequest::Answered(answered) = order.what {
            break answered;
        }
    };
    assert_eq!(told.ask, 1);
    let why = told.result.unwrap_err();
    assert!(why.to_string().contains("too many"), "{why}");
}

#[test]
fn a_trace_says_how_asking_a_device_failed() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let spans = meh_telemetry::testing::spans(false, || {
        let ends = async {
            let bench = Bench::new();
            let gateway = &bench.gateway;
            let mut worker = Worker::joins(gateway, 2);
            let (id, link) = (worker.id, worker.link);
            let within = Duration::from_secs(5);
            let is_watch = |what: &GatewayRequest| matches!(what, GatewayRequest::Watch(_));
            let reaches = || gateway.reaches(None, id, watch().into(), within);
            let relays = || gateway.relay_within(id, None, watch().into(), within);

            let fine = async {
                let order = worker.is_asked(is_watch).await;
                worker.answers(gateway, order, &());
            };
            let (reached, ()) = tokio::join!(reaches(), fine);
            assert!(matches!(reached, Reached::Answered(Ok(_))));

            let refuses = async {
                let order = worker.is_asked(is_watch).await;
                let why = RpcError::new(RpcErrorKind::Other, "not in /home/mia");
                worker.refuses(gateway, order, why);
            };
            let (relayed, ()) = tokio::join!(relays(), refuses);
            assert!(matches!(relayed, Err(GatewayError::Worker(_))));

            let late = meh_testing::quickly(reaches()).await;
            assert!(matches!(
                late,
                Reached::Answered(Err(GatewayError::TooSlow(_)))
            ));

            let leaves = async {
                worker.is_asked(is_watch).await;
                worker.is_asked(is_watch).await;
                gateway.unlink(id, link);
            };
            let (reached, ()) = tokio::join!(reaches(), leaves);
            assert!(matches!(reached, Reached::Lost));
            assert!(matches!(relays().await, Err(GatewayError::Offline(_))));
        };
        runtime.block_on(ends.instrument(tracing::info_span!("asked")));
    });
    let mut asked: Vec<_> = spans.iter().filter(|it| it.op == "rpc.client").collect();
    asked.sort_by_key(|span| span.began);
    let ends: Vec<_> = asked
        .iter()
        .map(|span| span.data.get("error.type").and_then(Value::as_str))
        .collect();
    let lost = Some("connection_error");
    assert_eq!(ends, [None, Some("refused"), Some("timeout"), lost, lost]);
    assert!(!format!("{asked:?}").contains("mia"));
}
