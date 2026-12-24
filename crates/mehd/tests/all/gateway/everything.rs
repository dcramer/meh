use super::*;
use meh_link::api::Report;

const ROUNDS: usize = 40;
const AT_ONCE: usize = 50;

async fn named(net: &Net, name: &str) -> ProjectId {
    let id = ProjectId::made_at(1);
    let name = name.to_owned();
    change(&net.itself(), [Asks::Project { id, name }]).await;
    id
}

fn shown_to_an_app(net: &Net) -> Index {
    let mut index = net.gateway.index();
    index.state.only_facts();
    index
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
    let mut slowly = slow.follow(FollowNews::OURS).await.unwrap();
    let mut quickly = quick.follow(FollowNews::OURS).await.unwrap();
    let mut index = Index::default();
    index.apply(soon(quickly.next()).await.unwrap());
    let words = "a device says a lot ".repeat(100);
    for round in 0..ROUNDS {
        let says = |at| WorkerInfo {
            problems: vec![format!("{round} {at} {words}"); 5],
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
    let last = named(&net, "last").await;
    assert_eq!(hears_of(&mut quickly, &mut index, last).await, 0);
    assert_eq!(index, shown_to_an_app(&net));

    let mut index = Index::default();
    let whole = hears_of(&mut slowly, &mut index, last).await;
    assert!(whole > 1, "it got everything again");
    assert_eq!(index, shown_to_an_app(&net));
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_that_changes_while_it_connects_is_missed() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let itself = net.itself();
    let changing = tokio::spawn(async move {
        for at in 0..50 {
            let id = ProjectId::made_at(at);
            let name = format!("project {at}");
            change(&itself, [Asks::Project { id, name }]).await;
        }
    });
    let last = ProjectId::made_at(1000);
    let mut reading = vec![];
    while !changing.is_finished() && reading.len() < 20 {
        let mut news = app.follow(FollowNews::OURS).await.unwrap();
        reading.push(tokio::spawn(async move {
            let mut index = Index::default();
            hears_of(&mut news, &mut index, last).await;
            index.state
        }));
    }
    changing.await.unwrap();
    let name = "last".to_owned();
    change(&net.itself(), [Asks::Project { id: last, name }]).await;
    for reads in reading {
        assert_eq!(reads.await.unwrap(), shown_to_an_app(&net).state);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_thats_out_hears_no_more_and_isnt_let_in_again() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let id = app.paired().device;
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
    soon(news.next()).await.unwrap();
    change(&net.itself(), [Asks::RemoveDevice(id)]).await;
    named(&net, "a secret one").await;
    let ends = async {
        while let Ok(heard) = news.next().await {
            let text = serde_json::to_string(&heard).unwrap();
            assert!(!text.contains("a secret one"));
        }
    };
    soon(ends).await;
    let refused = app.follow(FollowNews::OURS).await.map(drop).unwrap_err();
    assert!(matches!(refused, ClientError::Refused { .. }), "{refused}");
    let worker = net.join("gpu-01", DeviceKind::Computer).await;
    let refused = worker.follow(FollowNews::OURS).await.map(drop).unwrap_err();
    assert!(refused.to_string().contains("only a client"), "{refused}");
}
