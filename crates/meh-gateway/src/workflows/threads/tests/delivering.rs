use super::{
    super::{archive_thread, send_paused},
    *,
};
use crate::{
    Keep, Step, While,
    components::threads::{NewQueuedMessage, get_blob},
    workflows::{
        for_agents::{self, AgentGateway},
        threads::{Sent, send_or_queue},
    },
};
use axum::body::to_bytes;
use meh_link::{
    api::{
        HeldMessage, PutAway, WorkerRequest,
        members::{RemoveDevice, ReplaceDevice, ResumeDevice, SuspendDevice},
        threads::{ArchiveThread, GetBlob, SendPaused},
        worker_rpc,
    },
    icons::sum_of,
    pairing::DeviceKind,
    rpc::read,
};
use meh_proto::{
    content::{Data, Looks},
    event::{Archived, Sender},
    id::BlobId,
};
use std::collections::BTreeSet;

const MOVED_ON: &str = "There's a newer message.";
const ASKED: &str = "There's a question first.";
const BEHIND: &str = "The one before it wasn't sent.";
const ALONE: &str = "The one before it was removed.";

pub(super) struct Queue {
    pub(super) home: Home,
    pub(super) phone: DeviceId,
}

#[derive(Debug, PartialEq)]
pub(super) struct Came {
    pub(super) order: u64,
    pub(super) by: Option<DeviceId>,
    pub(super) command: ThreadCommand,
}

pub(super) fn id(at: u64) -> MessageId {
    format!("{at:026}").parse().unwrap()
}

fn edit(at: u64) -> EditId {
    format!("{at:026}").parse().unwrap()
}

pub(super) fn send(at: u64, words: &str, seen: Option<u64>) -> ThreadCommand {
    ThreadCommand::Send {
        id: Some(id(at)),
        content: vec![Block::text(words)],
        from: None,
        seen,
        saw: BTreeSet::new(),
    }
}

fn send_after(ahead: &[u64], at: u64, words: &str) -> ThreadCommand {
    let mut its = send(at, words, Some(5));
    if let ThreadCommand::Send { saw, .. } = &mut its {
        saw.extend(ahead.iter().map(|at| id(*at)));
    }
    its
}

fn parent() -> Sender {
    Sender {
        thread: format!("{:026}", 7).parse().unwrap(),
        title: "Parent".into(),
    }
}

fn tell(at: u64, words: &str) -> ThreadCommand {
    let mut its = send(at, words, None);
    if let ThreadCommand::Send { from, .. } = &mut its {
        *from = Some(parent());
    }
    its
}

fn begin(at: u64, who: u64) -> ThreadCommand {
    ThreadCommand::BeginEdit {
        message: id(at),
        edit: edit(who),
    }
}

fn leave(at: u64, who: u64) -> ThreadCommand {
    ThreadCommand::LeaveEdit {
        message: id(at),
        edit: edit(who),
    }
}

fn rewords(at: u64, words: &str) -> ThreadCommand {
    ThreadCommand::Edit {
        message: id(at),
        content: vec![Block::text(words)],
        edit: None,
    }
}

fn takes_back(at: u64) -> ThreadCommand {
    ThreadCommand::Remove { message: id(at) }
}

impl Queue {
    pub(super) fn before_any_thread() -> Self {
        let home = Home::new();
        let phone = joins(&home.gateway, 8, "phone", DeviceKind::Phone);
        home.works();
        Self { home, phone }
    }

    pub(super) fn while_its_off() -> Self {
        let queue = Self::before_any_thread();
        queue.is_at(5);
        queue.home.is_off();
        queue
    }

    pub(super) fn at(&self, seq: u64) -> Summary {
        let mut its = self.home.its();
        its.seq = seq;
        its
    }

    pub(super) fn is_at(&self, seq: u64) {
        let its = [(self.home.start.id, self.at(seq))];
        self.home.has(&self.home.near, &its);
    }

    pub(super) fn comes_back_at(&mut self, seq: u64) {
        let its = [(self.home.start.id, self.at(seq))];
        self.home.comes_back_with(&its);
    }

    pub(super) fn laptop(&self) -> DeviceId {
        self.home.laptop.id
    }

    pub(super) fn who(&self, by: DeviceId) -> Caller {
        self.home.gateway.lets_in(by, &[Scope::Operate]).unwrap()
    }

    pub(super) async fn writes(&self, by: DeviceId, at: u64, words: &str, seen: Option<u64>) {
        let asked = SendMessage {
            thread: self.home.start.id,
            id: id(at),
            content: vec![Block::text(words)],
            seen,
        };
        let sent = send_message(self.home.gateway.clone(), self.who(by), asked);
        soon(sent).await.unwrap();
    }

    fn has_a_parent_elsewhere(&self) {
        let its = [(parent().thread, self.at(3))];
        self.home.has(&self.home.far, &its);
    }

    fn telling(&self, at: u64, words: &str) -> JoinHandle<PutAway> {
        let (gateway, far) = (self.home.gateway.clone(), self.home.far.id);
        let what = WorkerRequest::Thread(worker_rpc::Thread {
            thread: self.home.start.id,
            command: tell(at, words),
            parcel: None,
        });
        tokio::spawn(async move {
            let answer = for_agents::answers(&AgentGateway::new(gateway, far), what)
                .await
                .unwrap();
            read::<ThreadCommand>(answer).unwrap().unwrap()
        })
    }

    fn holds(&self, from: Option<Sender>, at: u64) -> Result<()> {
        let by = from.is_none().then(|| self.laptop());
        let written = NewQueuedMessage {
            by,
            from,
            asked_by: None,
            content: vec![Block::text("One more")],
            files: vec![],
            seen: None,
            saw_earlier: false,
        };
        let thread = self.home.start.id;
        let core = &mut self.home.gateway.core();
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            threads::enqueue_message(step, thread, id(at), written)
        })
    }

    async fn tells(&self, at: u64, words: &str) -> PutAway {
        soon(self.telling(at, words)).await.unwrap()
    }

    fn was_archived_at(&self, at_ms: u64) {
        let mut its = self.at(5);
        (its.archived, its.archived_at_ms) = (Some(Archived::ByHand), Some(at_ms));
        self.home.has(&self.home.near, &[(self.home.start.id, its)]);
    }

    pub(super) async fn edits(&self, by: DeviceId, at: u64, words: &str) -> Result<()> {
        let asked = EditMessage {
            thread: self.home.start.id,
            message: id(at),
            content: vec![Block::text(words)],
            edit: Some(edit(1)),
        };
        soon(edit_message(self.home.gateway.clone(), self.who(by), asked)).await
    }

    pub(super) async fn begins(&self, at: u64, who: u64) -> Result<()> {
        let asked = BeginEdit {
            thread: self.home.start.id,
            message: id(at),
            edit: edit(who),
        };
        let who = self.who(self.laptop());
        soon(begin_edit(self.home.gateway.clone(), who, asked)).await
    }

    pub(super) async fn leaves(&self, at: u64, who: u64) -> Result<()> {
        let asked = LeaveEdit {
            thread: self.home.start.id,
            message: id(at),
            edit: edit(who),
        };
        let who = self.who(self.laptop());
        soon(leave_edit(self.home.gateway.clone(), who, asked)).await
    }

    pub(super) async fn sends_again(&self, by: DeviceId, at: u64) -> Result<()> {
        let asked = SendPaused {
            thread: self.home.start.id,
            message: id(at),
        };
        soon(send_paused(self.home.gateway.clone(), self.who(by), asked)).await
    }

    pub(super) async fn removes(&self, at: u64) -> Result<()> {
        soon(self.home.removes(id(at))).await.unwrap()
    }

    pub(super) fn held(&self) -> Vec<HeldMessage> {
        let index = self.home.gateway.index();
        let its = index.held_messages.get(&self.home.start.id);
        its.cloned().unwrap_or_default()
    }

    pub(super) fn why_not(&self) -> Vec<Option<String>> {
        self.held().into_iter().map(|its| its.not_sent).collect()
    }

    pub(super) fn rows(&self) -> i64 {
        let db = Connection::open(self.home.bench.database()).unwrap();
        let count = "SELECT count(*) FROM held_messages";
        db.query_row(count, [], |row| row.get(0)).unwrap()
    }

    pub(super) async fn comes(&mut self) -> Came {
        loop {
            let order = self.home.near.next_order().await;
            let GatewayRequest::Thread(its) = order.what else {
                continue;
            };
            let ThreadRequest::ThreadCommand(command) = its.command else {
                continue;
            };
            return Came {
                order: order.id,
                by: order.device,
                command,
            };
        }
    }

    pub(super) async fn nothing_comes(&mut self) {
        meh_testing::comes_to_rest().await;
        let told = |what: &GatewayRequest| matches!(what, GatewayRequest::Thread(_));
        assert!(self.home.near.wasnt_asked(told));
    }

    pub(super) async fn takes(&mut self, by: DeviceId, expected: ThreadCommand) {
        let came = self.comes().await;
        assert_eq!((came.by, came.command), (Some(by), expected));
        self.answers(came.order).await;
    }

    pub(super) async fn answers(&self, order: u64) {
        let said = PutAway::default();
        self.home.near.answers(&self.home.gateway, order, &said);
        meh_testing::comes_to_rest().await;
    }

    pub(super) async fn refuses(&self, order: u64, kind: RpcErrorKind) {
        let why = RpcError::new(kind, "no");
        self.home.near.refuses(&self.home.gateway, order, why);
        meh_testing::comes_to_rest().await;
    }

    pub(super) fn sets(&self, what: impl meh_link::shared::setting::Setting) {
        self.home.gateway.set(what).unwrap();
    }
}

#[tokio::test]
async fn a_held_message_comes_from_who_wrote_it_and_with_what_they_had_seen() {
    let mut queue = Queue::while_its_off();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.writes(laptop, 10, "First", Some(3)).await;
    assert!(queue.home.gateway.index().holds_messages);
    queue.comes_back_at(5);
    queue.takes(laptop, send(10, "First", Some(3))).await;

    queue.home.is_off();
    queue.writes(phone, 11, "Second", None).await;
    queue.comes_back_at(9);
    queue.takes(phone, send(11, "Second", Some(5))).await;
    assert_eq!((queue.held(), queue.rows()), (vec![], 0));
    queue.nothing_comes().await;
}

#[tokio::test]
async fn a_message_after_one_from_another_device_doesnt_count_it_as_news() {
    let unseen = send(11, "Second", Some(4));
    for (seen, second) in [(None, send_after(&[10], 11, "Second")), (Some(4), unseen)] {
        let mut queue = Queue::while_its_off();
        let (laptop, phone) = (queue.laptop(), queue.phone);
        queue.writes(laptop, 10, "First", None).await;
        queue.writes(phone, 11, "Second", seen).await;
        queue.comes_back_at(5);
        queue.takes(laptop, send(10, "First", Some(5))).await;
        queue.takes(phone, second).await;
    }
}

#[tokio::test]
async fn an_edit_while_its_on_its_way_gets_there_too() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.comes_back_at(5);
    let came = queue.comes().await;
    queue.edits(laptop, 10, "Better").await.unwrap();
    queue.answers(came.order).await;
    queue.takes(laptop, rewords(10, "Better")).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn a_pause_while_its_on_its_way_holds_it_there_and_ends_with_the_edit() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.comes_back_at(5);
    let came = queue.comes().await;
    queue.begins(10, 1).await.unwrap();
    queue.answers(came.order).await;
    let pause = queue.comes().await;
    assert_eq!(pause.command, begin(10, 1));
    queue.leaves(10, 1).await.unwrap();
    queue.answers(pause.order).await;
    queue.takes(laptop, rewords(10, "First")).await;
    assert_eq!(queue.rows(), 0);
    queue.nothing_comes().await;
}

#[tokio::test]
async fn a_refusal_of_older_words_doesnt_count_against_newer_ones() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", Some(2)).await;
    queue.comes_back_at(5);
    let came = queue.comes().await;
    queue.edits(laptop, 10, "Better").await.unwrap();
    queue.refuses(came.order, RpcErrorKind::MovedOn).await;
    assert_eq!(queue.why_not(), [None]);
    queue.takes(laptop, send(10, "Better", Some(5))).await;
    queue.takes(laptop, rewords(10, "Better")).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn a_link_that_drops_after_it_came_sends_the_same_again() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.comes_back_at(5);
    let lost = queue.comes().await;
    assert_eq!(lost.command, send(10, "First", Some(5)));
    queue.home.is_off();
    queue.comes_back_at(8);
    let again = queue.comes().await;
    assert_eq!(again.command, lost.command);
    queue.answers(again.order).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn one_thread_that_is_stuck_doesnt_hold_up_another() {
    let mut queue = Queue::while_its_off();
    let (laptop, first) = (queue.laptop(), queue.home.start.id);
    let threads: Vec<_> = (1..=12).map(ThreadId::made_at).collect();
    let all: Vec<_> = threads.iter().map(|its| (*its, queue.at(5))).collect();
    queue.home.comes_back_with(&all);
    queue.home.is_off();
    for (at, thread) in (20..).zip(&threads) {
        queue.home.start.id = *thread;
        queue.writes(laptop, at, "Go on", None).await;
    }
    queue.home.start.id = first;
    queue.home.comes_back_with(&all);
    let mut came = BTreeSet::new();
    while came.len() < threads.len() {
        let order = queue.home.near.next_order().await;
        if let GatewayRequest::Thread(its) = order.what {
            came.insert(its.thread);
        }
    }
}

#[tokio::test]
async fn a_suspended_devices_message_waits_until_it_may_go_on() {
    let mut queue = Queue::while_its_off();
    let phone = queue.phone;
    queue.writes(phone, 10, "First", None).await;
    queue.sets(SuspendDevice { device: phone });
    queue.comes_back_at(5);
    queue.nothing_comes().await;
    assert_eq!(queue.why_not(), [None]);
    let resume = ResumeDevice {
        device: phone,
        since_ms: None,
    };
    queue.sets(resume.seen_in(&queue.home.gateway.index().state));
    queue.takes(phone, send(10, "First", Some(5))).await;
}

#[tokio::test]
async fn a_replaced_devices_messages_go_as_the_new_ones() {
    let mut queue = Queue::while_its_off();
    let (old, thread) = (queue.home.far.id, queue.home.start.id);
    let new = joins(&queue.home.gateway, 7, "gpu-7", DeviceKind::Computer);
    let written = NewQueuedMessage {
        by: Some(old),
        from: None,
        asked_by: None,
        content: vec![Block::text("First")],
        files: vec![],
        seen: Some(5),
        saw_earlier: true,
    };
    let saves = |does: &mut dyn FnMut(&mut Step) -> Result<()>| {
        let gateway = &queue.home.gateway;
        gateway.with(|core| core.save(While::ItsTheGateway, Keep::ForSure, |step| does(step)))
    };
    let mut written = Some(written);
    saves(&mut |step| threads::enqueue_message(step, thread, id(10), written.take().unwrap()))
        .unwrap();
    saves(&mut |step| step.replace(&ReplaceDevice { device: new, old })).unwrap();
    queue.comes_back_at(5);
    queue.takes(new, send(10, "First", Some(5))).await;
}

#[tokio::test]
async fn a_thread_deleted_meanwhile_takes_what_waits_for_it_along() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.comes_back_at(5);
    let came = queue.comes().await;
    let thread = queue.home.start.id;
    let gone = Report::ThreadGone { thread };
    queue.home.near.reports(&queue.home.gateway, gone);
    queue.answers(came.order).await;
    assert_eq!((queue.held(), queue.rows()), (vec![], 0));
    queue.nothing_comes().await;
}

#[tokio::test]
async fn a_held_message_is_in_the_log_once() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    let before = queue.home.bench.audited().len();
    queue.writes(laptop, 10, "First", None).await;
    queue.comes_back_at(5);
    queue.takes(laptop, send(10, "First", Some(5))).await;
    let log = queue.home.bench.audited();
    assert_eq!(log.len(), before + 1, "{log:?}");
}

#[tokio::test]
async fn what_is_sent_again_doesnt_hide_a_question_from_the_one_behind_it() {
    let mut queue = Queue::while_its_off();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.writes(laptop, 10, "First", None).await;
    queue.writes(phone, 11, "Second", None).await;
    queue.comes_back_at(7);
    let came = queue.comes().await;
    queue.refuses(came.order, RpcErrorKind::Asked).await;
    let whys = [ASKED, BEHIND].map(|why| Some(why.to_owned()));
    assert_eq!(queue.why_not(), whys);
    queue.nothing_comes().await;

    queue.sends_again(laptop, 10).await.unwrap();
    queue.takes(laptop, send(10, "First", Some(7))).await;
    queue.takes(laptop, rewords(10, "First")).await;
    queue.takes(phone, send_after(&[10], 11, "Second")).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn a_removal_while_its_on_its_way_goes_there_at_once() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.writes(queue.phone, 11, "Second", None).await;
    queue.comes_back_at(5);
    let sent = queue.comes().await;
    queue.removes(10).await.unwrap();
    assert_eq!(queue.held().len(), 1);
    let removal = queue.comes().await;
    assert_eq!(removal.command, takes_back(10));
    queue.answers(removal.order).await;
    queue.answers(sent.order).await;
    let second = send_after(&[10], 11, "Second");
    queue.takes(queue.phone, second).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn new_words_the_agent_didnt_get_stay_and_hold_up_what_follows() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.writes(laptop, 11, "Second", None).await;
    queue.comes_back_at(5);
    let sent = queue.comes().await;
    queue.edits(laptop, 10, "Better").await.unwrap();
    queue.answers(sent.order).await;
    let change = queue.comes().await;
    queue.refuses(change.order, RpcErrorKind::Taken).await;
    let whys = ["It got this before you changed it.", BEHIND];
    assert_eq!(queue.why_not(), whys.map(|why| Some(why.to_owned())));
    queue.nothing_comes().await;

    queue.removes(10).await.unwrap();
    let removal = queue.comes().await;
    queue.refuses(removal.order, RpcErrorKind::Taken).await;
    assert_eq!(queue.why_not(), [Some(ALONE.to_owned())]);
    queue.sends_again(laptop, 11).await.unwrap();
    queue.takes(laptop, send_after(&[10], 11, "Second")).await;
    queue.takes(laptop, rewords(11, "Second")).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn a_message_removed_while_its_device_is_off_never_goes_even_if_sent_twice() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.begins(10, 1).await.unwrap();
    for _ in 0..2 {
        queue.writes(laptop, 11, "Second", None).await;
    }
    assert_eq!(queue.held().len(), 2);
    queue.removes(11).await.unwrap();
    queue.writes(laptop, 11, "Second", None).await;
    assert_eq!(queue.held().len(), 1);

    queue.home.restarts();
    queue.home.works();
    assert_eq!(queue.held()[0].edits, BTreeSet::from([edit(1)]));
    queue.comes_back_at(5);
    let mut came = [queue.comes().await, queue.comes().await];
    came.sort_by_key(|its| its.by.is_some());
    let [removal, pause] = came;
    assert_eq!(removal.command, takes_back(11));
    assert_eq!(pause.command, begin(10, 1));
    queue.answers(removal.order).await;
    queue.answers(pause.order).await;
    queue.nothing_comes().await;
    queue.edits(laptop, 10, "Better").await.unwrap();
    queue.takes(laptop, send(10, "Better", Some(5))).await;
    queue.takes(laptop, rewords(10, "Better")).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn removing_what_wasnt_sent_leaves_the_next_alone_and_only_that() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    for (at, words) in [(10, "First"), (11, "Second"), (12, "Third"), (13, "Fourth")] {
        queue.writes(laptop, at, words, None).await;
    }
    assert!(
        queue
            .held()
            .is_sorted_by(|one, next| one.at_ms < next.at_ms)
    );
    queue.comes_back_at(5);
    let came = queue.comes().await;
    queue.refuses(came.order, RpcErrorKind::MovedOn).await;
    queue.removes(11).await.unwrap();
    let whys = |whys: &[&str]| -> Vec<_> { whys.iter().map(|it| Some((*it).into())).collect() };
    assert_eq!(queue.why_not(), whys(&[MOVED_ON, BEHIND, BEHIND]));
    queue.removes(10).await.unwrap();
    assert_eq!(queue.why_not(), whys(&[ALONE, BEHIND]));
    for removed in [11, 10] {
        let came = queue.comes().await;
        assert_eq!(came.command, takes_back(removed));
        queue.answers(came.order).await;
    }
    queue.sends_again(laptop, 12).await.unwrap();
    assert_eq!(queue.why_not(), [None, None]);
    queue
        .takes(laptop, send_after(&[10, 11], 12, "Third"))
        .await;
    queue.takes(laptop, rewords(12, "Third")).await;
    queue
        .takes(laptop, send_after(&[10, 11, 12], 13, "Fourth"))
        .await;
}

#[tokio::test]
async fn a_removed_devices_messages_dont_go_unless_someone_sends_them_again() {
    let mut queue = Queue::while_its_off();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.writes(phone, 10, "First", None).await;
    queue.writes(laptop, 11, "Second", None).await;
    queue.writes(phone, 12, "Third", None).await;
    queue.sets(RemoveDevice { device: phone });
    let removed = "The device it's from was removed.";
    let whys = [removed, BEHIND, removed].map(|why| Some(why.to_owned()));
    assert_eq!(queue.why_not(), whys);
    queue.comes_back_at(5);
    queue.nothing_comes().await;

    queue.sends_again(laptop, 10).await.unwrap();
    queue.takes(laptop, send(10, "First", Some(5))).await;
    queue.takes(laptop, rewords(10, "First")).await;
    queue.takes(laptop, send_after(&[10], 11, "Second")).await;
    queue.nothing_comes().await;
    assert_eq!(queue.why_not(), [Some(removed.to_owned())]);
}

#[tokio::test]
async fn a_suspended_devices_message_doesnt_hold_up_the_others() {
    let mut queue = Queue::while_its_off();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.writes(phone, 10, "First", None).await;
    queue.writes(laptop, 11, "Second", None).await;
    queue.sets(SuspendDevice { device: phone });
    queue.comes_back_at(5);
    let second = send_after(&[10], 11, "Second");
    queue.takes(laptop, second).await;
    queue.nothing_comes().await;
    assert_eq!(queue.why_not(), [None]);
}

#[tokio::test]
async fn a_pause_gets_there_though_the_link_dropped_and_ends_once_everyone_left() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.comes_back_at(5);
    let lost = queue.comes().await;
    assert_eq!(lost.command, send(10, "First", Some(5)));
    queue.home.is_off();
    queue.begins(10, 1).await.unwrap();
    queue.begins(10, 2).await.unwrap();
    queue.comes_back_at(8);
    queue.takes(laptop, begin(10, 1)).await;
    queue.takes(laptop, begin(10, 2)).await;
    queue.nothing_comes().await;

    queue.leaves(10, 1).await.unwrap();
    queue.takes(laptop, leave(10, 1)).await;
    queue.nothing_comes().await;
    queue.leaves(10, 2).await.unwrap();
    queue.takes(laptop, lost.command).await;
    queue.takes(laptop, rewords(10, "First")).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn new_words_it_didnt_get_go_as_a_new_message_which_isnt_news_to_the_next() {
    let mut queue = Queue::while_its_off();
    let (laptop, phone) = (queue.laptop(), queue.phone);
    queue.writes(laptop, 10, "First", None).await;
    queue.writes(phone, 11, "Second", None).await;
    queue.comes_back_at(5);
    let sent = queue.comes().await;
    queue.edits(laptop, 10, "Better").await.unwrap();
    queue.answers(sent.order).await;
    let change = queue.comes().await;
    queue.refuses(change.order, RpcErrorKind::Taken).await;

    queue.sends_again(laptop, 10).await.unwrap();
    let again = queue.comes().await;
    let ThreadCommand::Send {
        id: Some(new),
        content,
        ..
    } = again.command
    else {
        panic!("{again:?}");
    };
    assert_ne!(new, id(10));
    assert_eq!(content, [Block::text("Better")]);
    queue.answers(again.order).await;
    let second = queue.comes().await;
    let ThreadCommand::Send { saw, .. } = second.command else {
        panic!("{second:?}");
    };
    assert_eq!(saw, BTreeSet::from([id(10), new]));
    queue.answers(second.order).await;
    assert_eq!(queue.rows(), 0);
}

#[tokio::test]
async fn removing_twice_while_its_off_is_fine_and_what_was_removed_cant_change() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.comes_back_at(5);
    queue.comes().await;
    queue.home.is_off();
    queue.begins(10, 1).await.unwrap();
    queue.removes(10).await.unwrap();
    queue.removes(10).await.unwrap();
    queue.leaves(10, 1).await.unwrap();
    assert!(queue.edits(laptop, 10, "Better").await.is_err());
    queue.comes_back_at(8);
    let removal = queue.comes().await;
    assert_eq!(removal.command, takes_back(10));
    queue.answers(removal.order).await;
    queue.nothing_comes().await;
}

#[tokio::test]
async fn a_message_removed_before_its_first_request_gives_up_stays_removed() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.comes_back_at(5);
    let asked = SendMessage {
        thread: queue.home.start.id,
        id: id(10),
        content: vec![Block::text("First")],
        seen: None,
    };
    let sending = send_message(queue.home.gateway.clone(), queue.who(laptop), asked);
    let sending = tokio::spawn(sending);
    queue.comes().await;
    let thread = queue.home.start.id;
    let gateway = &queue.home.gateway;
    let written = NewQueuedMessage {
        by: Some(laptop),
        from: None,
        asked_by: None,
        content: vec![Block::text("First")],
        files: vec![],
        seen: Some(5),
        saw_earlier: true,
    };
    let queued = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            threads::enqueue_message(step, thread, id(10), written)
        })
    });
    queued.unwrap();
    queue.home.is_off();
    queue.removes(10).await.unwrap();
    tokio::time::pause();
    sending.await.unwrap().unwrap();
    assert_eq!(queue.held(), []);
}

#[tokio::test]
async fn sending_again_brings_an_archived_thread_back() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.comes_back_at(5);
    let came = queue.comes().await;
    queue.refuses(came.order, RpcErrorKind::Archived).await;
    let mut archived = queue.at(6);
    archived.archived = Some(Archived::ByHand);
    let its = [(queue.home.start.id, archived)];
    queue.home.has(&queue.home.near, &its);
    queue.home.is_off();
    queue.sends_again(laptop, 10).await.unwrap();
    assert_eq!(queue.home.listed().summary.archived, None);
}

#[tokio::test]
async fn new_words_get_there_though_nobody_knew_it_had_come() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.edits(laptop, 10, "Better").await.unwrap();
    queue.comes_back_at(8);
    queue.takes(laptop, send(10, "Better", Some(5))).await;
    queue.takes(laptop, rewords(10, "Better")).await;
    assert_eq!(queue.rows(), 0);
    queue.nothing_comes().await;
}

#[tokio::test]
async fn leaving_an_edit_only_the_device_knew_of_ends_its_pause() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "First", None).await;
    queue.leaves(10, 1).await.unwrap();
    queue.comes_back_at(8);
    queue.takes(laptop, send(10, "First", Some(5))).await;
    queue.takes(laptop, rewords(10, "First")).await;
    assert_eq!(queue.rows(), 0);
    queue.nothing_comes().await;
}

#[tokio::test]
async fn an_agents_message_waits_too_and_comes_from_its_thread() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.has_a_parent_elsewhere();
    queue.writes(laptop, 10, "First", None).await;
    assert!(queue.tells(11, "Second").await.is_held);
    assert!(queue.tells(11, "Second").await.is_held, "asked again");
    let held = queue.held();
    assert_eq!((held.len(), held[1].by), (2, None));
    assert_eq!(held[1].from, Some(parent()));

    queue.comes_back_at(5);
    queue.takes(laptop, send(10, "First", Some(5))).await;
    let came = queue.comes().await;
    assert_eq!((came.by, came.command), (None, tell(11, "Second")));
    queue.answers(came.order).await;
    assert_eq!(queue.rows(), 0);
    queue.nothing_comes().await;
}

#[tokio::test]
async fn people_can_only_remove_or_send_again_what_an_agent_wrote() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.has_a_parent_elsewhere();
    queue.tells(10, "First").await;
    queue.tells(11, "Second").await;
    let before = queue.held();
    assert_eq!(
        kind(queue.edits(laptop, 10, "Better").await),
        RpcErrorKind::Other
    );
    assert_eq!(kind(queue.begins(10, 1).await), RpcErrorKind::Other);
    assert_eq!(queue.held(), before);

    queue.comes_back_at(5);
    let came = queue.comes().await;
    queue.refuses(came.order, RpcErrorKind::Other).await;
    let came = queue.comes().await;
    assert_eq!(came.command, tell(11, "Second"));
    queue.home.is_off();
    queue.removes(11).await.unwrap();
    queue.sends_again(laptop, 10).await.unwrap();
    assert_eq!(queue.held(), before[..1]);
}

#[tokio::test]
async fn an_agents_message_isnt_in_line_with_peoples() {
    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.has_a_parent_elsewhere();
    queue.writes(laptop, 10, "First", None).await;
    queue.tells(11, "Second").await;
    queue.writes(laptop, 12, "Third", None).await;
    queue.comes_back_at(5);
    let came = queue.comes().await;
    queue.refuses(came.order, RpcErrorKind::MovedOn).await;
    let (moved_on, behind) = (Some(MOVED_ON.to_owned()), Some(BEHIND.to_owned()));
    assert_eq!(queue.why_not(), [moved_on.clone(), None, behind.clone()]);
    let came = queue.comes().await;
    assert_eq!(came.command, tell(11, "Second"));
    queue.refuses(came.order, RpcErrorKind::Other).await;

    let telling = queue.telling(13, "Fourth");
    let came = queue.comes().await;
    assert_eq!(came.command, tell(13, "Fourth"));
    queue.answers(came.order).await;
    assert!(!soon(telling).await.unwrap().is_held);

    queue.removes(11).await.unwrap();
    assert_eq!(queue.why_not(), [moved_on, behind]);
    queue.removes(10).await.unwrap();
    assert_eq!(queue.why_not(), [Some(ALONE.to_owned())]);
}

#[tokio::test]
async fn an_agents_message_from_after_the_archiving_goes_though_the_link_dropped() {
    let mut queue = Queue::while_its_off();
    queue.has_a_parent_elsewhere();
    queue.comes_back_at(5);
    queue.was_archived_at(1);
    let telling = queue.telling(10, "First");
    queue.comes().await;
    queue.home.is_off();
    tokio::time::pause();
    assert!(telling.await.unwrap().is_held);
    tokio::time::resume();
    queue.comes_back_at(5);
    queue.was_archived_at(1);
    let came = queue.comes().await;
    assert_eq!(came.command, tell(10, "First"));
    queue.answers(came.order).await;
    assert_eq!(queue.held(), []);
}

#[tokio::test]
async fn an_older_device_isnt_told_twice_what_an_agent_wrote() {
    let mut queue = Queue::while_its_off();
    queue.has_a_parent_elsewhere();
    queue.home.is_older = true;
    queue.comes_back_at(5);
    queue.home.says_hello(&queue.home.near, true);
    queue.is_at(5);
    queue.home.is_off();
    queue.tells(10, "First").await;
    queue.comes_back_at(5);
    queue.comes().await;
    queue.home.is_off();
    meh_testing::comes_to_rest().await;
    let why = Some("It may have arrived.".to_owned());
    assert_eq!(queue.why_not(), [why]);
    queue.comes_back_at(5);
    queue.nothing_comes().await;
}

#[tokio::test]
async fn an_agents_message_waits_for_its_device_to_be_let_back_in() {
    let mut queue = Queue::while_its_off();
    let far = queue.home.far.id;
    queue.has_a_parent_elsewhere();
    queue.tells(10, "First").await;
    let gone = Report::ThreadGone {
        thread: parent().thread,
    };
    queue.home.far.reports(&queue.home.gateway, gone);
    let index = queue.home.gateway.index();
    assert!(!index.threads.contains_key(&parent().thread));
    queue.sets(SuspendDevice { device: far });
    queue.comes_back_at(5);
    queue.nothing_comes().await;
    assert_eq!(queue.why_not(), [None]);
    queue.sets(RemoveDevice { device: far });
    let removed = "The device it's from was removed.";
    assert_eq!(queue.why_not(), [Some(removed.to_owned())]);
    queue.nothing_comes().await;
}

#[tokio::test]
async fn an_agents_message_doesnt_reopen_a_thread_archived_since() {
    let mut queue = Queue::while_its_off();
    let (laptop, thread) = (queue.laptop(), queue.home.start.id);
    queue.has_a_parent_elsewhere();
    queue.tells(10, "First").await;
    let archive = ArchiveThread { thread };
    let archives = archive_thread(queue.home.gateway.clone(), queue.who(laptop), archive);
    soon(archives).await.unwrap();
    queue.comes_back_at(5);
    let came = queue.comes().await;
    let archive = ThreadCommand::Archive;
    assert_eq!(came.command, archive);
    queue.answers(came.order).await;
    let archived = "This thread was archived.".to_owned();
    assert_eq!(queue.why_not(), [Some(archived)]);
    queue.nothing_comes().await;

    queue.sends_again(laptop, 10).await.unwrap();
    let came = queue.comes().await;
    assert_eq!(came.command, ThreadCommand::Restore);
    queue.answers(came.order).await;
    let came = queue.comes().await;
    assert_eq!((came.by, came.command), (None, tell(10, "First")));
}

#[tokio::test]
async fn an_agents_message_reopens_a_thread_that_was_archived_before() {
    let mut queue = Queue::while_its_off();
    let (laptop, thread) = (queue.laptop(), queue.home.start.id);
    queue.has_a_parent_elsewhere();
    let archive = ArchiveThread { thread };
    let archives = archive_thread(queue.home.gateway.clone(), queue.who(laptop), archive);
    soon(archives).await.unwrap();
    queue.tells(10, "First").await;
    assert!(queue.home.listed().summary.archived.is_none());
    queue.comes_back_at(5);
    let came = queue.comes().await;
    assert_eq!(came.command, ThreadCommand::Restore);
    queue.answers(came.order).await;
    let came = queue.comes().await;
    assert_eq!(came.command, tell(10, "First"));
}

#[tokio::test]
async fn files_are_refused_while_the_device_is_off_and_reopen_nothing() {
    let mut queue = Queue::while_its_off();
    queue.comes_back_at(5);
    queue.was_archived_at(1);
    queue.home.is_off();
    let sent = Sent {
        id: id(10),
        content: vec![Block::text("First")],
        from: Some(parent()),
        asked_by: Some(queue.home.far.id),
        seen: None,
    };
    let parcel = FileBundle {
        id: ParcelId::made_at(1),
        from: parent().thread,
        files: vec![],
    };
    let thread = queue.home.start.id;
    let told = send_or_queue(&queue.home.gateway, None, thread, sent, Some(parcel));
    assert!(soon(told).await.unwrap_err().is_off());
    assert!(queue.held().is_empty());
    assert!(queue.home.listed().summary.archived.is_some());
}

fn picture(base64: impl Into<String>) -> Block {
    Block::Image {
        mime: "image/png".into(),
        data: Data::Base64(base64.into()),
        name: None,
        looks: Looks::default(),
    }
}

pub(super) fn big() -> Block {
    picture("aGlo".repeat(5000))
}

pub(super) fn big_as_kept() -> Block {
    let mut picture = big();
    picture.media_mut()[0].looks.mark = Some(sum_of("hih".repeat(5000).as_bytes()));
    picture
}

fn with(what: Block, command: ThreadCommand) -> ThreadCommand {
    let mut command = command;
    if let ThreadCommand::Send { content, .. } | ThreadCommand::Edit { content, .. } = &mut command
    {
        content.insert(0, what);
    }
    command
}

impl Queue {
    async fn sends_a_picture(&self, by: DeviceId, at: u64, words: &str) {
        let asked = SendMessage {
            thread: self.home.start.id,
            id: id(at),
            content: vec![big(), Block::text(words)],
            seen: None,
        };
        let sent = send_message(self.home.gateway.clone(), self.who(by), asked);
        soon(sent).await.unwrap();
    }

    fn blob(&self) -> BlobId {
        let held = &self.held()[0].content[0];
        let Block::Image {
            data: Data::Blob { id, bytes, .. },
            ..
        } = held
        else {
            panic!("{held:?}");
        };
        assert_eq!(*bytes, 15_000);
        *id
    }

    async fn reads(&self, thread: ThreadId, blob: BlobId) -> Result<Vec<u8>> {
        let who = self.who(self.laptop());
        let asked = GetBlob {
            thread,
            blob,
            from: 0,
            mark: String::new(),
        };
        let sent = soon(get_blob(self.home.gateway.clone(), who, asked)).await?;
        Ok(to_bytes(sent.body, usize::MAX).await.unwrap().to_vec())
    }

    pub(super) fn files(&self) -> i64 {
        let db = Connection::open(self.home.bench.database()).unwrap();
        let count = "SELECT count(*) FROM held_files";
        db.query_row(count, [], |row| row.get(0)).unwrap()
    }
}

#[tokio::test]
async fn a_held_picture_is_apart_and_arrives_whole_with_the_words_it_has_by_then() {
    let mut queue = Queue::while_its_off();
    let (laptop, thread) = (queue.laptop(), queue.home.start.id);
    queue.sends_a_picture(laptop, 10, "Look").await;
    queue.sends_a_picture(laptop, 10, "Look").await;
    assert_eq!(queue.files(), 1, "the same one again");
    let blob = queue.blob();
    let bytes = "hih".repeat(5000).into_bytes();
    assert_eq!(queue.reads(thread, blob).await.unwrap(), bytes);
    let elsewhere = queue.reads(ThreadId::made_at(9), blob).await;
    elsewhere.unwrap_err();

    queue.edits(laptop, 10, "Look here").await.unwrap();
    assert_eq!((queue.blob(), queue.files()), (blob, 1));
    queue.comes_back_at(5);
    let came = queue.comes().await;
    let sent = with(big_as_kept(), send(10, "Look here", Some(5)));
    assert_eq!(came.command, sent);
    queue.edits(laptop, 10, "Look there").await.unwrap();
    queue.answers(came.order).await;
    let edit = with(big_as_kept(), rewords(10, "Look there"));
    queue.takes(laptop, edit).await;
    assert_eq!((queue.rows(), queue.files()), (0, 0));
}

#[tokio::test]
async fn a_picture_goes_with_its_message_also_under_a_new_id() {
    let queue = Queue::while_its_off();
    queue.sends_a_picture(queue.laptop(), 10, "Look").await;
    queue.removes(10).await.unwrap();
    assert_eq!(queue.files(), 0);

    let mut queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.sends_a_picture(laptop, 10, "Look").await;
    queue.edits(laptop, 10, "Look here").await.unwrap();
    queue.comes_back_at(5);
    let came = queue.comes().await;
    queue.answers(came.order).await;
    let came = queue.comes().await;
    queue.refuses(came.order, RpcErrorKind::Taken).await;
    let before = queue.held()[0].id;

    queue.home.is_off();
    queue.sends_again(laptop, 10).await.unwrap();
    let now = queue.held()[0].id;
    assert!(now != before);
    assert_eq!(queue.files(), 1);
    queue.comes_back_at(6);
    let ThreadCommand::Send { id, content, .. } = queue.comes().await.command else {
        panic!("it's sent anew");
    };
    assert_eq!((id, &content[0]), (Some(now), &big_as_kept()));
}

#[tokio::test]
async fn a_message_whose_picture_cant_be_read_isnt_sent_without_it() {
    let missing = "DELETE FROM held_files";
    let damaged = "UPDATE held_files SET mime = CAST(x'ff' AS TEXT)";
    for harm in [missing, damaged] {
        let mut queue = Queue::while_its_off();
        queue.has_a_parent_elsewhere();
        queue.sends_a_picture(queue.laptop(), 10, "Look").await;
        queue.tells(11, "Second").await;
        let db = Connection::open(queue.home.bench.database()).unwrap();
        db.execute(harm, []).unwrap();
        queue.comes_back_at(5);
        let came = queue.comes().await;
        assert_eq!(
            came.command,
            tell(11, "Second"),
            "it doesn't hold up others"
        );
        let why = Some("What's attached can't be read.".to_owned());
        assert_eq!(queue.why_not(), [why, None]);
    }
}

#[tokio::test]
async fn an_agent_adds_nothing_to_what_a_person_filled() {
    let queue = Queue::while_its_off();
    let fills = (1000..).take_while(|at| queue.holds(None, *at).is_ok());
    assert_eq!(fills.count(), 100);
    let why = queue.holds(Some(parent()), 2000).unwrap_err().to_string();
    assert!(why.contains("too many messages"), "{why}");
}

#[tokio::test]
async fn an_agent_that_never_stops_writing_leaves_room_for_what_a_person_writes() {
    let queue = Queue::while_its_off();
    let ends = |from: Option<Sender>, start: u64| {
        let went = (start..).take_while(|at| queue.holds(from.clone(), *at).is_ok());
        went.count()
    };
    assert_eq!(ends(Some(parent()), 1000), 50);
    assert_eq!(ends(None, 2000), 50);
    let why = queue.holds(None, 3000).unwrap_err().to_string();
    assert!(why.contains("too many messages"), "{why}");
    assert_eq!((queue.held().len(), queue.rows()), (100, 100));
    queue.holds(None, 2000).unwrap();
    queue.removes(1000).await.unwrap();
    queue.holds(None, 3000).unwrap();
}

#[tokio::test]
async fn a_held_clear_never_brings_an_archived_thread_back() {
    let queue = Queue::while_its_off();
    let laptop = queue.laptop();
    queue.writes(laptop, 10, "/goal clear", None).await;
    let thread = queue.home.start.id;
    let archive = ArchiveThread { thread };
    let archives = archive_thread(queue.home.gateway.clone(), queue.who(laptop), archive);
    soon(archives).await.unwrap();
    let why = queue.sends_again(laptop, 10).await.unwrap_err();
    assert!(
        why.to_string().contains("there's no goal to clear"),
        "{why}"
    );
    let index = queue.home.gateway.index();
    assert!(index.threads[&thread].summary.archived.is_some());
}
