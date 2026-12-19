use super::{requests::as_if_older, *};
use meh_link::api::Report;

const ROUNDS: usize = 40;
const AT_ONCE: usize = 50;

fn named(net: &Net, name: &str) -> ProjectId {
    let id = ProjectId::made_at(1);
    let name = name.to_owned();
    net.gateway.set(Op::Project { id, name }).unwrap();
    id
}

async fn hears_of(news: &mut Stream<News>, index: &mut Index, project: ProjectId) -> usize {
    let mut whole = 0;
    let hears = async {
        while !index.state.projects.contains_key(&project) {
            let heard = news.next().await.unwrap();
            whole += usize::from(matches!(heard, News::All { .. }));
            index.apply(heard);
        }
    };
    soon(hears).await;
    whole
}

#[tokio::test(flavor = "multi_thread")]
async fn who_reads_slowly_gets_everything_again_and_holds_up_nobody() {
    let net = Net::new().await;
    let quick = net.join("quick", DeviceKind::App).await;
    let slow = net.join("slow", DeviceKind::App).await;
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let worker = worker.paired().device;
    let (link, _orders) = net.gateway.link(worker);
    let mut slowly = slow.follow(FollowNews::default()).await.unwrap();
    let mut quickly = quick.follow(FollowNews::default()).await.unwrap();
    let mut index = Index::default();
    index.apply(soon(quickly.next()).await.unwrap());
    let words = "a device says a lot ".repeat(500);
    for round in 0..ROUNDS {
        let says = |at| WorkerInfo {
            problems: vec![format!("{round} {at} {words}")],
            ..WorkerInfo::default()
        };
        let reports = (0..AT_ONCE).map(|at| Report::Info { info: says(at) });
        let reports = reports.collect();
        assert!(net.gateway.report(worker, link, reports).unwrap());
        let last = says(AT_ONCE - 1).problems;
        let hears = async {
            while index.workers.get(&worker).map(|info| &info.problems) != Some(&last) {
                let heard = quickly.next().await.unwrap();
                assert!(!matches!(heard, News::All { .. }), "it keeps up");
                index.apply(heard);
            }
        };
        soon(hears).await;
    }
    let last = named(&net, "last");
    assert_eq!(hears_of(&mut quickly, &mut index, last).await, 0);
    assert_eq!(index, net.gateway.index());

    let mut index = Index::default();
    let whole = hears_of(&mut slowly, &mut index, last).await;
    assert!(whole > 1, "it got everything again");
    assert_eq!(index, net.gateway.index());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_that_changes_while_it_connects_is_missed() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let changing = {
        let gateway = net.gateway.clone();
        meh_telemetry::blocking(move || {
            for at in 0..200 {
                let id = ProjectId::made_at(at);
                let name = format!("project {at}");
                gateway.set(Op::Project { id, name }).unwrap();
            }
        })
    };
    let last = ProjectId::made_at(1000);
    let mut reading = vec![];
    while !changing.is_finished() && reading.len() < 20 {
        let mut news = app.follow(FollowNews::default()).await.unwrap();
        reading.push(tokio::spawn(async move {
            let mut index = Index::default();
            hears_of(&mut news, &mut index, last).await;
            index.state
        }));
    }
    changing.await.unwrap();
    let name = "last".to_owned();
    net.gateway.set(Op::Project { id: last, name }).unwrap();
    for reads in reading {
        assert_eq!(reads.await.unwrap(), net.gateway.index().state);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_app_and_an_older_gateway_get_the_same() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let older = as_if_older(&net, &app).await;
    let index = net.gateway.index();
    assert_eq!(app.ask(GetIndex {}).await.unwrap(), index);
    assert_eq!(older.ask(GetIndex {}).await.unwrap(), index);
    assert_eq!(app.get::<Index>("/v1/index").await.unwrap(), index);
    for mut news in [
        app.follow(FollowNews::default()).await.unwrap(),
        older.follow(FollowNews::default()).await.unwrap(),
        app.stream::<News>("/v1/news").await.unwrap(),
    ] {
        let News::All { index } = soon(news.next()).await.unwrap() else {
            panic!("everything comes first");
        };
        assert!(index.apps[&app.paired().device].online);
        let last = named(&net, "last");
        hears_of(&mut news, &mut index.clone(), last).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_thats_out_hears_no_more_and_isnt_let_in_again() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let id = app.paired().device;
    let mut news = app.follow(FollowNews::default()).await.unwrap();
    soon(news.next()).await.unwrap();
    net.gateway.set(Op::DeviceGone { id }).unwrap();
    named(&net, "a secret one");
    let ends = async {
        while let Ok(heard) = news.next().await {
            let text = serde_json::to_string(&heard).unwrap();
            assert!(!text.contains("a secret one"));
        }
    };
    soon(ends).await;
    let refused = app
        .follow(FollowNews::default())
        .await
        .map(drop)
        .unwrap_err();
    assert!(matches!(refused, ClientError::Refused { .. }), "{refused}");
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let refused = worker
        .follow(FollowNews::default())
        .await
        .map(drop)
        .unwrap_err();
    assert!(refused.to_string().contains("only a client"), "{refused}");
}
