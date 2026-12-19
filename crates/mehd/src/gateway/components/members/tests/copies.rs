use super::{
    super::requests::remove_device,
    home::{Home, ITS_OWN, OURS, has, on},
};
use crate::gateway::{
    bench::{Worker, at_once},
    store::Store,
};
use meh_link::api::{Report, UpdateThere, WorkerInfo, members::RemoveDevice};
use meh_proto::id::{DeviceId, ThreadId};

fn is_removed(home: &Home) {
    let asked = RemoveDevice {
        device: home.old.id,
    };
    let by = home.by(home.laptop);
    at_once(remove_device(home.gateway().clone(), by, asked)).unwrap();
}

fn is_listed(home: &Home, thread: ThreadId) -> bool {
    home.listed().contains_key(&thread)
}

fn still_to_delete(home: &Home, on: DeviceId) -> Vec<ThreadId> {
    let store = Store::open(&home.bench.database()).unwrap();
    store.deletions(on).unwrap()
}

#[tokio::test]
async fn a_deleted_thread_stays_deleted_when_the_device_it_was_on_is_removed() {
    for said_before in [true, false] {
        let mut home = Home::new();
        if said_before {
            home.new.reports(home.gateway(), has("tower", &OURS));
        }
        home.is_deleted(OURS[1]).await;
        if !said_before {
            home.new.reports(home.gateway(), has("tower", &OURS));
        }
        assert_eq!(still_to_delete(&home, home.new.id), [OURS[1]]);
        is_removed(&home);
        home.new_comes_back_with(&OURS);
        assert!(!is_listed(&home, OURS[1]));
        let its = [OURS[0], OURS[2]];
        home.new_comes_back_with(&its);
        assert!(still_to_delete(&home, home.new.id).is_empty());
        assert_eq!(home.on(home.new.id), its.into());
    }
}

#[tokio::test]
async fn a_deleted_thread_stays_deleted_once_one_device_did_it() {
    let mut home = Home::new();
    let gateway = home.gateway().clone();
    home.is_deleted(OURS[1]).await;
    home.new.reports(&gateway, has("tower", &OURS));
    home.old.comes_back(&gateway);
    home.old.reports(&gateway, has("tower", &OURS));
    let gone = Report::ThreadGone { thread: OURS[1] };
    home.old.reports(&gateway, gone);
    assert!(still_to_delete(&home, home.old.id).is_empty());
    home.new_comes_back_with(&OURS);
    assert!(!is_listed(&home, OURS[1]));
}

#[tokio::test]
async fn a_deleted_thread_stays_deleted_on_a_third_device_after_a_replacement() {
    let mut home = Home::new();
    let gateway = home.gateway().clone();
    home.is_deleted(OURS[1]).await;
    home.new.reports(&gateway, has("tower", &OURS));
    let mut third = Worker::joins(&gateway, 4);
    third.reports(&gateway, has("tower", &OURS));
    home.replaces().unwrap();
    home.new_comes_back_with(&OURS);
    let gone = Report::ThreadGone { thread: OURS[1] };
    home.new.reports(&gateway, gone);
    third.comes_back(&gateway);
    third.reports(&gateway, has("tower", &OURS));
    assert!(!is_listed(&home, OURS[1]));
}

#[tokio::test]
async fn only_the_device_that_has_to_delete_a_thread_says_it_did() {
    let mut home = Home::new();
    let gateway = home.gateway().clone();
    home.is_deleted(OURS[1]).await;
    let elsewhere = Worker::joins(&gateway, 5);
    elsewhere.reports(&gateway, has("attic", &[]));
    let gone = Report::ThreadGone { thread: OURS[1] };
    elsewhere.reports(&gateway, gone);
    assert_eq!(still_to_delete(&home, home.old.id), [OURS[1]]);
    home.old.comes_back(&gateway);
    home.old.reports(&gateway, has("tower", &OURS));
    assert!(!is_listed(&home, OURS[1]));
}

#[tokio::test]
async fn a_thread_deleted_twice_goes_from_both_devices() {
    let home = Home::new();
    let gateway = home.gateway().clone();
    home.is_deleted(OURS[1]).await;
    let mut elsewhere = Worker::joins(&gateway, 5);
    elsewhere.reports(&gateway, has("attic", &[OURS[1]]));
    assert_eq!(home.listed()[&OURS[1]].worker, elsewhere.id);
    gateway.unlink(elsewhere.id, elsewhere.link);
    home.is_deleted(OURS[1]).await;
    for on in [home.old.id, elsewhere.id] {
        assert_eq!(still_to_delete(&home, on), [OURS[1]]);
    }
    elsewhere.comes_back(&gateway);
    elsewhere.reports(&gateway, has("attic", &[OURS[1]]));
    assert!(!is_listed(&home, OURS[1]));
}

#[tokio::test]
async fn a_device_cuts_off_no_other_by_naming_its_computer() {
    let mut home = Home::new();
    let gateway = home.gateway().clone();
    home.old.comes_back(&gateway);
    home.old.reports(&gateway, has("tower", &OURS));
    let own = gateway.id();
    let (own_link, _orders) = gateway.link(own);
    let hello = has("tower", &[]);
    gateway.report(own, own_link, vec![hello]).unwrap();
    let liar = Worker::joins(&gateway, 6);
    liar.reports(&gateway, has("tower", &[*ITS_OWN]));
    liar.reports(&gateway, has("tower", &[]));
    assert!(gateway.is_linked(home.old.id) && gateway.is_linked(own));
    assert_eq!(home.on(home.old.id).len(), OURS.len());
}

#[tokio::test]
async fn a_thread_another_device_has_too_never_leaves_the_list_when_its_own_is_removed() {
    let mut home = Home::whose_new_one_has(&OURS);
    let unread = |home: &Home| home.gateway().index().notifications.unread.clone();
    assert!(unread(&home).contains_key(&OURS[0]));
    is_removed(&home);
    assert_eq!(on(home.gateway(), home.new.id).len(), OURS.len());
    assert_eq!(home.bench.after_a_restart(), home.bench.shown());
    home.new_comes_back_with(&OURS);
    assert!(unread(&home).contains_key(&OURS[0]));
    assert_eq!(home.on(home.new.id).len(), OURS.len());
}

#[tokio::test]
async fn a_thread_a_third_device_has_keeps_its_notification_after_a_replacement() {
    let mut home = Home::whose_new_one_has(&OURS[1..]);
    let gateway = home.gateway().clone();
    let mut third = Worker::joins(&gateway, 4);
    third.reports(&gateway, has("tower", &OURS));
    home.replaces().unwrap();
    home.new_comes_back_with(&OURS[1..]);
    assert_eq!(home.listed()[&OURS[0]].worker, third.id);
    third.comes_back(&gateway);
    third.reports(&gateway, has("tower", &OURS));
    assert_eq!(home.listed()[&OURS[0]].worker, third.id);
    let unread = &gateway.index().notifications.unread;
    assert!(unread.contains_key(&OURS[0]));
}

#[tokio::test]
async fn replacing_one_that_was_only_removed_isnt_done() {
    let home = Home::whose_new_one_has(&OURS);
    is_removed(&home);
    let gone = home.replaces().unwrap_err();
    assert_eq!(gone.to_string(), "that device was removed");
}

#[tokio::test]
async fn one_that_starts_again_for_an_update_isnt_off() {
    let mut home = Home::whose_new_one_has(&OURS);
    let gateway = home.gateway().clone();
    home.old.comes_back(&gateway);
    let info = WorkerInfo {
        machine: Some("tower".into()),
        update: UpdateThere {
            is_restarting: true,
            ..UpdateThere::default()
        },
        ..WorkerInfo::default()
    };
    home.old.reports(&gateway, Report::Info { info });
    gateway.unlink(home.old.id, home.old.link);
    let refused = super::why(home.replaces());
    assert!(refused.contains("is online"), "{refused}");
}
