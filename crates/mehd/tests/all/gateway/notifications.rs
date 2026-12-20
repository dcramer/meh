use super::{requests::as_if_older, *};
use meh_link::api::notifications::{
    ClearNotifications, Happened, ListNotifications, Notification, NotificationPage,
    ReadNotifications, SayHere, SeeNotifications,
};

const MINUTE: u64 = 60 * 1000;

fn now_ms() -> u64 {
    let since = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    since.as_millis() as u64
}

impl Remote {
    fn unread(&self) -> BTreeMap<ThreadId, Notification> {
        self.net.gateway.index().notifications.unread
    }

    async fn unread_when(
        &self,
        is_wanted: impl Fn(&BTreeMap<ThreadId, Notification>) -> bool,
    ) -> BTreeMap<ThreadId, Notification> {
        meh_testing::until(async || self.unread(), is_wanted).await
    }

    async fn tell(&self, thread: ThreadId, command: ThreadCommand) {
        let path = format!("/v1/threads/{thread}");
        self.app.post::<Value>(&path, &command).await.unwrap();
    }

    async fn page(&self, after: Option<&str>, limit: usize) -> NotificationPage {
        let after = after.map(str::to_owned);
        let limit = Some(limit);
        let asked = ListNotifications { after, limit };
        self.app.ask(asked).await.unwrap()
    }

    async fn all(&self) -> Vec<Notification> {
        self.page(None, 50).await.items
    }

    async fn finished(&self, text: &str) -> ThreadId {
        let thread = self.start(text).await;
        settled(self.desk.worker()).await;
        let is_unread = async || {
            let index = self.net.gateway.index();
            index.threads[&thread].summary.is_unread()
        };
        meh_testing::until(is_unread, |is| *is).await;
        thread
    }

    fn after_minutes(&self, minutes: u64) {
        let later = now_ms() + minutes * MINUTE;
        self.net.gateway.tick(later);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_thread_is_in_the_list_until_its_read_on_any_device() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let phone = remote.net.join("phone", DeviceKind::Phone).await;
    let thread = remote.finished("one").await;
    assert!(remote.unread().is_empty(), "you may be about to read it");
    remote.after_minutes(6);
    let is_there = |index: &Index| index.notifications.unread.contains_key(&thread);
    until(&mut news, &mut index, is_there).await;
    assert_eq!(remote.unread()[&thread].what, Happened::Finished);

    let upto = index.threads[&thread].summary.unread.unwrap();
    let read = ThreadCommand::Read { upto };
    let path = format!("/v1/threads/{thread}");
    phone.post::<Value>(&path, &read).await.unwrap();
    until(&mut news, &mut index, |index| {
        !is_there(index) && index.threads[&thread].summary.unread.is_none()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_you_read_in_time_never_was_a_notification() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.finished("one").await;
    remote
        .tell(thread, ThreadCommand::Read { upto: 1_000 })
        .await;
    remote.after_minutes(6);
    assert!(remote.unread().is_empty());
    assert_eq!(remote.all().await, []);
}

#[tokio::test(flavor = "multi_thread")]
async fn all_of_them_are_read_at_once_but_not_a_question() {
    let remote = remote().await;
    remote.ready().await;
    let (one, two) = (remote.finished("one").await, remote.finished("two").await);
    let worker = remote.desk.worker();
    let asks = remote.finished("three").await;
    let asked = worker.ask_user(asks, "Which?".into(), vec![], None);
    asked.await.unwrap();
    remote
        .unread_when(|unread| unread.get(&asks).is_some_and(|it| it.what.needs_you()))
        .await;
    remote.after_minutes(6);
    let unread = remote.unread_when(|unread| unread.len() == 3).await;

    let ids = unread.into_values().map(|it| it.id).collect();
    remote.app.ask(ReadNotifications { ids }).await.unwrap();
    let left = remote.unread_when(|unread| unread.len() == 1).await;
    assert!(left.contains_key(&asks));
    for thread in [one, two] {
        let summary = worker.summary(thread).unwrap();
        assert_eq!(summary.unread, None, "reading is one act");
    }

    let all = remote.all().await;
    assert_eq!(all.len(), 3, "read ones are still there");
    assert_eq!(all.iter().filter(|it| it.read_ms.is_some()).count(), 2);
    let first = remote.page(None, 2).await;
    assert_eq!(first.next.as_ref(), Some(&first.items[1].id));
    let rest = remote.page(first.next.as_deref(), 2).await;
    assert_eq!(rest.next, None);
    assert_eq!([first.items, rest.items].concat(), all);
}

#[tokio::test(flavor = "multi_thread")]
async fn clearing_leaves_what_needs_you_and_what_you_havent_seen() {
    let remote = remote().await;
    let (mut news, mut index) = remote.ready().await;
    let (read, seen) = (remote.finished("one").await, remote.finished("two").await);
    let (unseen, asks) = (
        remote.finished("three").await,
        remote.finished("four").await,
    );
    let worker = remote.desk.worker();
    let asked = worker.ask_user(asks, "Which?".into(), vec![], None);
    asked.await.unwrap();
    remote
        .unread_when(|unread| unread.get(&asks).is_some_and(|it| it.what.needs_you()))
        .await;
    remote.after_minutes(6);
    let unread = remote.unread_when(|unread| unread.len() == 4).await;
    let upto = 1_000;
    remote.tell(read, ThreadCommand::Read { upto }).await;

    let ids = [seen, asks].map(|thread| unread[&thread].id.clone()).into();
    remote.app.ask(ClearNotifications { ids }).await.unwrap();
    let mut left: Vec<_> = remote.all().await.iter().map(|it| it.thread).collect();
    left.sort_unstable();
    let mut wanted = vec![unseen, asks];
    wanted.sort_unstable();
    assert_eq!(left, wanted);
    assert_eq!(worker.summary(seen).unwrap().unread, None);
    let is_cleared = |index: &Index| index.notifications.cleared_ms > 0;
    until(&mut news, &mut index, is_cleared).await;

    remote.tell(seen, ThreadCommand::Unread).await;
    remote
        .unread_when(|unread| unread.contains_key(&seen))
        .await;
    remote.tell(seen, ThreadCommand::Read { upto }).await;
    let all = remote.all().await;
    assert!(all.iter().any(|it| it.thread == seen), "it's new again");

    let gateway = &remote.net.gateway;
    let folder = remote.net.dir.join("atlas");
    let again = Gateway::open(&folder, gateway.id(), gateway.key().clone(), "atlas").unwrap();
    let kept = again.index().notifications.cleared_ms;
    assert_eq!(kept, gateway.index().notifications.cleared_ms);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_cleared_doesnt_come_back_with_its_device() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.finished("one").await;
    remote.after_minutes(6);
    remote.link.abort();
    let is_offline = async || !remote.net.gateway.index().workers[&remote.worker].online;
    meh_testing::until(is_offline, |is| *is).await;
    let ids = remote.unread().into_values().map(|it| it.id).collect();
    remote.app.ask(ClearNotifications { ids }).await.unwrap();

    let worker = remote.desk.worker();
    assert!(worker.summary(thread).unwrap().unread.is_some());
    let _link = link_to(&remote.client, &remote.desk);
    let unread = async || worker.summary(thread).unwrap().unread;
    meh_testing::until(unread, Option::is_none).await;
    remote.after_minutes(12);
    assert!(remote.unread().is_empty());
    assert_eq!(remote.all().await, []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_archived_itself_is_read_and_unread_without_its_device() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.finished("one").await;
    let archived = EventKind::Archived {
        why: Archived::Merged,
    };
    let worker = remote.desk.worker();
    worker.record(thread, archived).await.unwrap();
    let is_archived = |it: &Notification| matches!(it.what, Happened::Archived { .. });
    remote
        .unread_when(|unread| unread.get(&thread).is_some_and(is_archived))
        .await;

    remote.link.abort();
    let is_offline = async || !remote.net.gateway.index().workers[&remote.worker].online;
    meh_testing::until(is_offline, |is| *is).await;
    remote.tell(thread, ThreadCommand::Read { upto: 0 }).await;
    assert!(remote.unread().is_empty());
    remote.tell(thread, ThreadCommand::Unread).await;
    let unread = remote.unread();
    assert!(is_archived(&unread[&thread]));
    assert_eq!(remote.all().await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_a_device_thats_off_is_read_and_its_device_hears_of_it_later() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.finished("one").await;
    remote.after_minutes(6);
    remote.link.abort();
    let is_offline = async || !remote.net.gateway.index().workers[&remote.worker].online;
    meh_testing::until(is_offline, |is| *is).await;
    remote
        .tell(thread, ThreadCommand::Read { upto: 1_000 })
        .await;
    let summary = || remote.net.gateway.index().threads[&thread].summary.clone();
    assert_eq!((summary().unread, remote.unread().len()), (None, 0));

    let worker = remote.desk.worker();
    assert!(worker.summary(thread).unwrap().unread.is_some());
    let _link = link_to(&remote.client, &remote.desk);
    let unread = async || worker.summary(thread).unwrap().unread;
    meh_testing::until(unread, Option::is_none).await;
    assert!(remote.unread().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subthread_nobody_waits_for_is_unread_until_its_parent_is_read() {
    let remote = remote().await;
    remote.ready().await;
    tokio::spawn(remote.desk.clone().follow());
    let parent = remote.finished("one").await;
    remote
        .tell(parent, ThreadCommand::Read { upto: 1_000 })
        .await;
    let child = remote.start_below(Some(parent), "two").await;
    let is_unread = async || {
        let index = remote.net.gateway.index();
        index.threads[&child].summary.is_unread()
    };
    meh_testing::until(is_unread, |is| *is).await;
    remote.after_minutes(6);
    assert!(remote.unread().contains_key(&child));

    remote
        .tell(parent, ThreadCommand::Read { upto: 1_000 })
        .await;
    assert!(remote.unread().is_empty());
    assert_eq!(remote.desk.worker().summary(child).unwrap().unread, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_you_archive_yourself_isnt_news() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.finished("one").await;
    remote.after_minutes(6);
    assert_eq!(remote.unread().len(), 1);
    let archive = ThreadCommand::Archive {
        drop_folders: vec![],
    };
    remote.tell(thread, archive).await;
    remote.unread_when(BTreeMap::is_empty).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn notifications_are_there_after_a_restart_and_go_after_a_month() {
    let remote = remote().await;
    remote.ready().await;
    let thread = remote.finished("one").await;
    remote.after_minutes(6);
    remote.app.ask(SeeNotifications {}).await.unwrap();
    let before = remote.net.gateway.index().notifications;
    assert!(before.seen_ms > 0);

    let gateway = &remote.net.gateway;
    let folder = remote.net.dir.join("atlas");
    let again = || Gateway::open(&folder, gateway.id(), gateway.key().clone(), "atlas").unwrap();
    let mut kept = again().index().notifications;
    assert_eq!(kept.seen_ms, before.seen_ms);
    if kept.unread.is_empty() {
        let restarted = again();
        restarted.tick(now_ms() + 6 * MINUTE);
        kept = restarted.index().notifications;
    }
    assert!(kept.unread.contains_key(&thread));

    gateway.tick(now_ms() + 31 * 24 * 60 * MINUTE);
    assert!(remote.unread().is_empty());
    assert_eq!(remote.all().await, []);
}

async fn finished_rings(news: &mut Stream<News>) -> (String, Vec<ThreadId>) {
    soon(async {
        loop {
            if let News::Alert {
                why: Why::Finished,
                text,
                threads,
                ..
            } = news.next().await.unwrap()
            {
                return (text, threads);
            }
        }
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_that_finished_while_you_were_away_ring_together_and_once() {
    let remote = remote().await;
    let (mut news, _) = remote.ready().await;
    let one = remote.finished("one").await;
    let two = remote.finished("two").await;
    remote.after_minutes(7);
    let (_, mut threads) = finished_rings(&mut news).await;
    threads.sort_unstable();
    let mut both = vec![one, two];
    both.sort_unstable();
    assert_eq!(threads, both);
    let three = remote.finished("three").await;
    remote.after_minutes(8);
    let (text, threads) = finished_rings(&mut news).await;
    assert_eq!((&*text, threads), ("Finished", vec![]), "{three} by itself");
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_just_before_a_finished_thread_is_listed_still_rings() {
    let remote = remote().await;
    let (mut news, _) = remote.ready().await;
    let thread = remote.finished("one").await;
    let finished_ms = remote.net.gateway.index().threads[&thread]
        .summary
        .last_active_ms;
    meh_testing::until(async || now_ms(), |now| *now > finished_ms + 1).await;
    remote.app.ask(SayHere {}).await.unwrap();
    let gateway = &remote.net.gateway;
    gateway.tick(finished_ms + 5 * MINUTE + 1);
    remote.after_minutes(6);
    let (text, _) = finished_rings(&mut news).await;
    assert_eq!(text, "Finished");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_nobody_could_hear_rings_once_an_app_connects() {
    let remote = remote().await;
    let (news, _) = remote.ready().await;
    drop(news);
    let own = remote.app.paired().device;
    let is_closed = async || !remote.net.gateway.index().apps[&own].online;
    meh_testing::until(is_closed, |is| *is).await;
    let thread = remote.finished("one").await;
    let worker = remote.desk.worker();
    let asked = worker.ask_user(thread, "Which?".into(), vec![], None);
    asked.await.unwrap();
    remote
        .unread_when(|unread| unread.contains_key(&thread))
        .await;

    let mut news = remote.app.follow(FollowNews::default()).await.unwrap();
    drop(news.next().await);
    remote.after_minutes(0);
    assert!(alerted(&mut news).await.contains("Which?"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_rings_once_you_left_your_computer() {
    let remote = remote().await;
    let (mut news, _) = remote.ready().await;
    let phone = remote.net.join("phone", DeviceKind::Phone).await;
    let mut its = phone.follow(FollowNews::default()).await.unwrap();
    drop(its.next().await);
    remote.app.ask(SayHere {}).await.unwrap();
    let thread = remote.finished("one").await;
    let worker = remote.desk.worker();
    let ask = |what: &str| worker.ask_user(thread, what.into(), vec![], None);
    ask("Which?").await.unwrap();
    assert!(alerted(&mut news).await.contains("Which?"));
    remote.finished("two").await;
    remote.after_minutes(7);
    finished_rings(&mut its).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_app_and_an_older_gateway_have_the_same_notifications() {
    let remote = remote().await;
    remote.ready().await;
    let threads = [remote.finished("one").await, remote.finished("two").await];
    remote.after_minutes(6);
    let older = as_if_older(&remote.net, &remote.app).await;
    older.ask(SayHere {}).await.unwrap();
    older.ask(SeeNotifications {}).await.unwrap();
    assert!(remote.net.gateway.index().notifications.seen_ms > 0);

    let all = remote.all().await;
    let one = |after| ListNotifications {
        after,
        limit: Some(1),
    };
    let first = older.ask(one(None)).await.unwrap();
    let second = older.ask(one(first.next)).await.unwrap();
    let none = older.ask(one(second.next)).await.unwrap();
    assert_eq!([first.items, second.items].concat(), all);
    assert_eq!((none.items.len(), none.next), (0, None));

    let ids = vec![remote.unread()[&threads[0]].id.clone()];
    older.ask(ReadNotifications { ids }).await.unwrap();
    assert!(!remote.unread().contains_key(&threads[0]));
    let ids = vec![remote.unread()[&threads[1]].id.clone()];
    older.ask(ClearNotifications { ids }).await.unwrap();
    assert!(remote.unread().is_empty());
    assert_eq!(remote.all().await, []);
}
