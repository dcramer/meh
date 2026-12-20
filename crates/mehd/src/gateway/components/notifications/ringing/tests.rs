use super::*;

#[test]
fn a_finished_thread_rings_only_if_you_left_before_it_was_listed() {
    let came = 60 * MINUTE_MS;
    let hearing = |used: u64, now: u64| Hearing::of(came, used * MINUTE_MS, now * MINUTE_MS);
    assert_eq!(hearing(61, 61), Hearing::WasSeen);
    assert_eq!(hearing(61, 90), Hearing::WasSeen, "you left later");
    assert_eq!(
        hearing(58, 60),
        Hearing::MayBeSeen,
        "you may just be reading"
    );
    assert_eq!(hearing(58, 63), Hearing::Rings);
    assert_eq!(hearing(20, 60), Hearing::Rings);
}
