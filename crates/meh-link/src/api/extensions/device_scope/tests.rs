use super::*;
use serde_json::{Value, json};

fn device(at: u64) -> DeviceId {
    DeviceId::made_at(at)
}

fn read(json: Value) -> DeviceScope {
    serde_json::from_value(json).unwrap()
}

fn has<'a>(tags: &'a [&'a str]) -> impl Fn(&str) -> TagMatch {
    |tag| match tags.contains(&tag) {
        true => TagMatch::Yes,
        false => TagMatch::No,
    }
}

#[test]
fn what_was_saved_before_reads_and_is_written_as_it_was() {
    let [a, b] = [1, 2].map(device);
    for json in [
        json!({"type": "every"}),
        json!({"type": "tag", "tag": "gpu"}),
        json!({"type": "only", "devices": [a, b]}),
        json!({"type": "only", "devices": []}),
    ] {
        assert_eq!(serde_json::to_value(read(json.clone())).unwrap(), json);
    }
    let gpu = read(json!({"type": "tag", "tag": "gpu"}));
    assert_eq!(gpu.chosen(a, has(&["gpu"])), TagMatch::Yes);
    assert_eq!(gpu.chosen(a, has(&[])), TagMatch::No);
}

#[test]
fn what_older_ones_cant_say_is_never_written_as_something_else() {
    let mut but_one = DeviceScope::EVERY;
    but_one.turn_device(device(1), false, has(&[]));
    let mut off_but_kept = but_one.clone();
    off_but_kept.turn_every(false);
    let mut both = DeviceScope::only([device(1)]);
    both.turn_tag("gpu", true);
    for its in [but_one, off_but_kept, both] {
        let json = serde_json::to_value(&its).unwrap();
        assert_eq!(json["type"], "mixed");
        assert_eq!(read(json), its);
    }
}

#[test]
fn a_devices_own_choice_wins_then_a_tag_thats_off_then_one_thats_on() {
    let mut its = DeviceScope::EVERY;
    its.turn_tag("windows", false);
    its.turn_every(false);
    its.turn_tag("gpu", true);
    let [own, other] = [1, 2].map(device);
    assert_eq!(its.chosen(other, has(&["gpu"])), TagMatch::Yes);
    assert_eq!(its.chosen(other, has(&["gpu", "windows"])), TagMatch::No);
    assert_eq!(its.chosen(other, has(&[])), TagMatch::No);
    its.turn_device(own, true, has(&["windows"]));
    assert_eq!(its.chosen(own, has(&["windows"])), TagMatch::Yes);
    assert!(its.is_picked(own, has(&["windows"])));
    assert!(!its.is_picked(own, has(&["gpu"])), "it's on anyway");
}

#[test]
fn turning_every_device_off_and_on_gives_none_back_that_was_off() {
    let (mut its, own) = (DeviceScope::EVERY, device(1));
    its.turn_device(own, false, has(&[]));
    its.turn_tag("windows", false);
    let before = its.clone();
    its.turn_every(false);
    assert!(its.is_nowhere());
    its.turn_every(true);
    assert_eq!(its, before);
    its.turn_tag("windows", true);
    its.turn_device(own, true, has(&[]));
    assert_eq!(its, DeviceScope::EVERY);
}

#[test]
fn a_tag_nobody_knows_yet_decides_nothing_yet() {
    let unsure = |_: &str| TagMatch::NotYet;
    let mut but_gpu = DeviceScope::EVERY;
    but_gpu.turn_tag("gpu", false);
    let gpu = DeviceScope::tagged("gpu".to_owned());
    for its in [&but_gpu, &gpu] {
        assert_eq!(its.chosen(device(1), unsure), TagMatch::NotYet);
    }
    assert_eq!(but_gpu.chosen(device(1), has(&[])), TagMatch::Yes);
    assert_eq!(DeviceScope::EVERY.chosen(device(1), unsure), TagMatch::Yes);
}

#[test]
fn a_new_device_takes_over_what_the_old_one_was_told() {
    let [old, new] = [1, 2].map(device);
    for on in [true, false] {
        let mut its = DeviceScope::EVERY;
        its.every = !on;
        its.turn_device(old, on, has(&[]));
        its.hand_on(old, new);
        assert_eq!(its.devices(on).collect::<Vec<_>>(), [new]);
    }
}

#[test]
fn an_older_gateway_runs_it_only_where_it_was_picked() {
    let [own, other] = [1, 2].map(device);
    let mut its = DeviceScope::EVERY;
    its.turn_tag("windows", false);
    its.turn_device(other, false, has(&[]));
    its.turn_device(own, true, has(&["windows"]));
    let kept = serde_json::to_value(its.kept_as()).unwrap();
    assert_eq!(read(kept.clone()), its);
    assert_eq!(kept["type"], "only");
    assert_eq!(kept["devices"], json!([own]));
    let plain = DeviceScope::tagged("gpu".to_owned());
    let kept = serde_json::to_value(plain.kept_as()).unwrap();
    assert_eq!(kept, json!({"type": "tag", "tag": "gpu"}));
}
