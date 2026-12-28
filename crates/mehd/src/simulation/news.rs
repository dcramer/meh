mod adopting;
mod questions;
mod waits;

use super::{
    DATABASE, LOCAL_DEVICE, MAY_REPEAT, REMOTE_DEVICE, Simulation, database, rows, turn_ends,
};
use crate::{
    now_ms, runner::DurableOutput, store::inbox::begin::tests::what_was_there, tools::Tools,
    worker::Worker,
};
use meh_link::{api::Finished, shared::Setup};
use meh_proto::{
    content::Block,
    event::{
        Archived, Awaited, BackgroundTask, CutOff, EventKind, SubthreadEnd, TurnEnd, Wait, WakeUp,
    },
    id::{DeviceId, ThreadId, WaitId},
};
use meh_thread::{ExternalUpdate, Other};
use serde_json::json;

struct Family {
    simulation: Simulation,
    parent: ThreadId,
    child: ThreadId,
}

impl Family {
    async fn new() -> Self {
        let simulation = Simulation::new(1);
        let parent = simulation.thread(LOCAL_DEVICE, "Parent", None).await;
        simulation.ends(LOCAL_DEVICE, parent, "Parent").await;
        let child = simulation.thread(LOCAL_DEVICE, "Child", Some(parent)).await;
        Self {
            simulation,
            parent,
            child,
        }
    }

    fn worker(&self) -> &Worker {
        self.simulation.devices[LOCAL_DEVICE].worker()
    }

    fn says(&self, kind: EventKind) {
        self.simulation.runtime.say(self.child, kind);
    }

    async fn ends(&self) {
        self.simulation
            .ends(LOCAL_DEVICE, self.child, "Child")
            .await;
    }

    fn told(&self) -> usize {
        let news = rows(&self.simulation.devices[LOCAL_DEVICE], self.parent);
        let count = news.len();
        assert!(count <= 1 || news[0].id != news[1].id);
        count
    }

    async fn hears(&self, times: usize) -> Vec<super::News> {
        let is_shown = || self.simulation.news(self.parent).len() >= times;
        self.simulation
            .until("the parent should hear", is_shown)
            .await;
        let news = self.simulation.news(self.parent);
        assert_eq!(news.len(), times, "{news:?}");
        news
    }

    async fn next_words_to(&self, thread: ThreadId) -> String {
        self.simulation.tell(LOCAL_DEVICE, thread, "and now?").await;
        self.simulation.runtime.delivered_to(thread).pop().unwrap()
    }
}

fn finished(said: &str) -> super::News {
    (SubthreadEnd::Finished, false, said.to_owned())
}

fn wait_for(what: Awaited) -> Wait {
    Wait {
        id: WaitId::made_at(now_ms()),
        what,
        text: "it".into(),
        until_ms: now_ms() + 60_000,
        has_deadline: false,
        is_automatic: false,
        auto_track: Default::default(),
    }
}

pub(super) fn are_over(waits: &[WaitId], threads: &[(ThreadId, u64)]) -> ExternalUpdate {
    let over = threads.iter().map(|&(thread, line)| {
        let other = Other::There {
            title: "Far".into(),
            line,
            parent: None,
            goes_on: false,
            is_active: false,
            needs_you: false,
            failed: false,
            asks_parent: false,
            question: None,
            needs_person: false,
            is: "It came.".into(),
        };
        (thread, other)
    });
    ExternalUpdate::Others {
        waits: waits.to_vec(),
        are: over.collect(),
    }
}

#[tokio::test]
async fn a_subthread_that_ends_its_turn_to_wait_isnt_finished() {
    let its = Family::new().await;
    let far = ThreadId::made_at(7);
    let wait = wait_for(Awaited::Threads { threads: vec![far] });
    let id = wait.id;
    its.worker().wait(its.child, wait).await.unwrap();
    its.ends().await;
    assert_eq!(its.told(), 0, "it goes on by itself");
    let ended = its.worker().know(its.child, are_over(&[id], &[(far, 5)]));
    ended.await.unwrap();
    its.simulation.until_delivered(its.child, 2).await;
    assert_eq!(its.told(), 0);
    its.ends().await;
    assert_eq!(its.hears(1).await, [finished("result of Child")]);
}

#[tokio::test]
async fn a_subthread_isnt_finished_while_something_runs_or_it_has_plans() {
    let its = Family::new().await;
    let server = BackgroundTask {
        id: "b1".into(),
        subject: "Run the tests".into(),
        since_ms: None,
        is_left: false,
        helper: None,
    };
    let look_again = WakeUp {
        id: "w1".into(),
        text: "Look again".into(),
        at_ms: Some(u64::MAX),
    };
    its.says(EventKind::Background {
        tasks: vec![server],
    });
    its.says(EventKind::WakeUps {
        wake_ups: vec![look_again],
    });
    its.ends().await;
    assert_eq!(its.told(), 0);
    its.says(EventKind::Background { tasks: vec![] });
    let nothing_runs = || {
        let summary = its.worker().summary(its.child).unwrap();
        summary.background.is_empty()
    };
    its.simulation
        .until("the tests should end", nothing_runs)
        .await;
    assert_eq!(its.told(), 0, "it still has plans");
    its.says(EventKind::WakeUps { wake_ups: vec![] });
    its.hears(1).await;
}

#[tokio::test]
async fn a_subthread_is_finished_beside_what_its_agent_left() {
    let its = Family::new().await;
    let server = BackgroundTask {
        id: "b1".into(),
        subject: "npm run dev".into(),
        since_ms: None,
        is_left: true,
        helper: None,
    };
    its.says(EventKind::Background {
        tasks: vec![server],
    });
    its.ends().await;
    its.hears(1).await;
}

#[tokio::test]
async fn a_failure_is_told_at_once_whatever_runs() {
    let its = Family::new().await;
    let server = BackgroundTask {
        id: "b1".into(),
        subject: "npm run dev".into(),
        since_ms: None,
        is_left: false,
        helper: None,
    };
    its.says(EventKind::Background {
        tasks: vec![server],
    });
    its.says(turn_ends(TurnEnd::Failed {
        error: "It broke".into(),
    }));
    its.simulation.until_idle(LOCAL_DEVICE, its.child).await;
    let failed = (SubthreadEnd::Failed, false, "Failed: It broke".to_owned());
    let is_shown = || its.simulation.news(its.parent) == [failed.clone()];
    its.simulation
        .until("the parent should hear", is_shown)
        .await;
}

#[tokio::test]
async fn nothing_is_told_between_a_turn_and_the_next_that_starts_by_itself() {
    let its = Family::new().await;
    let more = vec![Block::text("and this")];
    let person = Some(DeviceId::made_at(1));
    its.worker().send(its.child, more, person).await.unwrap();
    its.ends().await;
    assert_eq!(its.told(), 0);
    its.simulation.until_delivered(its.child, 2).await;
    its.worker()
        .wake(its.child, "The checks failed.".into())
        .await
        .unwrap();
    its.ends().await;
    assert_eq!(its.told(), 0);
    its.simulation.until_delivered(its.child, 3).await;
    its.ends().await;
    its.hears(1).await;
}

#[tokio::test]
async fn a_subthread_that_needs_the_person_says_so_and_each_end_is_news() {
    let its = Family::new().await;
    let asked = its
        .worker()
        .ask_user(its.child, "Blue or green?".into(), vec![], None);
    asked.await.unwrap();
    its.ends().await;
    let asks = (
        SubthreadEnd::Finished,
        true,
        "It asks: Blue or green?".to_owned(),
    );
    assert_eq!(its.hears(1).await, [asks]);
    its.simulation.tell(LOCAL_DEVICE, its.child, "Blue").await;
    its.ends().await;
    assert_eq!(its.hears(2).await[1], finished("result of Child"));
    let words = its.next_words_to(its.parent).await;
    let needs = "Your subthread \"Child\" needs the person. It asks: Blue or green?";
    let ended = "Your subthread \"Child\" finished: result of Child";
    let order = [needs, ended].map(|text| words.find(text));
    assert!(order[0].is_some() && order[0] < order[1], "{words}");
}

#[tokio::test]
async fn a_limit_is_only_news_once_someone_has_to_do_something() {
    let its = Family::new().await;
    its.says(EventKind::Paused {
        window: String::new(),
        until_ms: u64::MAX,
        auto_resume: true,
        tries_again: false,
        cut_off: None,
    });
    its.says(turn_ends(TurnEnd::Interrupted));
    its.simulation.until_idle(LOCAL_DEVICE, its.child).await;
    assert_eq!(its.told(), 0, "it goes on by itself");
    its.worker().dont_resume(its.child, None).await.unwrap();
    let news = its.hears(1).await;
    assert!(news[0].1, "{news:?}");
}

#[tokio::test]
async fn a_dead_sign_in_is_news() {
    let its = Family::new().await;
    its.simulation
        .runtime
        .durable(its.child, DurableOutput::SignedOut);
    its.says(turn_ends(TurnEnd::Interrupted));
    let news = its.hears(1).await;
    assert!(news[0].1 && news[0].2.contains("signed out"), "{news:?}");
}

#[tokio::test]
async fn a_running_parent_hears_between_two_tools() {
    let its = Family::new().await;
    its.simulation
        .tell(LOCAL_DEVICE, its.parent, "carry on")
        .await;
    its.ends().await;
    let news = its.simulation.news(its.parent);
    assert_eq!(news.len(), 1);
    assert_eq!(its.simulation.runtime.delivered_to(its.parent).len(), 2);
    its.worker().tool_done(its.parent).await.unwrap();
    let delivered = its.simulation.runtime.delivered_to(its.parent);
    let expected = "<meh-note>\nYour subthread \"Child\" finished: result of Child\n</meh-note>";
    assert_eq!(delivered[2..], [expected]);
}

#[tokio::test]
async fn news_starts_no_turn_and_waits_for_the_next() {
    let its = Family::new().await;
    its.ends().await;
    its.hears(1).await;
    assert_eq!(its.simulation.runtime.delivered_to(its.parent).len(), 1);
    let words = its.next_words_to(its.parent).await;
    assert!(
        words.contains("Your subthread \"Child\" finished"),
        "{words}"
    );
}

#[tokio::test]
async fn an_archived_parent_stays_archived_and_hears_when_its_back() {
    let its = Family::new().await;
    let archived = its.worker().archive(its.parent, Archived::ByHand);
    archived.await.unwrap();
    its.ends().await;
    its.hears(1).await;
    let summary = its.worker().summary(its.parent).unwrap();
    assert!(summary.archived.is_some() && !summary.as_stored().running);
    its.worker().restore(its.parent).await.unwrap();
    let words = its.next_words_to(its.parent).await;
    assert!(
        words.contains("Your subthread \"Child\" finished"),
        "{words}"
    );
}

#[tokio::test]
async fn a_deleted_parent_leaves_nothing_behind() {
    let its = Family::new().await;
    its.simulation.runtime.finish(its.child, "Child");
    its.hears(1).await;
    its.worker().delete(its.parent).await.unwrap();
    its.simulation.tell(LOCAL_DEVICE, its.child, "go on").await;
    its.ends().await;
    its.simulation.settles().await;
    assert!(rows(&its.simulation.devices[LOCAL_DEVICE], its.parent).is_empty());
}

#[tokio::test]
async fn a_parent_with_a_question_hears_with_the_answer() {
    let its = Family::new().await;
    let asked = its
        .worker()
        .ask_user(its.parent, "Ship it?".into(), vec![], None);
    asked.await.unwrap();
    its.ends().await;
    its.hears(1).await;
    assert_eq!(its.simulation.runtime.delivered_to(its.parent).len(), 1);
    let summary = its.worker().summary(its.parent).unwrap();
    assert!(summary.question.is_some());
    let words = its.next_words_to(its.parent).await;
    assert!(
        words.contains("Your subthread \"Child\" finished"),
        "{words}"
    );
}

#[tokio::test]
async fn a_subthread_stopped_before_its_turn_began_was_stopped() {
    let mut its = Family::new().await;
    its.simulation.setup = Setup {
        script: Some("sleep 60".into()),
        ..Setup::default()
    };
    let slow = its
        .simulation
        .create(LOCAL_DEVICE, "Slow", Some(its.parent))
        .await;
    its.worker().stop_turn(slow).await.unwrap();
    let stopped = (SubthreadEnd::Stopped, false, "Stopped.".to_owned());
    assert_eq!(its.hears(1).await[0], stopped);

    its.simulation.setup = Setup::default();
    its.worker().set_most_turns(Some(1)).unwrap();
    let in_line = its
        .simulation
        .create(LOCAL_DEVICE, "In line", Some(its.parent))
        .await;
    let archived = its.worker().archive(in_line, Archived::ByHand);
    archived.await.unwrap();
    let is_shown = || its.simulation.news(its.parent).len() == 2;
    its.simulation
        .until("the parent should hear", is_shown)
        .await;
    assert_eq!(its.simulation.news(its.parent)[1], stopped);
    let delivered = its.simulation.runtime.delivered_to(in_line);
    assert!(delivered.is_empty(), "{delivered:?}");
}

#[tokio::test]
async fn a_thread_nobody_started_owes_no_news() {
    let its = Family::new().await;
    let owes = "SELECT count(*) FROM threads WHERE owes_news AND id = ?1";
    let owes = |thread: ThreadId| {
        let db = database(&its.simulation.devices[LOCAL_DEVICE]);
        let count = db.query_row(owes, [thread.to_string()], |row| row.get::<_, i64>(0));
        count.unwrap()
    };
    its.simulation
        .tell(LOCAL_DEVICE, its.parent, "carry on")
        .await;
    assert_eq!((owes(its.parent), owes(its.child)), (0, 1));
    its.ends().await;
    assert_eq!(owes(its.child), 0);
}

#[tokio::test]
async fn what_an_agent_answered_to_isnt_told_again_after_a_restart() {
    let mut its = Family::new().await;
    its.ends().await;
    its.hears(1).await;
    its.next_words_to(its.parent).await;
    let said = EventKind::AgentMessage {
        id: meh_proto::id::MessageId::made_at(1),
        content: vec![Block::text("I see")],
    };
    its.simulation.runtime.say(its.parent, said);
    let answered = || {
        let its_last = its.worker().last_message(its.parent).unwrap();
        its_last.as_deref() == Some("I see")
    };
    its.simulation.until("it should answer", answered).await;
    its.simulation.restart().await;
    its.simulation.until_delivered(its.parent, 3).await;
    let delivered = its.simulation.runtime.delivered_to(its.parent);
    let (last, news) = (delivered.last().unwrap(), "Your subthread \"Child\"");
    assert!(!last.contains(news), "{last}");

    its.simulation.restart().await;
    its.simulation.until_delivered(its.parent, 4).await;
    assert_eq!(its.simulation.news(its.parent).len(), 1);
}

#[tokio::test]
async fn what_an_agent_heard_isnt_told_again_after_a_restart_though_it_said_nothing() {
    let mut its = Family::new().await;
    its.ends().await;
    its.hears(1).await;
    let words = its.next_words_to(its.parent).await;
    assert!(!words.contains(MAY_REPEAT), "{words}");
    its.simulation.restart().await;
    its.simulation.until_delivered(its.parent, 3).await;
    let delivered = its.simulation.runtime.delivered_to(its.parent);
    let news = "Your subthread \"Child\" finished";
    assert!(!delivered[2].contains(news) && !delivered[2].contains(MAY_REPEAT));
}

fn from_elsewhere(thread: ThreadId, parent: ThreadId, line: Option<u64>) -> Finished {
    Finished {
        thread,
        parent,
        title: "Far".into(),
        summary: format!("line {line:?}"),
        question: None,
        end: SubthreadEnd::Finished,
        waits_for_you: false,
        line,
        from_project: None,
        shown: None,
    }
}

#[tokio::test]
async fn a_wait_that_ends_takes_in_news_about_the_same_also_if_it_comes_later() {
    let its = Family::new().await;
    let (far, other) = (ThreadId::made_at(7), ThreadId::made_at(8));
    let threads = vec![far, other];
    let wait = wait_for(Awaited::Threads { threads });
    let id = wait.id;
    its.worker().wait(its.parent, wait).await.unwrap();
    let news = |thread, line| {
        let news = from_elsewhere(thread, its.parent, line);
        its.worker().put_news(news, None).unwrap();
    };
    news(far, Some(5));
    its.hears(1).await;
    assert_eq!(
        its.simulation.runtime.delivered_to(its.parent).len(),
        1,
        "it waits"
    );
    let ended = are_over(&[id], &[(far, 5), (other, 9)]);
    its.worker().know(its.parent, ended).await.unwrap();
    its.simulation.until_delivered(its.parent, 2).await;
    news(other, Some(9));
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;
    its.hears(2).await;
    let words = its.next_words_to(its.parent).await;
    assert!(!words.contains("subthread \"Far\""), "{words}");
    let delivered = its.simulation.runtime.delivered_to(its.parent);
    assert_eq!(delivered[1].matches("subthread \"Far\"").count(), 1);
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;

    news(other, Some(20));
    its.hears(3).await;
    let words = its.next_words_to(its.parent).await;
    assert!(words.contains("finished: line Some(20)"), "{words}");
}

#[tokio::test]
async fn an_older_device_tells_again_after_a_wait_that_began_once_its_first_news_was_heard() {
    let its = Family::new().await;
    let [far, other] = [7, 8].map(ThreadId::made_at);
    let news = || from_elsewhere(far, its.parent, None);
    its.worker().put_news(news(), None).unwrap();
    its.hears(1).await;
    its.next_words_to(its.parent).await;
    let wait = wait_for(Awaited::Threads {
        threads: vec![far, other],
    });
    let id = wait.id;
    its.worker().wait(its.parent, wait).await.unwrap();
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;
    let ended = are_over(&[id], &[(far, 5), (other, 9)]);
    its.worker().know(its.parent, ended).await.unwrap();
    its.simulation.until_delivered(its.parent, 3).await;
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;

    let again = Finished {
        summary: "it went on, and this is new".into(),
        ..news()
    };
    its.worker().put_news(again, None).unwrap();
    its.hears(2).await;
    let words = its.next_words_to(its.parent).await;
    assert!(words.contains("this is new"), "{words}");
}

#[tokio::test]
async fn a_question_that_blocks_is_news_whatever_runs_in_the_background() {
    let its = Family::new().await;
    let server = BackgroundTask {
        id: "b1".into(),
        subject: "npm run dev".into(),
        since_ms: None,
        is_left: false,
        helper: None,
    };
    its.says(EventKind::Background {
        tasks: vec![server],
    });
    its.says(EventKind::Asked {
        id: meh_proto::id::QuestionId::made_at(1),
        question: "May I push?".into(),
        choices: vec![],
        pick: None,
        blocks: true,
        offer: None,
    });
    let news = its.hears(1).await;
    assert!(news[0].1, "{news:?}");
}

#[tokio::test]
async fn deleting_a_subthread_in_line_is_news_also_if_it_had_finished_before() {
    let its = Family::new().await;
    its.simulation
        .tell(LOCAL_DEVICE, its.parent, "carry on")
        .await;
    its.ends().await;
    its.hears(1).await;
    its.worker().set_most_turns(Some(1)).unwrap();
    let woken = its.worker().wake(its.child, "The checks failed.".into());
    woken.await.unwrap();
    assert!(its.worker().summary(its.child).unwrap().as_stored().due);
    its.worker().delete(its.child).await.unwrap();
    its.worker().settled().await;
    assert_eq!(its.hears(2).await[1].0, SubthreadEnd::Stopped);
}

#[tokio::test]
async fn news_from_an_older_device_gets_an_id_when_it_arrives() {
    let its = Family::new().await;
    let news = from_elsewhere(ThreadId::made_at(7), its.parent, None);
    its.worker().put_news(news, None).unwrap();
    its.hears(1).await;
    let words = its.next_words_to(its.parent).await;
    assert_eq!(words.matches("subthread \"Far\"").count(), 1, "{words}");
}

#[tokio::test]
async fn a_device_that_sends_the_same_twice_is_heard_once() {
    let its = Family::new().await;
    let news = from_elsewhere(ThreadId::made_at(7), its.parent, Some(4));
    for _ in 0..2 {
        its.worker().put_news(news.clone(), None).unwrap();
    }
    its.hears(1).await;
    let words = its.next_words_to(its.parent).await;
    assert_eq!(words.matches("subthread \"Far\"").count(), 1, "{words}");
    its.worker().put_news(news, None).unwrap();
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;
    its.hears(1).await;
}

#[tokio::test]
async fn a_parent_elsewhere_is_told_in_order() {
    let simulation = Simulation::new(2);
    let parent = simulation.thread(LOCAL_DEVICE, "Parent", None).await;
    let child = simulation
        .thread(REMOTE_DEVICE, "Child", Some(parent))
        .await;
    for _ in 0..2 {
        simulation.ends(REMOTE_DEVICE, child, "Child").await;
        simulation.tell(REMOTE_DEVICE, child, "go on").await;
    }
    simulation
        .runtime
        .say(child, turn_ends(TurnEnd::Interrupted));
    let is_told = || simulation.news(parent).len() == 3;
    simulation.until("the parent should hear", is_told).await;
    let ends: Vec<_> = simulation
        .news(parent)
        .into_iter()
        .map(|news| news.0)
        .collect();
    let expected = [
        SubthreadEnd::Finished,
        SubthreadEnd::Finished,
        SubthreadEnd::Stopped,
    ];
    assert_eq!(ends, expected);
}

async fn after_an_older_mehd() -> Simulation {
    let mut simulation = Simulation::not_started(1);
    what_was_there(&simulation.folder.join("0").join(DATABASE));
    simulation.runtime.is_led(false);
    simulation.start(&simulation.folder.clone(), false);
    simulation
}

fn old(id: &str) -> ThreadId {
    id.parse().unwrap()
}

#[tokio::test]
async fn what_an_older_mehd_left_is_told_once() {
    let simulation = after_an_older_mehd().await;
    let parent = old("0000000001AAAAAAAAAAAAAAAA");
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    let letters = || worker.letters().unwrap().next;
    let far_parent = old("0000000020XXXXXXXXXXXXXXXX");
    for (thread, line) in [
        ("0000000008HHHHHHHHHHHHHHHH", 3),
        ("0000000021YYYYYYYYYYYYYYYY", 0),
    ] {
        let (letter, _) = letters().remove(0);
        let finished = &letter.finished;
        assert_eq!((letters().len(), finished.parent), (1, far_parent));
        assert_eq!((finished.thread, finished.line), (old(thread), Some(line)));
        worker.letter_arrived(&letter).unwrap();
    }
    simulation.settles().await;
    let log = worker.after(parent, 0, 100).unwrap();
    let times = |of: &str| {
        let is_it = |kind: &EventKind| matches!(kind, EventKind::SubthreadFinished { title, .. } if title == of);
        log.iter().filter(|event| is_it(&event.kind)).count()
    };
    let titles = ["Told", "Missed", "Again", "Working", "Waited", "Archived"];
    assert_eq!(titles.map(times), [0, 1, 1, 1, 1, 0]);
    simulation
        .tell(LOCAL_DEVICE, parent, "anything else?")
        .await;
    let delivered = simulation.runtime.delivered_to(parent).join("\n");
    assert_eq!(
        delivered.matches("You were waiting for").count(),
        1,
        "{delivered}"
    );
    for title in ["Missed", "Again", "Working", "Waited"] {
        let news = format!("subthread \"{title}\"");
        assert_eq!(delivered.matches(&news).count(), 1, "{title}: {delivered}");
    }
    assert!(!delivered.contains("\"Told\"") && !delivered.contains("\"Archived\""));
}

#[tokio::test]
async fn a_message_an_older_mehd_held_doesnt_keep_a_wait_going() {
    let simulation = after_an_older_mehd().await;
    let parent = old("0000000009JJJJJJJJJJJJJJJJ");
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    let is_told = || simulation.news(parent).len() == 1;
    simulation.until("the parent should hear", is_told).await;
    let is_over = || worker.summary(parent).unwrap().waits.is_empty();
    simulation.until("the wait should end", is_over).await;
}

#[tokio::test]
async fn a_subthread_deleted_while_it_waits_was_stopped() {
    let its = Family::new().await;
    let wait = wait_for(Awaited::Time);
    its.worker().wait(its.child, wait).await.unwrap();
    its.ends().await;
    assert_eq!(its.told(), 0, "it goes on by itself");
    its.worker().delete(its.child).await.unwrap();
    assert_eq!(its.hears(1).await[0].0, SubthreadEnd::Stopped);
}

#[tokio::test]
async fn a_subthread_that_cant_start_again_after_it_was_woken_failed() {
    let mut its = Family::new().await;
    its.ends().await;
    its.hears(1).await;
    its.simulation.restart().await;
    its.simulation.runtime.cant_start(true);
    let woken = its.worker().wake(its.child, "The checks failed.".into());
    woken.await.unwrap();
    let has_failed = || its.worker().summary(its.child).unwrap().now().failed;
    its.simulation.until("it should fail", has_failed).await;
    assert_eq!(its.hears(2).await[1].0, SubthreadEnd::Failed);
}

#[tokio::test]
async fn a_subthread_that_asks_beside_a_dev_server_needs_the_person() {
    let its = Family::new().await;
    let server = BackgroundTask {
        id: "b1".into(),
        subject: "npm run dev".into(),
        since_ms: None,
        is_left: false,
        helper: None,
    };
    its.says(EventKind::Background {
        tasks: vec![server],
    });
    let asked = its
        .worker()
        .ask_user(its.child, "Blue or green?".into(), vec![], None);
    asked.await.unwrap();
    its.ends().await;
    let news = its.hears(1).await;
    assert!(news[0].1, "{news:?}");
}

#[tokio::test]
async fn a_subthread_deleted_on_another_device_was_stopped() {
    let simulation = Simulation::new(2);
    let parent = simulation.thread(LOCAL_DEVICE, "Parent", None).await;
    simulation.ends(LOCAL_DEVICE, parent, "Parent").await;
    let child = simulation
        .thread(REMOTE_DEVICE, "Child", Some(parent))
        .await;
    let there = simulation.devices[REMOTE_DEVICE].worker();
    there.wait(child, wait_for(Awaited::Time)).await.unwrap();
    simulation.ends(REMOTE_DEVICE, child, "Child").await;
    there.delete(child).await.unwrap();
    simulation.settles().await;
    let news = simulation.news(parent);
    assert_eq!(news.len(), 1, "{news:?}");
    assert_eq!(news[0].0, SubthreadEnd::Stopped);
}

#[tokio::test]
async fn a_subthread_that_ends_keeps_the_reason_you_should_look() {
    let its = Family::new().await;
    let why = "maria asked for changes on #65.".to_owned();
    let noted = its.worker().unread_because(its.child, why.clone());
    noted.await.unwrap();
    its.ends().await;
    its.simulation.settles().await;
    let summary = its.worker().summary(its.child).unwrap();
    assert!(summary.is_unread());
    assert_eq!(summary.unread_because, Some(why));
}

#[tokio::test]
async fn a_subthread_is_unread_if_its_parent_rests_and_doesnt_wait_for_it() {
    let its = Family::new().await;
    let is_unread = || its.worker().summary(its.child).unwrap().unread.is_some();
    its.ends().await;
    its.simulation.settles().await;
    assert!(is_unread());

    let wait = wait_for(Awaited::Threads {
        threads: vec![its.child],
    });
    its.simulation.tell(LOCAL_DEVICE, its.child, "go on").await;
    its.worker().wait(its.parent, wait).await.unwrap();
    its.ends().await;
    its.simulation.until_delivered(its.parent, 2).await;
    assert!(!is_unread(), "its parent waited for it");

    its.simulation.tell(LOCAL_DEVICE, its.child, "go on").await;
    its.ends().await;
    its.simulation
        .ends(LOCAL_DEVICE, its.parent, "Parent")
        .await;
    its.simulation.settles().await;
    assert!(!is_unread(), "its parent was at work");
}
