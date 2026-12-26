use super::{LOCAL_DEVICE, REMOTE_DEVICE, Simulation};
use crate::tools::Tools;
use meh_proto::event::Archived;
use serde_json::json;

#[tokio::test]
async fn news_is_told_once_wherever_mehd_stops() {
    let simulation = Simulation::new(1);
    let parent = simulation.thread(LOCAL_DEVICE, "Parent", None).await;
    let quick = simulation.thread(LOCAL_DEVICE, "Quick", Some(parent)).await;
    let slow = simulation.thread(LOCAL_DEVICE, "Slow", Some(parent)).await;
    simulation.runtime.finish(quick, "Quick");
    simulation.until_over(LOCAL_DEVICE, quick).await;
    simulation.devices[LOCAL_DEVICE]
        .worker()
        .tool_done(parent)
        .await
        .unwrap();
    simulation.runtime.finish(parent, "Parent");
    simulation.until_over(LOCAL_DEVICE, parent).await;
    simulation.runtime.finish(slow, "Slow");
    simulation.until_over(LOCAL_DEVICE, slow).await;
    simulation.tell(LOCAL_DEVICE, quick, "go on").await;
    simulation.runtime.finish(quick, "Quick");
    simulation.until_over(LOCAL_DEVICE, quick).await;
    simulation.tell(LOCAL_DEVICE, parent, "what's new?").await;
    simulation.runtime.finish(parent, "Parent");
    simulation.until_over(LOCAL_DEVICE, parent).await;
    simulation.runtime.is_led(false);
    simulation.survives_every_checkpoint(parent).await;
}

#[tokio::test]
async fn a_wait_ends_once_wherever_mehd_stops() {
    let simulation = Simulation::new(1);
    let parent = simulation.thread(LOCAL_DEVICE, "Parent", None).await;
    let quick = simulation.thread(LOCAL_DEVICE, "Quick", Some(parent)).await;
    let slow = simulation.thread(LOCAL_DEVICE, "Slow", Some(parent)).await;
    let tools = Tools::new();
    tools.connect(simulation.devices[LOCAL_DEVICE].clone());
    let both = json!({"on": [quick, slow]});
    tools.run(parent, "wait", both).await.unwrap();
    simulation.runtime.finish(quick, "Quick");
    simulation.until_over(LOCAL_DEVICE, quick).await;
    simulation.runtime.finish(parent, "Parent");
    simulation.runtime.finish(slow, "Slow");
    simulation.until_delivered(parent, 2).await;
    simulation.runtime.finish(parent, "Parent");
    simulation.until_over(LOCAL_DEVICE, parent).await;
    let delivered = simulation.runtime.delivered_to(parent);
    assert!(
        delivered[1].contains("You were waiting for"),
        "{delivered:?}"
    );
    simulation.runtime.is_led(false);
    simulation.survives_every_checkpoint(parent).await;
}

#[tokio::test]
async fn news_from_another_device_is_told_once_wherever_they_stop() {
    let simulation = Simulation::new(2);
    let parent = simulation.thread(LOCAL_DEVICE, "Parent", None).await;
    let first = simulation
        .thread(REMOTE_DEVICE, "First", Some(parent))
        .await;
    let second = simulation
        .thread(REMOTE_DEVICE, "Second", Some(parent))
        .await;
    simulation.runtime.finish(first, "First");
    simulation.until_over(REMOTE_DEVICE, first).await;
    simulation.runtime.finish(parent, "Parent");
    simulation.until_over(LOCAL_DEVICE, parent).await;
    simulation.runtime.finish(second, "Second");
    simulation.until_over(REMOTE_DEVICE, second).await;
    simulation.runtime.is_led(false);
    simulation.survives_every_checkpoint(parent).await;
}

#[tokio::test]
async fn a_start_that_fails_settles_wherever_mehd_stops() {
    let simulation = Simulation::new(1);
    let parent = simulation.thread(LOCAL_DEVICE, "Parent", None).await;
    simulation.ends(LOCAL_DEVICE, parent, "Parent").await;
    let child = simulation.thread(LOCAL_DEVICE, "Child", Some(parent)).await;
    simulation.ends(LOCAL_DEVICE, child, "Child").await;
    simulation.runtime.cant_start(true);
    let broken = simulation
        .create(LOCAL_DEVICE, "Broken", Some(parent))
        .await;
    simulation.until_over(LOCAL_DEVICE, broken).await;
    simulation.runtime.cant_start(false);
    simulation.runtime.is_led(false);
    simulation.survives_every_checkpoint(parent).await;
}

#[tokio::test]
async fn a_subthread_woken_deleted_or_archived_in_line_settles_wherever_mehd_stops() {
    let simulation = Simulation::new(1);
    let parent = simulation.thread(LOCAL_DEVICE, "Parent", None).await;
    simulation.ends(LOCAL_DEVICE, parent, "Parent").await;
    let mut children = vec![];
    for title in ["Woken", "Deleted"] {
        let child = simulation.thread(LOCAL_DEVICE, title, Some(parent)).await;
        simulation.ends(LOCAL_DEVICE, child, title).await;
        children.push(child);
    }
    simulation.tell(LOCAL_DEVICE, parent, "carry on").await;
    let worker = simulation.devices[LOCAL_DEVICE].worker();
    worker.set_most_turns(Some(1)).unwrap();
    for child in &children {
        let why = "The checks failed.".into();
        worker.wake(*child, why).await.unwrap();
    }
    worker.delete(children[1]).await.unwrap();
    let in_line = simulation
        .create(LOCAL_DEVICE, "Archived", Some(parent))
        .await;
    let archives = worker.archive(in_line, Archived::ByHand);
    archives.await.unwrap();
    simulation.ends(LOCAL_DEVICE, parent, "Parent").await;
    simulation.until_delivered(children[0], 2).await;
    simulation.ends(LOCAL_DEVICE, children[0], "Woken").await;
    simulation.runtime.is_led(false);
    simulation.survives_every_checkpoint(parent).await;
}
