use super::{LOCAL_DEVICE, Simulation};
use meh_daemon_common::{home::Home, update::Updater};
use meh_link::{
    api::NewVersion,
    build::{Build, sum_of},
    release::{BuildNumber, Channel},
};
use meh_proto::{profile::Harness, system::System};
use meh_testing::until;
use std::time::Duration;

const NEWER: &str = "#!/bin/sh\necho mehd 99.0.0\n";

#[tokio::test]
async fn turns_start_again_when_a_new_version_cant_be_put_in_place() {
    let simulation = Simulation::new(1);
    let local_device = simulation.devices[LOCAL_DEVICE].clone();
    let home = Home(simulation.dir.join("home"));
    let own = simulation.dir.join("mehd");
    let in_its_way = home.0.join("updates/previous");
    std::fs::create_dir_all(&in_its_way).unwrap();
    std::fs::write(&own, "the old one").unwrap();

    let updates = Updater::default();
    updates.look_at_itself().unwrap();
    let program = simulation.dir.join("newer");
    std::fs::write(&program, NEWER).unwrap();
    let build = Build {
        file: System::OF_THE_MEHD_HERE.mehd().to_owned(),
        version: "99.0.0".into(),
        sum: sum_of(&program).unwrap(),
        size: NEWER.len() as u64,
        number: Some(BuildNumber::new(u32::MAX)),
        channel: Some(Channel::Dev),
        ..Build::default()
    };
    let is_sent = async || {
        updates.take_build(&home, build.clone()).unwrap();
        assert_eq!(updates.take_part(0, NEWER.as_bytes()).await, Ok(true));
    };
    is_sent().await;
    let proven = tokio::time::timeout(Duration::ZERO, updates.prove(None, &home));
    assert!(proven.await.is_err());

    let ready = tokio::spawn({
        let (updates, home, local_device, own) = (
            updates.clone(),
            home.clone(),
            local_device.clone(),
            own.clone(),
        );
        async move {
            let report = |next| local_device.set_info(|info| info.update.next = next);
            updates.install_when_ready(&home, &own, report).await
        }
    });
    let told = until(
        async || local_device.info().update.next,
        |new| new.as_ref().is_some_and(NewVersion::went_wrong),
    );
    let told = told.await.unwrap();
    assert_eq!((&told.rolled_back, told.again_ms), (&None, None));
    assert!(told.never_ran);
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "the old one");
    let thread = simulation.thread(LOCAL_DEVICE, "Still works", None).await;
    simulation.ends(LOCAL_DEVICE, thread, "Still works").await;
    assert!(!ready.is_finished(), "it waits until it's installed again");

    std::fs::remove_dir(in_its_way).unwrap();
    is_sent().await;
    updates.now().unwrap();
    assert_eq!(ready.await.unwrap(), "99.0.0".parse().unwrap());
    assert_eq!(std::fs::read_to_string(&own).unwrap(), NEWER);
}

#[tokio::test]
async fn an_agents_update_waits_for_its_turns_but_not_for_one_that_is_only_open() {
    let simulation = Simulation::new(1);
    let local_device = &simulation.devices[LOCAL_DEVICE];
    let agent = Harness::IN_MEH[0];
    let now = || {
        (
            local_device.has_a_turn(agent),
            local_device.is_agent_open(agent),
        )
    };
    assert_eq!(now(), (false, false));

    simulation.runtime.is_led(true);
    let thread = simulation.thread(LOCAL_DEVICE, "Fix race", None).await;
    assert_eq!(now(), (true, true));

    simulation.ends(LOCAL_DEVICE, thread, "Fix race").await;
    simulation.until_idle(LOCAL_DEVICE, thread).await;
    assert_eq!(now(), (false, true), "its copy is still used");
}
