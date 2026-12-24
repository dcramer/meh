use super::{
    super::{archive_thread, changing::pin_thread, start_thread},
    delivering::{Queue, big, big_as_kept, id},
    habitats::{says, uses_sandboxes},
    *,
};
use crate::gateway::{Keep, While, base::secrets::SecretId};
use meh_link::api::{
    Starting,
    mcp::Links,
    members::{RemoveDevice, ReplaceDevice, ResumeDevice, SuspendDevice},
    profiles::RemoveProfile,
    projects::RemoveProject,
    threads::{ArchiveThread, PinThread, StartedThread},
};
use meh_link::{
    habitat::{HabitatKind, Sandboxes},
    hardware::Hardware,
};
use meh_proto::extension::SINCE_AGENTS;
use std::collections::BTreeSet;

const HASNT_STARTED: &str = "this thread hasn't started yet";

struct Start {
    order: u64,
    by: Option<DeviceId>,
    start: StartThread,
}

fn words(content: &[Block]) -> String {
    let texts = content.iter().filter_map(|block| match block {
        Block::Text { text } => Some(&**text),
        _ => None,
    });
    texts.collect()
}

async fn start_comes(worker: &mut Worker) -> Start {
    loop {
        let order = worker.next_order().await;
        let its = match order.what {
            What::Start(its) | What::StartInSandbox(order::StartInSandbox { start: its }) => {
                Some(its)
            }
            _ => None,
        };
        if let Some(its) = its {
            return Start {
                order: order.id,
                by: order.device,
                start: *its.start,
            };
        }
    }
}

fn getting_ready() -> WorkerInfo {
    WorkerInfo {
        is_getting_ready: true,
        ..WorkerInfo::default()
    }
}

fn is_about_it(what: &What) -> bool {
    is_a_start(what) || matches!(what, What::Thread(_))
}

fn is_a_start(what: &What) -> bool {
    matches!(what, What::Start(_) | What::StartInSandbox(_))
}

impl Queue {
    fn while_all_are_off() -> Self {
        let mut queue = Self::before_any_thread();
        queue.home.start.may_wait = true;
        queue.home.start.message = Some(id(10));
        queue.home.is_off();
        queue.far_is_off();
        queue
    }

    fn far_is_off(&self) {
        let far = &self.home.far;
        self.home.gateway.unlink(far.id, far.link);
    }

    async fn starts_it(&self) -> Result<StartedThread> {
        let who = self.who(self.phone);
        let start = self.home.start.clone();
        soon(start_thread(self.home.gateway.clone(), who, start)).await
    }

    async fn waits_to_start() -> Self {
        let queue = Self::while_all_are_off();
        assert_eq!(queue.starts_it().await.unwrap().device, None);
        queue
    }

    fn starting(&self) -> Option<Starting> {
        let index = self.home.gateway.index();
        index.starting.get(&self.home.start.id).cloned()
    }

    fn near_is_back(&mut self) {
        self.home.near.comes_back(&self.home.gateway);
        self.home.says_hello(&self.home.near, true);
    }

    fn near_comes_back_with(&mut self, info: WorkerInfo) {
        let near = &mut self.home.near;
        near.comes_back(&self.home.gateway);
        let hello = Report::Hello {
            info,
            threads: Default::default(),
            projects: Default::default(),
            profiles: Default::default(),
            there: Default::default(),
            parts: 0,
        };
        near.reports(&self.home.gateway, hello);
    }

    fn far_is_back(&mut self) {
        self.home.far.comes_back(&self.home.gateway);
        self.home.says_hello(&self.home.far, false);
    }

    fn it_started(&self, order: u64) {
        let thread = self.home.start.id;
        self.home.near.answers(&self.home.gateway, order, &thread);
    }

    async fn its_all_there(&mut self) {
        self.nothing_comes().await;
        assert!(self.home.far.wasnt_asked(is_a_start));
        assert_eq!(
            (self.starting(), self.held(), self.rows()),
            (None, vec![], 0)
        );
    }

    fn is_forgotten(&self) {
        assert_eq!((self.starting(), self.rows()), (None, 0));
        assert!(self.held().is_empty());
    }

    async fn archives(&self) -> Result<()> {
        let thread = self.home.start.id;
        let who = self.who(self.laptop());
        let asked = ArchiveThread { thread };
        soon(archive_thread(self.home.gateway.clone(), who, asked))
            .await
            .map(drop)
    }
}

#[tokio::test]
async fn a_new_thread_waits_for_a_device_and_starts_once_with_the_words_it_has_by_then() {
    let mut queue = Queue::waits_to_start().await;
    let laptop = queue.laptop();
    assert_eq!(queue.starts_it().await.unwrap().device, None, "asked again");
    assert_eq!(words(&queue.held()[0].content), "Fix the race");
    assert_eq!(queue.starting().unwrap().start.content, []);
    assert!(
        !queue
            .home
            .gateway
            .index()
            .threads
            .contains_key(&queue.home.start.id)
    );

    queue.edits(laptop, 10, "Fix both races").await.unwrap();
    queue.writes(laptop, 11, "Then test it", None).await;
    queue.near_is_back();
    queue.far_is_back();
    let came = start_comes(&mut queue.home.near).await;
    assert_eq!(came.by, Some(laptop), "who wrote it last");
    assert_eq!(words(&came.start.content), "Fix both races");
    assert_eq!(came.start.message, Some(id(10)));
    queue.it_started(came.order);
    queue.nothing_comes().await;
    assert_eq!(queue.held().len(), 1, "it isn't listed yet");

    queue.home.lists();
    let came = queue.comes().await;
    let ThreadCommand::Send { id: its, saw, .. } = &came.command else {
        panic!("{came:?}");
    };
    assert_eq!((came.by, *its), (Some(laptop), Some(id(11))));
    assert_eq!(*saw, BTreeSet::from([id(10)]));
    queue.answers(came.order).await;
    queue.its_all_there().await;
}

#[tokio::test]
async fn one_that_may_start_anywhere_waits_until_a_device_knows_what_it_has() {
    let mut queue = Queue::while_all_are_off();
    let project = queue.home.start.project;
    let cant_be_cloned = queue.home.bench.edits(|state| {
        state.projects.get_mut(&project).unwrap().remote = None;
    });
    cant_be_cloned.unwrap();
    queue.home.far.comes_back(&queue.home.gateway);
    queue.home.says_hello(&queue.home.far, true);
    queue.far_is_off();
    assert_eq!(queue.starts_it().await.unwrap().device, None);
    queue.near_comes_back_with(getting_ready());
    meh_testing::comes_to_rest().await;
    let near = &mut queue.home.near;
    assert!(near.wasnt_asked(is_a_start), "its checkout may be gone");
    queue.home.says_hello(&queue.home.near, false);
    meh_testing::comes_to_rest().await;
    assert!(queue.home.near.wasnt_asked(is_a_start), "and it is");
    queue.home.far.comes_back(&queue.home.gateway);
    queue.home.says_hello(&queue.home.far, true);
    start_comes(&mut queue.home.far).await;
}

#[tokio::test]
async fn one_isnt_refused_by_a_device_that_hasnt_said_who_is_signed_in_yet() {
    let mut queue = Queue::while_all_are_off();
    queue.near_comes_back_with(WorkerInfo::default());
    queue.home.is_off();
    queue.home.start.on = Where::Computer {
        id: queue.home.near.id,
    };
    assert_eq!(queue.starts_it().await.unwrap().device, None);
    queue.near_comes_back_with(getting_ready());
    meh_testing::comes_to_rest().await;
    assert!(queue.home.near.wasnt_asked(is_a_start));
    queue.home.says_hello(&queue.home.near, true);
    start_comes(&mut queue.home.near).await;
}

#[tokio::test]
async fn an_app_that_doesnt_list_threads_that_wait_is_refused_as_before() {
    let mut queue = Queue::while_all_are_off();
    queue.home.start.may_wait = false;
    let refused = queue.starts_it().await;
    assert_eq!(kind(refused.map(drop)), FailureKind::Unreachable);
    queue.is_forgotten();
}

#[derive(Clone, Copy, Debug)]
enum Happens {
    Answers,
    Lists,
    Edits,
    Drops,
}

#[tokio::test]
async fn whatever_order_its_answer_and_listing_come_in_every_word_arrives_once() {
    use Happens::{Answers, Drops, Edits, Lists};
    let orders: [(&[Happens], &str); 7] = [
        (&[Answers, Lists], ""),
        (&[Lists, Answers], ""),
        (&[Edits, Answers, Lists], "Better"),
        (&[Edits, Lists, Answers], "Better"),
        (&[Drops, Answers, Lists], ""),
        (&[Drops, Lists, Answers], ""),
        (&[Edits, Drops, Answers, Lists], "Better"),
    ];
    for (order, last) in orders {
        let mut queue = Queue::waits_to_start().await;
        let laptop = queue.laptop();
        queue.near_is_back();
        let mut came = start_comes(&mut queue.home.near).await;
        for happens in order {
            match happens {
                Answers => queue.it_started(came.order),
                Lists => queue.home.lists(),
                Edits => {
                    let edited = queue.edits(laptop, 10, "Better").await;
                    edited.unwrap_or_else(|why| panic!("{order:?}: {why}"));
                }
                Drops => {
                    queue.home.is_off();
                    queue.far_is_back();
                    meh_testing::comes_to_rest().await;
                    queue.near_is_back();
                    came = start_comes(&mut queue.home.near).await;
                }
            }
            meh_testing::comes_to_rest().await;
        }
        let mut said = String::new();
        while !queue.held().is_empty() {
            let came = queue.comes().await;
            match &came.command {
                ThreadCommand::Send {
                    id: its, content, ..
                } => {
                    assert_eq!(*its, Some(id(10)), "{order:?}: only the same one again");
                    said = words(content);
                }
                ThreadCommand::Edit { content, .. } => said = words(content),
                other => panic!("{order:?}: {other:?}"),
            }
            queue.answers(came.order).await;
        }
        if !last.is_empty() {
            assert_eq!(said, last, "{order:?}");
        }
        queue.its_all_there().await;
    }
}

#[tokio::test]
async fn one_that_was_starting_when_the_link_dropped_waits_for_that_device() {
    let mut queue = Queue::while_all_are_off();
    queue.near_is_back();
    let who = queue.who(queue.phone);
    let start = queue.home.start.clone();
    let starting = tokio::spawn(start_thread(queue.home.gateway.clone(), who, start));
    start_comes(&mut queue.home.near).await;
    queue.home.is_off();
    queue.far_is_back();
    tokio::time::pause();
    assert_eq!(starting.await.unwrap().unwrap().device, None);
    tokio::time::resume();
    assert_eq!(queue.starting().unwrap().on, Some(queue.home.near.id));
    queue.near_is_back();
    let came = start_comes(&mut queue.home.near).await;
    queue.it_started(came.order);
    queue.home.lists();
    queue.its_all_there().await;
}

#[tokio::test]
async fn a_start_that_did_arrive_before_the_link_dropped_isnt_sent_again() {
    let mut queue = Queue::waits_to_start().await;
    queue.near_is_back();
    start_comes(&mut queue.home.near).await;
    queue.home.is_off();
    queue.far_is_back();
    queue.comes_back_at(5);
    queue.its_all_there().await;
}

#[tokio::test]
async fn a_second_message_isnt_lost_when_the_first_was_removed_while_it_went() {
    let mut queue = Queue::waits_to_start().await;
    queue.writes(queue.laptop(), 11, "Second", None).await;
    queue.near_is_back();
    let came = start_comes(&mut queue.home.near).await;
    queue.removes(10).await.unwrap();
    queue.home.lists();
    queue.it_started(came.order);
    let (mut is_removed, mut is_sent) = (false, false);
    for _ in 0..2 {
        let came = queue.comes().await;
        queue.answers(came.order).await;
        is_removed |= came.command == ThreadCommand::Remove { message: id(10) };
        is_sent |=
            matches!(came.command, ThreadCommand::Send { id: its, .. } if its == Some(id(11)));
    }
    assert!(is_removed && is_sent);
    queue.its_all_there().await;
}

#[tokio::test]
async fn what_was_asked_of_a_device_is_known_after_the_gateway_restarts() {
    let mut queue = Queue::waits_to_start().await;
    queue.near_is_back();
    start_comes(&mut queue.home.near).await;
    queue.home.restarts();
    queue.home.works();
    queue.home.says_hello(&queue.home.far, true);
    queue.home.says_hello(&queue.home.near, false);
    let came = start_comes(&mut queue.home.near).await;
    queue.it_started(came.order);
    meh_testing::comes_to_rest().await;
    assert!(queue.starting().unwrap().has_begun);

    queue.home.restarts();
    queue.home.works();
    assert!(queue.starting().unwrap().has_begun);
    queue.comes_back_at(5);
    queue.its_all_there().await;
}

#[tokio::test]
async fn it_waits_for_a_device_that_is_signed_in_while_another_is_there() {
    let mut queue = Queue::waits_to_start().await;
    queue.home.far.comes_back(&queue.home.gateway);
    let hello = Report::Hello {
        there: Default::default(),
        info: WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        },
        threads: Default::default(),
        projects: Default::default(),
        profiles: Default::default(),
        parts: 0,
    };
    queue.home.far.reports(&queue.home.gateway, hello);
    meh_testing::comes_to_rest().await;
    assert_eq!(queue.why_not(), [None]);
    assert!(queue.home.far.wasnt_asked(is_a_start));
    queue.near_is_back();
    start_comes(&mut queue.home.near).await;
}

#[tokio::test]
async fn it_waits_for_a_key_only_as_long_as_its_device_gets_it() {
    let mut queue = Queue::while_all_are_off();
    let (profile, near) = (queue.home.start.profile, queue.home.near.id);
    let secret = "sk-one-4f2a";
    let bench = &queue.home.bench;
    let added = bench.edits(|state| {
        state.agents_wanted.insert("pi".to_owned());
        let its = state.profiles.get_mut(&profile).unwrap();
        its.harness = Harness::added("pi").unwrap();
        its.account = Account::key(secret);
    });
    added.unwrap();
    bench.is_given(&SecretId::Key { profile }, secret).unwrap();
    queue.home.start.on = Where::Computer { id: near };
    let older = Links {
        knows_extensions: SINCE_AGENTS,
        ..Links::OURS
    };
    let mut info = WorkerInfo {
        online: true,
        ..WorkerInfo::default()
    };
    info.projects.has.insert(queue.home.start.project);
    let comes_back_as = |queue: &mut Queue, links| {
        let home = &mut queue.home;
        home.near.comes_back_as(&home.gateway, links);
        let info = info.clone();
        home.near.reports(&home.gateway, Report::Info { info });
    };
    comes_back_as(&mut queue, older);
    let refused = queue.starts_it().await.map(drop);
    assert_eq!(kind(refused), FailureKind::Other, "it can't know Pi");
    comes_back_as(&mut queue, Links::OURS);
    assert_eq!(queue.starts_it().await.unwrap().device, None);
    assert_eq!(queue.why_not(), [None]);
    comes_back_as(&mut queue, older);
    meh_testing::comes_to_rest().await;
    let why = "Codex isn't signed in on gpu-2.";
    assert_eq!(queue.why_not(), [Some(why.to_owned())]);
}

#[tokio::test]
async fn a_device_that_refuses_it_leaves_it_with_why_for_another() {
    let mut queue = Queue::waits_to_start().await;
    queue.near_is_back();
    let came = start_comes(&mut queue.home.near).await;
    queue.refuses(came.order, FailureKind::Other).await;
    assert_eq!(queue.why_not(), [Some("No.".to_owned())]);
    assert_eq!(queue.starting().unwrap().on, None);
    queue.home.is_off();
    queue.far_is_back();
    meh_testing::comes_to_rest().await;
    assert!(queue.home.far.wasnt_asked(is_a_start), "not by itself");
    queue.sends_again(queue.laptop(), 10).await.unwrap();
    let came = start_comes(&mut queue.home.far).await;
    assert_eq!(words(&came.start.content), "Fix the race");
}

#[tokio::test]
async fn a_message_being_edited_or_from_a_device_that_is_out_doesnt_start_it() {
    let mut queue = Queue::waits_to_start().await;
    queue.begins(10, 1).await.unwrap();
    queue.near_is_back();
    queue.nothing_comes().await;
    queue.leaves(10, 1).await.unwrap();
    start_comes(&mut queue.home.near).await;

    let mut queue = Queue::waits_to_start().await;
    let phone = queue.phone;
    queue.writes(queue.laptop(), 11, "From another", None).await;
    queue.sets(SuspendDevice { device: phone });
    queue.near_is_back();
    queue.nothing_comes().await;
    assert_eq!(queue.why_not(), [None, None]);
    let resume = ResumeDevice {
        device: phone,
        since_ms: None,
    };
    queue.sets(resume.seen_in(&queue.home.gateway.index().state));
    let came = start_comes(&mut queue.home.near).await;
    assert_eq!(came.start.message, Some(id(10)));
}

#[tokio::test]
async fn it_can_be_taken_back_until_it_went() {
    for how in ["removed", "archived", "deleted"] {
        let mut queue = Queue::waits_to_start().await;
        match how {
            "removed" => queue.removes(10).await.unwrap(),
            "archived" => queue.archives().await.unwrap(),
            _ => soon(queue.home.deletes()).await.unwrap(),
        }
        queue.is_forgotten();
        queue.near_is_back();
        meh_testing::comes_to_rest().await;
        assert!(queue.home.near.wasnt_asked(is_about_it), "{how}");

        let again = queue.starts_it().await;
        assert_eq!(kind(again.map(drop)), FailureKind::Gone, "{how}");
        queue.is_forgotten();
        meh_testing::comes_to_rest().await;
        assert!(queue.home.near.wasnt_asked(is_about_it), "{how}");
    }
}

#[tokio::test]
async fn one_taken_back_while_its_device_starts_it_is_deleted_there_once_it_is_listed() {
    let mut queue = Queue::waits_to_start().await;
    queue.near_is_back();
    let start = start_comes(&mut queue.home.near).await;
    queue.removes(10).await.unwrap();
    queue.is_forgotten();
    let too_early = queue.comes().await;
    assert_eq!(too_early.command, ThreadCommand::Delete);
    queue.refuses(too_early.order, FailureKind::NoThread).await;

    queue.home.lists();
    queue.it_started(start.order);
    let came = queue.comes().await;
    assert_eq!(came.command, ThreadCommand::Delete);
    queue.answers(came.order).await;
    let index = queue.home.gateway.index();
    assert!(!index.threads.contains_key(&queue.home.start.id));
    queue.is_forgotten();
}

#[tokio::test]
async fn words_removed_while_the_link_was_down_dont_start_it() {
    let mut queue = Queue::waits_to_start().await;
    queue.writes(queue.laptop(), 11, "Second", None).await;
    queue.near_is_back();
    start_comes(&mut queue.home.near).await;
    queue.home.is_off();
    queue.removes(10).await.unwrap();
    queue.near_is_back();
    let came = start_comes(&mut queue.home.near).await;
    assert_eq!(came.start.message, Some(id(11)));
    assert_eq!(words(&came.start.content), "Second");
}

#[tokio::test]
async fn a_message_to_a_thread_deleted_while_it_went_isnt_kept() {
    let mut queue = Queue::before_any_thread();
    queue.is_at(5);
    let asked = SendMessage {
        thread: queue.home.start.id,
        id: id(10),
        content: vec![Block::text("Too late")],
        seen: None,
    };
    let who = queue.who(queue.laptop());
    let sending = tokio::spawn(send_message(queue.home.gateway.clone(), who, asked));
    queue.comes().await;
    soon(queue.home.deletes()).await.unwrap();
    queue.home.is_off();
    tokio::time::pause();
    let refused = sending.await.unwrap();
    tokio::time::resume();
    assert!(
        matches!(refused, Err(GatewayError::NoThread)),
        "{refused:?}"
    );
    queue.is_forgotten();
}

#[tokio::test]
async fn once_it_went_its_device_deletes_what_you_take_back() {
    for removes in [true, false] {
        let mut queue = Queue::waits_to_start().await;
        queue.near_is_back();
        start_comes(&mut queue.home.near).await;
        let why = queue.archives().await.unwrap_err().to_string();
        assert!(why.contains("just starting"), "{why}");
        queue.home.is_off();
        match removes {
            true => queue.removes(10).await.unwrap(),
            false => soon(queue.home.deletes()).await.unwrap(),
        }
        queue.is_forgotten();
        queue.far_is_back();
        queue.comes_back_at(5);
        let deletes = is_told(ThreadCommand::Delete);
        queue.home.near.is_asked(deletes).await;
        let index = queue.home.gateway.index();
        assert!(!index.threads.contains_key(&queue.home.start.id));
        assert!(queue.home.far.wasnt_asked(is_a_start));
    }
}

#[tokio::test]
async fn it_goes_to_another_device_when_the_one_it_went_to_is_removed() {
    let mut queue = Queue::waits_to_start().await;
    queue.near_is_back();
    start_comes(&mut queue.home.near).await;
    queue.home.is_off();
    queue.far_is_back();
    meh_testing::comes_to_rest().await;
    assert!(queue.home.far.wasnt_asked(is_a_start), "near may have it");
    queue.sets(RemoveDevice {
        device: queue.home.near.id,
    });
    tokio::time::pause();
    start_comes(&mut queue.home.far).await;
}

#[tokio::test]
async fn it_says_why_once_what_it_needs_was_removed_and_follows_a_replaced_device() {
    let on_near = |queue: &mut Queue| {
        let id = queue.home.near.id;
        queue.home.start.on = Where::Computer { id };
    };
    let mut queue = Queue::while_all_are_off();
    on_near(&mut queue);
    queue.starts_it().await.unwrap();
    queue.sets(RemoveDevice {
        device: queue.home.near.id,
    });
    meh_testing::comes_to_rest().await;
    let why = queue.why_not();
    assert_eq!(why, [Some("That device was removed.".to_owned())]);

    let queue = Queue::waits_to_start().await;
    queue.sets(RemoveProject {
        project: queue.home.start.project,
    });
    meh_testing::comes_to_rest().await;
    let why = queue.why_not();
    assert_eq!(why, [Some("That project was removed.".to_owned())]);

    let queue = Queue::waits_to_start().await;
    queue.sets(RemoveProfile {
        profile: queue.home.start.profile,
    });
    meh_testing::comes_to_rest().await;
    let why = queue.why_not();
    assert_eq!(why, [Some("That profile was removed.".to_owned())]);

    let mut queue = Queue::while_all_are_off();
    on_near(&mut queue);
    queue.starts_it().await.unwrap();
    let far = queue.home.far.id;
    let old = queue.home.near.id;
    let gateway = &queue.home.gateway;
    let replaces = ReplaceDevice { device: far, old };
    let replaced = gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.replace(&replaces)
        })
    });
    replaced.unwrap();
    assert_eq!(
        queue.starting().unwrap().start.on,
        Where::Computer { id: far }
    );
    queue.far_is_back();
    start_comes(&mut queue.home.far).await;
}

#[tokio::test]
async fn one_that_began_and_isnt_there_when_its_device_is_back_is_forgotten() {
    let mut queue = Queue::waits_to_start().await;
    queue.near_is_back();
    let came = start_comes(&mut queue.home.near).await;
    queue.it_started(came.order);
    meh_testing::comes_to_rest().await;
    assert!(queue.starting().unwrap().has_begun);
    queue.home.is_off();
    queue.near_is_back();
    queue.nothing_comes().await;
    queue.is_forgotten();
}

#[tokio::test]
async fn what_needs_the_thread_itself_says_that_it_hasnt_started() {
    let queue = Queue::waits_to_start().await;
    let asked = PinThread {
        thread: queue.home.start.id,
        pinned: true,
    };
    let who = queue.who(queue.laptop());
    let refused = soon(pin_thread(queue.home.gateway.clone(), who, asked)).await;
    assert_eq!(refused.unwrap_err().to_string(), HASNT_STARTED);
}

#[tokio::test]
async fn its_picture_waits_apart_and_starts_with_it() {
    let mut queue = Queue::while_all_are_off();
    queue.home.start.content.insert(0, big());
    queue.starts_it().await.unwrap();
    assert_eq!(queue.files(), 1);
    queue.near_is_back();
    let came = start_comes(&mut queue.home.near).await;
    let words = Block::text("Fix the race");
    assert_eq!(came.start.content, [big_as_kept(), words]);
    queue.it_started(came.order);
    queue.home.lists();
    queue.its_all_there().await;
    assert_eq!(queue.files(), 0);
}

#[tokio::test]
async fn a_thread_that_waits_keeps_the_habitat_it_was_written_for() {
    let mut queue = Queue::while_all_are_off();
    uses_sandboxes(&queue.home);
    queue.near_is_back();
    says(&queue.home, &queue.home.near, Sandboxes::Checking);
    queue.home.is_off();
    assert_eq!(queue.starts_it().await.unwrap().device, None);
    let its = |queue: &Queue| queue.starting().and_then(|its| its.start.habitat);
    assert_eq!(
        its(&queue),
        Some(HabitatKind::Sandbox),
        "as the gateway says"
    );

    let picks = |habitat| queue.home.bench.edits(|state| state.habitat = habitat);
    picks(HabitatKind::Worktree).unwrap();
    queue.home.comes_back_with(&[]);
    meh_testing::comes_to_rest().await;
    assert!(queue.home.near.wasnt_asked(is_about_it));
    assert_eq!(its(&queue), Some(HabitatKind::Sandbox), "it still waits");
    says(&queue.home, &queue.home.near, Sandboxes::Ready);
    let came = start_comes(&mut queue.home.near).await;
    assert_eq!(came.start.habitat, Some(HabitatKind::Sandbox));
}

#[tokio::test]
async fn new_threads_past_the_limit_are_refused_and_leave_nothing_behind() {
    let queue = Queue::waits_to_start().await;
    let one = queue.starting().unwrap();
    let waits = |at: u64| {
        let mut starting = one.clone();
        starting.start.id = ThreadId::made_at(at);
        let written = threads::Written {
            by: Some(queue.laptop()),
            from: None,
            asked_by: None,
            content: vec![Block::text("Go")],
            files: vec![],
            seen: None,
            saw_those_ahead: false,
        };
        let core = &mut queue.home.gateway.core();
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            threads::holds_start(step, starting, id(10_000 + at), written)
        })
    };
    let went = (1..).take_while(|at| waits(*at).is_ok()).count();
    assert_eq!(went + 1, 500);
    assert_eq!(queue.home.gateway.index().starting.len(), 500);
    assert_eq!(queue.rows(), 500);
}

#[tokio::test]
async fn a_start_that_waits_isnt_sent_to_an_agent_thats_off() {
    let mut queue = Queue::while_all_are_off();
    let (near, far, laptop) = (queue.home.near.id, queue.home.far.id, queue.laptop());
    queue.home.start.on = Where::Computer { id: near };
    assert_eq!(queue.starts_it().await.unwrap().device, None);
    queue.begins(10, 1).await.unwrap();
    queue.home.runs_on(&[far]);
    let refused = queue.sends_again(laptop, 10).await;
    assert_eq!(refused.unwrap_err().to_string(), "Codex is off on gpu-2");
    queue.home.runs_on(&[near, far]);
    queue.home.turns(false);
    let refused = queue.sends_again(laptop, 10).await;
    assert_eq!(refused.unwrap_err().to_string(), "Codex was removed");
    queue.leaves(10, 1).await.unwrap();
    let why = Some("Codex was removed.".to_owned());
    meh_testing::until(async || queue.why_not(), |all| *all == [why.clone()]).await;
    queue.home.turns(true);
    queue.near_is_back();
    meh_testing::comes_to_rest().await;
    assert!(queue.home.near.wasnt_asked(is_about_it));
    assert_eq!(queue.why_not(), [why], "sending it again is up to you");
}

#[tokio::test]
async fn a_thread_for_a_gpu_waits_while_a_device_still_looks_for_its_own() {
    for finds_one in [true, false] {
        let mut queue = Queue::while_all_are_off();
        queue.home.start.on = Where::Tag { tag: "gpu".into() };
        queue.near_is_back();
        let near = queue.home.near.id;
        let says = |queue: &Queue, has_one: bool, still_looking: bool| {
            let mut info = queue.home.gateway.index().workers[&near].clone();
            if has_one {
                info.tags.insert("gpu".into());
            }
            info.hardware = Some(Hardware {
                still_looking,
                ..Hardware::default()
            });
            let report = Report::Info { info };
            queue.home.near.reports(&queue.home.gateway, report);
        };
        says(&queue, false, true);
        assert_eq!(queue.starts_it().await.unwrap().device, None);
        queue.home.is_off();
        queue.near_is_back();
        says(&queue, false, true);
        meh_testing::comes_to_rest().await;
        assert!(queue.home.near.wasnt_asked(is_about_it));
        assert_eq!(queue.why_not(), [None], "not known yet isn't no");
        says(&queue, finds_one, false);
        match finds_one {
            true => assert_eq!(
                start_comes(&mut queue.home.near).await.start.on,
                Where::Computer { id: near }
            ),
            false => {
                let why = Some("No device is tagged gpu.".to_owned());
                meh_testing::until(async || queue.why_not(), |all| *all == [why.clone()]).await;
            }
        }
    }
}
