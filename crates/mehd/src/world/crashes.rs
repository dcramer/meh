use super::{HERE, THERE, World};
use crate::tools::Tools;
use meh_proto::event::Archived;
use serde_json::json;

#[tokio::test]
async fn news_is_told_once_wherever_mehd_stops() {
    let world = World::new(1);
    let parent = world.thread(HERE, "Parent", None).await;
    let quick = world.thread(HERE, "Quick", Some(parent)).await;
    let slow = world.thread(HERE, "Slow", Some(parent)).await;
    world.crowd.finish(quick, "Quick");
    world.until_over(HERE, quick).await;
    world.devices[HERE]
        .worker()
        .tool_done(parent)
        .await
        .unwrap();
    world.crowd.finish(parent, "Parent");
    world.until_over(HERE, parent).await;
    world.crowd.finish(slow, "Slow");
    world.until_over(HERE, slow).await;
    world.tell(HERE, quick, "go on").await;
    world.crowd.finish(quick, "Quick");
    world.until_over(HERE, quick).await;
    world.tell(HERE, parent, "what's new?").await;
    world.crowd.finish(parent, "Parent");
    world.until_over(HERE, parent).await;
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn a_wait_ends_once_wherever_mehd_stops() {
    let world = World::new(1);
    let parent = world.thread(HERE, "Parent", None).await;
    let quick = world.thread(HERE, "Quick", Some(parent)).await;
    let slow = world.thread(HERE, "Slow", Some(parent)).await;
    let tools = Tools::new();
    tools.connect(world.devices[HERE].clone());
    let both = json!({"for": "threads", "threads": [quick, slow]});
    tools.run(parent, "wait", both).await.unwrap();
    world.crowd.finish(quick, "Quick");
    world.until_over(HERE, quick).await;
    world.crowd.finish(parent, "Parent");
    world.crowd.finish(slow, "Slow");
    world.until_heard(parent, 2).await;
    world.crowd.finish(parent, "Parent");
    world.until_over(HERE, parent).await;
    let heard = world.crowd.heard_by(parent);
    assert!(heard[1].contains("You were waiting for"), "{heard:?}");
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn news_from_another_device_is_told_once_wherever_they_stop() {
    let world = World::new(2);
    let parent = world.thread(HERE, "Parent", None).await;
    let first = world.thread(THERE, "First", Some(parent)).await;
    let second = world.thread(THERE, "Second", Some(parent)).await;
    world.crowd.finish(first, "First");
    world.until_over(THERE, first).await;
    world.crowd.finish(parent, "Parent");
    world.until_over(HERE, parent).await;
    world.crowd.finish(second, "Second");
    world.until_over(THERE, second).await;
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn a_start_that_fails_settles_wherever_mehd_stops() {
    let world = World::new(1);
    let parent = world.thread(HERE, "Parent", None).await;
    world.ends(HERE, parent, "Parent").await;
    let child = world.thread(HERE, "Child", Some(parent)).await;
    world.ends(HERE, child, "Child").await;
    world.crowd.cant_start(true);
    let broken = world.create(HERE, "Broken", Some(parent)).await;
    world.until_over(HERE, broken).await;
    world.crowd.cant_start(false);
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn a_wait_that_ends_without_turns_left_settles_wherever_mehd_stops() {
    let world = World::new(1);
    let parent = world.thread(HERE, "Parent", None).await;
    world.ends(HERE, parent, "Parent").await;
    let child = world.thread(HERE, "Child", Some(parent)).await;
    world.ends(HERE, child, "Child").await;
    let worker = world.devices[HERE].worker();
    for turn in 0..8 {
        worker.wake(parent, "Checks failed.".into()).await.unwrap();
        world.until_heard(parent, turn + 2).await;
        world.ends(HERE, parent, "Parent").await;
    }
    world.tell(HERE, child, "go on").await;
    let tools = Tools::new();
    tools.connect(world.devices[HERE].clone());
    let one = json!({"for": "threads", "threads": [child]});
    tools.run(parent, "wait", one).await.unwrap();
    world.crowd.finish(child, "Child");
    world.until_over(HERE, child).await;
    let waits = || !worker.summary(parent).unwrap().waits.is_empty();
    world.until("the wait should end", || !waits()).await;
    world.settles().await;
    assert_eq!(world.crowd.heard_by(parent).len(), 9);
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn a_subthread_woken_deleted_or_archived_in_line_settles_wherever_mehd_stops() {
    let world = World::new(1);
    let parent = world.thread(HERE, "Parent", None).await;
    world.ends(HERE, parent, "Parent").await;
    let mut children = vec![];
    for title in ["Woken", "Deleted"] {
        let child = world.thread(HERE, title, Some(parent)).await;
        world.ends(HERE, child, title).await;
        children.push(child);
    }
    world.tell(HERE, parent, "carry on").await;
    let worker = world.devices[HERE].worker();
    worker.set_most_turns(Some(1)).unwrap();
    for child in &children {
        let why = "The checks failed.".into();
        worker.wake(*child, why).await.unwrap();
    }
    worker.delete(children[1]).await.unwrap();
    let in_line = world.create(HERE, "Archived", Some(parent)).await;
    let archives = worker.archive(in_line, Archived::ByHand);
    archives.await.unwrap();
    world.ends(HERE, parent, "Parent").await;
    world.until_heard(children[0], 2).await;
    world.ends(HERE, children[0], "Woken").await;
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}
