use super::{questions::says_all_of_it, *};
use meh_proto::event::Sender;

impl Family {
    async fn belongs_to(&self, parent: Option<ThreadId>) {
        let parent = parent.map(|thread| Sender {
            thread,
            title: "Parent".into(),
        });
        let moved = self.worker().set_parent(self.child, parent);
        moved.await.unwrap();
    }
}

#[tokio::test]
async fn a_thread_that_already_asks_something_tells_the_one_that_adopts_it() {
    let its = Family::new().await;
    its.belongs_to(None).await;
    let id = its.child_asks().await;
    assert_eq!(its.told(), 0, "nobody coordinates it");
    its.belongs_to(Some(its.parent)).await;
    let news = its.hears(1).await;
    assert!(news[0].1, "it waits for someone");
    let delivered = its.next_words_to(its.parent).await;
    says_all_of_it(&delivered, its.child, id);
}

#[tokio::test]
async fn a_thread_that_finished_before_its_device_heard_who_adopted_it_tells_them() {
    let its = Family::new().await;
    its.belongs_to(None).await;
    its.ends().await;
    let is_unread = || its.worker().summary(its.child).unwrap().unread.is_some();
    assert!(is_unread(), "the person hears of it");
    assert_eq!(its.told(), 0, "nobody coordinates it");
    its.belongs_to(Some(its.parent)).await;
    assert_eq!(its.hears(1).await, [finished("result of Child")]);
    its.simulation
        .tell(LOCAL_DEVICE, its.child, "carry on")
        .await;
    its.ends().await;
    its.hears(2).await;
}

#[tokio::test]
async fn an_adoption_that_arrives_twice_is_noted_once() {
    let its = Family::new().await;
    its.belongs_to(None).await;
    for _ in 0..2 {
        its.belongs_to(Some(its.parent)).await;
    }
    let log = its.worker().after(its.child, 0, 100).unwrap();
    let is_it = |kind: &EventKind| matches!(kind, EventKind::ParentChanged { parent: Some(_) });
    assert_eq!(log.iter().filter(|event| is_it(&event.kind)).count(), 1);
}
