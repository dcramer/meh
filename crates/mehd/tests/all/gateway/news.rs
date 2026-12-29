use super::*;
use meh_link::{
    api::{
        Finished, News,
        devices::{FollowNews, GetIndex},
    },
    shared::Setup,
};
use meh_proto::event::SubthreadEnd;
use mehd::worker::NewThread;
use tokio::task::AbortHandle;

struct Apart {
    net: Net,
    app: Client,
    here: LocalDevice,
    there: LocalDevice,
    project: ProjectId,
    client: Client,
    link: Option<AbortHandle>,
}

impl Apart {
    async fn new() -> Self {
        let net = Net::new().await;
        let app = net.join("laptop", DeviceKind::App).await;
        let client = net.join("gpu-01", DeviceKind::Computer).await;
        let there = net.local_device(client.paired().device, "gpu-01");
        let here = net.own_local_device();
        meh_testing::until(async || here.reaches_gateway(), |is_there| *is_there).await;
        for local_device in [&here, &there] {
            tokio::spawn(local_device.clone().deliver_subthread_notifications());
        }
        net.repository();
        Self {
            net,
            app,
            here,
            there,
            project: ProjectId::made_at(1),
            client,
            link: None,
        }
    }

    async fn is_online(&self, is_online: bool) {
        let id = self.there.own();
        let online = async || {
            let index = self.net.gateway.index();
            index.workers.get(&id).is_some_and(|its| its.online)
        };
        meh_testing::until(online, |online| *online == is_online).await;
    }

    async fn links(&mut self) {
        let (client, local_device) = (self.client.clone(), self.there.clone());
        let link = link::stay_linked(client, local_device, Default::default(), |_| {});
        self.link = Some(tokio::spawn(async move { drop(link.await) }).abort_handle());
        self.is_online(true).await;
    }

    async fn goes_away(&mut self) {
        self.link.take().unwrap().abort();
        self.is_online(false).await;
    }

    async fn starts(&self, on: &LocalDevice, title: &str, parent: Option<ThreadId>) -> ThreadId {
        let new = NewThread {
            sandbox: None,
            message: None,
            is_chat: false,
            is_folder: false,
            id: ThreadId::made_at(1),
            title: Some(title.into()),
            setup: Setup::default(),
            project: self.project,
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo: self.net.dir.join("repo"),
            root: self.net.dir.join("trees"),
            from: "main".into(),
            parent,
            sender: None,
            content: vec![Block::text(title)],
            notes: Default::default(),
            not_fetched: None,
            device: None,
        };
        on.worker().create(new).await.unwrap()
    }

    async fn knows(&self, thread: ThreadId) {
        let is_known = async || self.net.gateway.index().threads.contains_key(&thread);
        meh_testing::until(is_known, |is| *is).await;
    }

    async fn hears(&self, on: &LocalDevice, parent: ThreadId, titles: &[&str]) {
        meh_testing::until(async || news(on, parent), |news| news == titles).await;
    }
}

fn news(local_device: &LocalDevice, parent: ThreadId) -> Vec<String> {
    let log = local_device.worker().after(parent, 0, 1000).unwrap();
    let news = log.into_iter().filter_map(|event| match event.kind {
        EventKind::SubthreadFinished { title, .. } => Some(title),
        _ => None,
    });
    news.collect()
}

async fn letters(local_device: &LocalDevice, are: impl Fn(&[(Finished, u32)]) -> bool) {
    let letters = async || {
        let letters = local_device.worker().letters().unwrap().next.into_iter();
        let letters = letters.map(|(letter, _)| (letter.finished, letter.tries));
        letters.collect::<Vec<_>>()
    };
    meh_testing::until(letters, |letters| are(letters)).await;
}

fn a_wait_thats_over() -> Wait {
    Wait {
        id: WaitId::made_at(1),
        what: Awaited::Time,
        text: "a minute".into(),
        until_ms: 0,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    }
}

fn is_waiting(letters: &[(Finished, u32)]) -> bool {
    letters.first().is_some_and(|(_, tries)| *tries > 0)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_connected_once_its_gateway_has_heard_from_it() {
    let mut apart = Apart::new().await;
    let is_linked = |local_device: &LocalDevice| {
        let local_device = local_device.clone();
        async move || local_device.is_linked()
    };
    let opened = apart.there.open(None).await;
    assert!(!apart.there.is_linked(), "its gateway knows nothing yet");
    drop(opened);

    apart.links().await;
    meh_testing::until(is_linked(&apart.there), |is| *is).await;
    apart.goes_away().await;
    meh_testing::until(is_linked(&apart.there), |is| !*is).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn news_waits_for_a_device_thats_off_and_comes_once_and_in_order() {
    let mut apart = Apart::new().await;
    apart.links().await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    apart.knows(parent).await;
    apart.goes_away().await;
    for title in ["One", "Two"] {
        let child = apart.starts(&apart.here, title, Some(parent)).await;
        let summary = async || apart.here.worker().summary(child).unwrap();
        meh_testing::until(summary, |its| !its.goes_on_by_itself()).await;
    }
    letters(&apart.here, is_waiting).await;
    let first = apart.here.worker().letters().unwrap().next.remove(0).0;
    assert!(news(&apart.there, parent).is_empty());

    apart.links().await;
    let titles = ["One", "Two"];
    apart.hears(&apart.there, parent, &titles).await;
    letters(&apart.here, <[_]>::is_empty).await;

    apart
        .there
        .receive_subthread_notification(first.finished)
        .await
        .unwrap();
    apart.hears(&apart.there, parent, &titles).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_gateway_waits_for_the_device_that_may_have_the_parent() {
    let mut apart = Apart::new().await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    apart.starts(&apart.here, "Child", Some(parent)).await;
    letters(&apart.here, is_waiting).await;
    apart.links().await;
    apart.hears(&apart.there, parent, &["Child"]).await;
    letters(&apart.here, <[_]>::is_empty).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn news_for_a_device_you_removed_is_dropped() {
    let apart = Apart::new().await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    apart.starts(&apart.here, "Child", Some(parent)).await;
    letters(&apart.here, is_waiting).await;
    let id = apart.there.own();
    change(&apart.net.itself(), [Asks::RemoveDevice(id)]).await;
    letters(&apart.here, <[_]>::is_empty).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn news_for_a_parent_you_deleted_is_dropped() {
    let mut apart = Apart::new().await;
    apart.links().await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    apart.knows(parent).await;
    apart.there.worker().delete(parent).await.unwrap();
    apart.starts(&apart.here, "Child", Some(parent)).await;
    let threads = async || apart.here.worker().all().unwrap();
    meh_testing::until(threads, |all| {
        !all.values().any(|(_, its)| its.goes_on_by_itself())
    })
    .await;
    letters(&apart.here, <[_]>::is_empty).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_device_sends_news_without_a_line_and_isnt_asked_to_keep_it() {
    let mut apart = Apart::new().await;
    apart.links().await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    apart.knows(parent).await;
    let older = |parent| Finished {
        thread: ThreadId::made_at(7),
        parent,
        title: "Old".into(),
        summary: "It works.".into(),
        end: SubthreadEnd::Finished,
        waits_for_you: false,
        line: None,
        question: None,
        from_project: None,
        shown: None,
    };
    let send = |parent| {
        let finished = older(parent);
        apart
            .here
            .ask(meh_link::api::gateway_rpc::Finished { finished })
    };
    send(parent).await.unwrap();
    apart.hears(&apart.there, parent, &["Old"]).await;
    let nobody = ThreadId::made_at(9);
    send(nobody).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_for_a_thread_elsewhere_outlasts_a_lost_connection() {
    let mut apart = Apart::new().await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    let wait = Wait {
        id: WaitId::made_at(1),
        what: Awaited::Threads {
            threads: vec![ThreadId::made_at(7)],
        },
        text: "\"Far\"".into(),
        until_ms: u64::MAX,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    };
    let worker = apart.there.worker();
    worker.wait(parent, wait.clone()).await.unwrap();
    worker.wait(parent, a_wait_thats_over()).await.unwrap();
    let watching = tokio::spawn(apart.there.clone().bring_facts_to_threads());
    let waits = async || apart.there.worker().summary(parent).unwrap().waits;
    let left = meh_testing::until(waits, |waits| waits.len() < 2).await;
    assert_eq!(left, [wait]);
    apart.links().await;
    let waits = async || apart.there.worker().summary(parent).unwrap().waits;
    meh_testing::until(waits, |waits| waits.is_empty()).await;
    watching.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_for_a_thread_elsewhere_outlasts_a_new_gateway() {
    let apart = Apart::new().await;
    let parent = apart.starts(&apart.here, "Parent", None).await;
    let child = apart.starts(&apart.there, "Child", Some(parent)).await;
    let wait = Wait {
        id: WaitId::made_at(1),
        what: Awaited::Threads {
            threads: vec![child],
        },
        text: "\"Child\"".into(),
        until_ms: u64::MAX,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    };
    let worker = apart.here.worker();
    worker.wait(parent, wait.clone()).await.unwrap();
    worker.wait(parent, a_wait_thats_over()).await.unwrap();
    let watching = tokio::spawn(apart.here.clone().bring_facts_to_threads());
    let waits = async || worker.summary(parent).unwrap().waits;
    let left = meh_testing::until(waits, |waits| waits.len() < 2).await;
    watching.abort();
    assert_eq!(left, [wait], "its device hasn't linked yet");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_woken_in_line_is_about_to_start_for_other_devices_too() {
    let mut apart = Apart::new().await;
    apart.links().await;
    turns_auto_fix_on(&apart.app, &apart.there).await;
    let thread = apart.starts(&apart.there, "Woken", None).await;
    let worker = apart.there.worker();
    let known = async || {
        let index = apart.net.gateway.index();
        index.threads.get(&thread).map(|its| its.summary.clone())
    };
    let is_over = |its: &Summary| its.seq > 2 && !its.goes_on_by_itself();
    meh_testing::until(known, |its| its.as_ref().is_some_and(is_over)).await;
    worker.settled().await;
    assert!(worker.hold_turns());
    let passed = just_now(&pull_request(CheckState::Passed));
    apart.there.take_pr(thread, &passed).await.unwrap();
    for minutes in [4, 8] {
        let failed = pull_request(CheckState::Failed);
        looks_after(minutes, &apart.there, thread, &failed).await;
    }
    worker.settled().await;
    assert!(worker.summary(thread).unwrap().goes_on_by_itself());
    let goes_on = |its: &Option<Summary>| its.as_ref().unwrap().goes_on_by_itself();
    meh_testing::until(known, goes_on).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_subthread_that_a_wait_is_for_is_told_once() {
    let mut apart = Apart::new().await;
    apart.links().await;
    let worker = apart.here.worker();
    let parent = apart.starts(&apart.here, "Parent", None).await;
    apart.knows(parent).await;
    worker.settled().await;
    assert!(worker.hold_turns());
    let child = apart.starts(&apart.here, "In line", Some(parent)).await;
    apart.knows(child).await;
    let wait = Wait {
        id: WaitId::made_at(1),
        what: Awaited::Threads {
            threads: vec![child],
        },
        text: "\"In line\"".into(),
        until_ms: u64::MAX,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    };
    worker.wait(parent, wait).await.unwrap();
    let watching = tokio::spawn(apart.here.clone().bring_facts_to_threads());
    worker.delete(child).await.unwrap();
    let waits = async || worker.summary(parent).unwrap().waits;
    meh_testing::until(waits, |waits| waits.is_empty()).await;
    worker.let_turns();
    let heard = async || worker.last_message(parent).unwrap().unwrap_or_default();
    let is_told = |heard: &String| heard.contains("You were waiting for");
    let heard = meh_testing::until(heard, is_told).await;
    watching.abort();
    let is_stopped = heard.contains("subthread \"In line\" was stopped");
    assert!(!(heard.contains("it was deleted") && is_stopped), "{heard}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subthread_on_another_device_is_unread_if_nobody_waits_for_it() {
    let mut apart = Apart::new().await;
    apart.links().await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    apart.knows(parent).await;
    let known = async || apart.net.gateway.index().threads[&parent].summary.clone();
    meh_testing::until(known, |its| its.seq > 2 && !its.goes_on_by_itself()).await;
    let child = apart.starts(&apart.here, "Child", Some(parent)).await;
    let unread = async || apart.here.worker().summary(child).unwrap().unread;
    meh_testing::until(unread, Option::is_some).await;
    apart.hears(&apart.there, parent, &["Child"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_stays_until_a_subthread_on_another_device_is_known_to_be_over() {
    let mut apart = Apart::new().await;
    let (id, name) = (apart.project, "api".into());
    change(&apart.net.itself(), [Asks::Project { id, name }]).await;
    apart.links().await;
    let knows_project = async || apart.there.state().projects.contains_key(&id);
    meh_testing::until(knows_project, |knows| *knows).await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    apart.knows(parent).await;
    let child = apart.starts(&apart.here, "Child", Some(parent)).await;
    apart.hears(&apart.there, parent, &["Child"]).await;
    let wait = Wait {
        until_ms: u64::MAX,
        ..a_wait_thats_over()
    };
    apart.here.worker().wait(child, wait).await.unwrap();
    let known = async || apart.net.gateway.index().threads[&child].summary.clone();
    meh_testing::until(known, Summary::goes_on_by_itself).await;

    let at_once = Archiving {
        completed_after_ms: Some(0),
        unused_after_ms: Some(0),
    };
    let there = apart.there.clone();
    let tidied = async || {
        let worker = there.worker();
        settled(worker).await;
        let upto = worker.summary(parent).unwrap().seq;
        worker.read(parent, upto).await.unwrap();
        there.archive_finished(|| at_once).await.unwrap();
        worker.summary(parent).unwrap().archived
    };
    assert_eq!(tidied().await, None, "its subthread waits");

    apart.goes_away().await;
    let worker = apart.here.worker();
    worker.archive(child, Archived::ByHand).await.unwrap();
    assert_eq!(tidied().await, None, "nobody can say how its subthread is");

    apart.links().await;
    let archived = meh_testing::until(tidied, Option::is_some).await;
    assert_eq!(archived, Some(Archived::Unused));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_hears_that_other_devices_cant_be_seen_instead_of_that_nobody_is_there() {
    let mut apart = Apart::new().await;
    apart.links().await;
    let parent = apart.starts(&apart.there, "Parent", None).await;
    apart.knows(parent).await;
    let near = apart.starts(&apart.there, "Near", Some(parent)).await;
    let far = apart.starts(&apart.here, "Far", Some(parent)).await;
    apart.knows(far).await;
    let tools = Tools::new();
    tools.connect(apart.there.clone());
    let uses = async |name: &str, arguments: Value| {
        let answer = tools.run(parent, name, arguments).await;
        answer.map_err(|problem| problem.to_string())
    };
    let all: Value = serde_json::from_str(&uses("thread_list", json!({})).await.unwrap()).unwrap();
    let all_str = all.to_string();
    assert!(all_str.contains("Near") && all_str.contains("Far"), "{all}");
    assert!(all.get("partial_error").is_none(), "{all}");

    apart.goes_away().await;
    let cant = "meh can't reach its gateway right now";
    let all: Value = serde_json::from_str(&uses("thread_list", json!({})).await.unwrap()).unwrap();
    let all_str = all.to_string();
    assert!(
        all_str.contains("Near") && !all_str.contains("Far"),
        "{all}"
    );
    assert!(
        all["partial_error"]
            .as_str()
            .is_some_and(|why| why.contains(cant)),
        "{all}"
    );
    for named in [json!(far), json!("far")] {
        let refused = uses("thread_stop", json!({"thread": named})).await;
        assert!(refused.unwrap_err().contains(cant));
    }
    let stopped = uses("thread_stop", json!({"thread": near})).await;
    assert_eq!(
        stopped,
        Err("nothing is running".to_owned()),
        "it got there"
    );
}

#[tokio::test]
async fn what_the_gateway_says_comes_squeezed() {
    let net = Net::new().await;
    let app = net.join("laptop", DeviceKind::App).await;
    let mut news = app.follow(FollowNews::OURS).await.unwrap();
    let list = news.next_message().await.unwrap();
    let (came, is) = (news.received() as usize, list.len());
    assert!(came * 3 < is * 2, "{came} bytes for {is}");
    let News::All { index } = news.read(&list).unwrap() else {
        panic!("the list comes first");
    };
    assert_eq!(app.ask(GetIndex::OURS).await.unwrap().state, index.state);
}
