use super::{LOCAL_DEVICE, Simulation};
use crate::runner::{EphemeralOutput, SessionOutput};
use meh_link::api::Report;
use meh_proto::quota::Reading;

fn reading(window: &str, used_percent: f64, as_of_ms: u64) -> Reading {
    Reading {
        name: None,
        limit: "all".into(),
        window: window.into(),
        used_percent,
        resets_at_ms: None,
        as_of_ms,
    }
}

#[tokio::test]
async fn a_device_that_comes_back_says_how_much_of_each_limit_is_used() {
    let simulation = Simulation::new(1);
    let thread = simulation.thread(LOCAL_DEVICE, "One", None).await;
    let outpost = &simulation.devices[LOCAL_DEVICE];
    let mut updates = outpost.worker().updates();
    let newest = [reading("5-hour", 40., 2), reading("week", 9., 1)];
    for readings in [
        vec![reading("5-hour", 30., 1), newest[1].clone()],
        vec![newest[0].clone()],
    ] {
        let said = SessionOutput::Ephemeral(EphemeralOutput::Quota(readings));
        let _ = simulation.runtime.0.lock().unwrap().outputs[&thread].send(said);
        let is_read = async {
            while !matches!(
                updates.recv().await.unwrap(),
                crate::worker::Update::Quota { .. }
            ) {}
        };
        meh_testing::soon(is_read).await;
    }
    let (_session, mut reports) = outpost.open(None).await;
    let said = async {
        loop {
            if let Report::Quota { readings, .. } = reports.recv().await.unwrap() {
                return readings;
            }
        }
    };
    assert_eq!(meh_testing::soon(said).await, newest);
}
