use super::*;
use meh_link::api::Asks;
use meh_proto::{event::Sender, id::QuestionId};

const QUESTION: &str = "Which database?\n\nBoth work, but **only one** is on every device.";

fn asks(id: QuestionId) -> Option<Box<Asks>> {
    Some(Box::new(Asks {
        id,
        question: QUESTION.into(),
        choices: vec!["SQLite".into(), "Postgres".into()],
        pick: Some(1),
        only_the_person: false,
    }))
}

pub(super) fn says_all_of_it(delivered: &str, child: ThreadId, id: QuestionId) {
    let whole = format!("{QUESTION}\n\n1. SQLite\n2. Postgres (its pick)");
    assert_eq!(delivered.matches(&whole).count(), 1, "{delivered}");
    let answers = format!("thread_answer: thread {child}, question {id}");
    assert!(delivered.contains(&answers), "{delivered}");
}

impl Family {
    pub(super) async fn child_asks(&self) -> QuestionId {
        let choices = vec!["SQLite".into(), "Postgres".into()];
        let asked = self
            .worker()
            .ask_user(self.child, QUESTION.into(), choices, Some(1));
        asked.await.unwrap();
        self.ends().await;
        let summary = self.worker().summary(self.child).unwrap();
        summary.question.unwrap()
    }
}

#[tokio::test]
async fn a_parent_hears_the_whole_question_and_its_row_stays_short() {
    let its = Family::new().await;
    let id = its.child_asks().await;
    let short = (SubthreadEnd::Finished, true, "It asks: Which database?");
    let news = its.hears(1).await;
    assert_eq!((news[0].0, news[0].1, news[0].2.as_str()), short);
    assert_eq!(its.simulation.runtime.delivered_to(its.parent).len(), 1);
    let delivered = its.next_words_to(its.parent).await;
    says_all_of_it(&delivered, its.child, id);

    let tools = Tools::new();
    tools.connect(its.simulation.devices[LOCAL_DEVICE].clone());
    let last = json!({"thread": its.child, "limit": 1});
    let read: serde_json::Value =
        serde_json::from_str(&tools.run(its.parent, "thread_read", last).await.unwrap()).unwrap();
    assert_eq!(read["question"]["text"], QUESTION);
    assert_eq!(read["question"]["id"], id.to_string());
    assert_eq!(read["question"]["can_answer"], true);

    let parent = Sender {
        thread: its.parent,
        title: "Parent".into(),
    };
    let own = DeviceId::made_at(1);
    let answer = its
        .worker()
        .answer_as_thread(its.child, id, "SQLite".into(), own, parent);
    answer.await.unwrap();
    its.simulation.until_delivered(its.child, 2).await;
    let last = json!({"thread": its.child, "limit": 1});
    let read: serde_json::Value =
        serde_json::from_str(&tools.run(its.parent, "thread_read", last).await.unwrap()).unwrap();
    assert!(read.get("question").is_none(), "{read}");
}

#[tokio::test]
async fn a_question_from_elsewhere_arrives_once_whichever_of_its_two_ways_is_first() {
    for summary_is_first in [true, false] {
        let its = Family::new().await;
        let (far, question) = (ThreadId::made_at(7), QuestionId::made_at(3));
        let wait = wait_for(Awaited::Threads { threads: vec![far] });
        let id = wait.id;
        its.worker().wait(its.parent, wait).await.unwrap();
        let news = Finished {
            waits_for_you: true,
            question: asks(question),
            ..from_elsewhere(far, its.parent, Some(5))
        };
        let needs_you = Other::There {
            title: "Far".into(),
            line: 5,
            parent: Some(its.parent),
            goes_on: false,
            is_active: false,
            needs_you: true,
            failed: false,
            asks_parent: false,
            question: None,
            needs_person: true,
            is: "It waits for the person.".into(),
        };
        let ended = ExternalUpdate::Others {
            waits: vec![id],
            are: [(far, needs_you)].into(),
        };
        if summary_is_first {
            its.worker().know(its.parent, ended).await.unwrap();
            its.simulation.until_delivered(its.parent, 2).await;
            its.simulation
                .ends(LOCAL_DEVICE, its.parent, "Parent")
                .await;
            its.worker().put_news(news, None).unwrap();
            its.next_words_to(its.parent).await;
        } else {
            its.worker().put_news(news, None).unwrap();
            its.worker().know(its.parent, ended).await.unwrap();
            its.simulation.until_delivered(its.parent, 2).await;
        }
        let delivered = its.simulation.runtime.delivered_to(its.parent).join("\n");
        says_all_of_it(&delivered, far, question);
    }
}
