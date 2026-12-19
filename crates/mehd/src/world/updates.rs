use super::{HERE, World};
use crate::{
    home::Home,
    update::{Updates, file_name},
};
use meh_link::{
    api::NewVersion,
    build::{Build, sum_of},
};
use meh_testing::until;
use std::time::Duration;

const NEWER: &str = "#!/bin/sh\necho mehd 99.0.0\n";

#[tokio::test]
async fn turns_start_again_when_a_new_version_cant_be_put_in_place() {
    let world = World::new(1);
    let desk = world.devices[HERE].clone();
    let home = Home(world.dir.join("home"));
    let own = world.dir.join("mehd");
    let in_its_way = home.0.join("updates/previous");
    std::fs::create_dir_all(&in_its_way).unwrap();
    std::fs::write(&own, "the old one").unwrap();

    let updates = Updates::default();
    updates.look_at_itself().unwrap();
    let program = world.dir.join("newer");
    std::fs::write(&program, NEWER).unwrap();
    let build = Build {
        file: file_name(),
        version: "99.0.0".into(),
        sum: sum_of(&program).unwrap(),
        size: NEWER.len() as u64,
        proof: None,
    };
    updates.take_build(&home, build).unwrap();
    assert_eq!(updates.take_part(0, NEWER.as_bytes()).await, Ok(true));
    let proven = tokio::time::timeout(Duration::ZERO, updates.prove(None, &home));
    assert!(proven.await.is_err());

    let ready = tokio::spawn({
        let (updates, home, desk, own) = (updates.clone(), home, desk.clone(), own.clone());
        async move { updates.ready(&home, &desk, &own).await }
    });
    let told = until(
        async || desk.info().update.next,
        |new| new.as_ref().is_some_and(|new| new.again_ms.is_some()),
    );
    let told = told.await.unwrap();
    assert!(told.was_sent && !told.is_given_up(), "{told:?}");
    assert_eq!(desk.info().threads.hold, None);
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "the old one");
    let thread = world.thread(HERE, "Still works", None).await;
    world.ends(HERE, thread, "Still works").await;
    assert!(!ready.is_finished(), "it rests");

    updates.now().unwrap();
    let again = until(
        async || desk.info().update.next,
        |new| {
            let is_later = |new: &NewVersion| new.failed_ms > told.failed_ms;
            new.as_ref().is_some_and(is_later)
        },
    );
    assert!(again.await.unwrap().again_ms > told.again_ms);
    std::fs::remove_dir(in_its_way).unwrap();
    world.tell(HERE, thread, "And now?").await;
    world.ends(HERE, thread, "Still works").await;
    assert!(!ready.is_finished(), "it was asked for one try");

    updates.now().unwrap();
    assert_eq!(ready.await.unwrap(), "99.0.0".parse().unwrap());
    assert_eq!(std::fs::read_to_string(&own).unwrap(), NEWER);
}
