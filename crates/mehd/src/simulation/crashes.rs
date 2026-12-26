use super::{LOCAL_DEVICE, REMOTE_DEVICE, Simulation};
use crate::tools::Tools;
use meh_proto::event::Archived;
use serde_json::json;

#[tokio::test]
async fn news_is_told_once_wherever_mehd_stops() {
    let world = Simulation::new(1);
    let parent = world.thread(LOCAL_DEVICE, "Parent", None).await;
    let quick = world.thread(LOCAL_DEVICE, "Quick", Some(parent)).await;
    let slow = world.thread(LOCAL_DEVICE, "Slow", Some(parent)).await;
    world.crowd.finish(quick, "Quick");
    world.until_over(LOCAL_DEVICE, quick).await;
    world.devices[LOCAL_DEVICE]
        .worker()
        .tool_done(parent)
        .await
        .unwrap();
    world.crowd.finish(parent, "Parent");
    world.until_over(LOCAL_DEVICE, parent).await;
    world.crowd.finish(slow, "Slow");
    world.until_over(LOCAL_DEVICE, slow).await;
    world.tell(LOCAL_DEVICE, quick, "go on").await;
    world.crowd.finish(quick, "Quick");
    world.until_over(LOCAL_DEVICE, quick).await;
    world.tell(LOCAL_DEVICE, parent, "what's new?").await;
    world.crowd.finish(parent, "Parent");
    world.until_over(LOCAL_DEVICE, parent).await;
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn a_wait_ends_once_wherever_mehd_stops() {
    let world = Simulation::new(1);
    let parent = world.thread(LOCAL_DEVICE, "Parent", None).await;
    let quick = world.thread(LOCAL_DEVICE, "Quick", Some(parent)).await;
    let slow = world.thread(LOCAL_DEVICE, "Slow", Some(parent)).await;
    let tools = Tools::new();
    tools.connect(world.devices[LOCAL_DEVICE].clone());
    let both = json!({"on": [quick, slow]});
    tools.run(parent, "wait", both).await.unwrap();
    world.crowd.finish(quick, "Quick");
    world.until_over(LOCAL_DEVICE, quick).await;
    world.crowd.finish(parent, "Parent");
    world.crowd.finish(slow, "Slow");
    world.until_heard(parent, 2).await;
    world.crowd.finish(parent, "Parent");
    world.until_over(LOCAL_DEVICE, parent).await;
    let heard = world.crowd.heard_by(parent);
    assert!(heard[1].contains("You were waiting for"), "{heard:?}");
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn news_from_another_device_is_told_once_wherever_they_stop() {
    let world = Simulation::new(2);
    let parent = world.thread(LOCAL_DEVICE, "Parent", None).await;
    let first = world.thread(REMOTE_DEVICE, "First", Some(parent)).await;
    let second = world.thread(REMOTE_DEVICE, "Second", Some(parent)).await;
    world.crowd.finish(first, "First");
    world.until_over(REMOTE_DEVICE, first).await;
    world.crowd.finish(parent, "Parent");
    world.until_over(LOCAL_DEVICE, parent).await;
    world.crowd.finish(second, "Second");
    world.until_over(REMOTE_DEVICE, second).await;
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn a_start_that_fails_settles_wherever_mehd_stops() {
    let world = Simulation::new(1);
    let parent = world.thread(LOCAL_DEVICE, "Parent", None).await;
    world.ends(LOCAL_DEVICE, parent, "Parent").await;
    let child = world.thread(LOCAL_DEVICE, "Child", Some(parent)).await;
    world.ends(LOCAL_DEVICE, child, "Child").await;
    world.crowd.cant_start(true);
    let broken = world.create(LOCAL_DEVICE, "Broken", Some(parent)).await;
    world.until_over(LOCAL_DEVICE, broken).await;
    world.crowd.cant_start(false);
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}

#[tokio::test]
async fn a_subthread_woken_deleted_or_archived_in_line_settles_wherever_mehd_stops() {
    let world = Simulation::new(1);
    let parent = world.thread(LOCAL_DEVICE, "Parent", None).await;
    world.ends(LOCAL_DEVICE, parent, "Parent").await;
    let mut children = vec![];
    for title in ["Woken", "Deleted"] {
        let child = world.thread(LOCAL_DEVICE, title, Some(parent)).await;
        world.ends(LOCAL_DEVICE, child, title).await;
        children.push(child);
    }
    world.tell(LOCAL_DEVICE, parent, "carry on").await;
    let worker = world.devices[LOCAL_DEVICE].worker();
    worker.set_most_turns(Some(1)).unwrap();
    for child in &children {
        let why = "The checks failed.".into();
        worker.wake(*child, why).await.unwrap();
    }
    worker.delete(children[1]).await.unwrap();
    let in_line = world.create(LOCAL_DEVICE, "Archived", Some(parent)).await;
    let archives = worker.archive(in_line, Archived::ByHand);
    archives.await.unwrap();
    world.ends(LOCAL_DEVICE, parent, "Parent").await;
    world.until_heard(children[0], 2).await;
    world.ends(LOCAL_DEVICE, children[0], "Woken").await;
    world.crowd.is_led(false);
    world.survives_every_stop(parent).await;
}
