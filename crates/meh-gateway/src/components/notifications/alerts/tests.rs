use super::*;

#[test]
fn finished_status_requires_inactivity_and_no_activity_since_arrival() {
    let came = 60 * MINUTE_MS;
    let status = |used: u64, now: u64| FinishedStatus::of(came, used * MINUTE_MS, now * MINUTE_MS);
    assert_eq!(status(61, 61), FinishedStatus::ActiveSinceArrival);
    assert_eq!(
        status(61, 90),
        FinishedStatus::ActiveSinceArrival,
        "you left later"
    );
    assert_eq!(
        status(58, 60),
        FinishedStatus::WaitingForInactivity,
        "you may just be reading"
    );
    assert_eq!(status(58, 63), FinishedStatus::EligibleForBatch);
    assert_eq!(status(20, 60), FinishedStatus::EligibleForBatch);
}
