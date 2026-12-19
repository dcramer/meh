use crate::place::{Place, until_heard};
use meh_proto::event::{Event, EventKind, TurnEnd};
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[tokio::test]
async fn a_throwaway_mehd_has_a_pretend_name_and_only_this_computer_reaches_it() {
    for (more, name) in [
        (vec![("MEH_PRETEND", "atlas")], "atlas"),
        (
            vec![("MEH_PRETEND", "desk"), ("WSL_DISTRO_NAME", "Ubuntu")],
            "Ubuntu on desk",
        ),
    ] {
        let mut place = Place::new();
        place.start_with(&more);
        let file = place.folder.join("home/.meh/meh.json");
        place.until("meh status", |_| file.exists()).await;
        place.stop();
        let mut settings: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(settings["name"], name);

        settings["role"] = json!({"role": "gateway", "listen": [], "port": place.port.number});
        std::fs::write(&file, settings.to_string()).unwrap();
        place.start_with(&more);
        let said = place
            .until("meh status", |said| said.out.contains("Listening"))
            .await;
        let only = format!("Listening on 127.0.0.1:{}.", place.port.number);
        assert!(said.out.lines().any(|line| line == only), "{}", said.out);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_log_is_swapped_when_its_full_and_nothing_is_missed() {
    let mut place = Place::with_a_gateway().await;
    place.stop();
    let log = place.folder.join("home/.meh/mehd.log");
    let older = place.folder.join("home/.meh/mehd.log.1");
    let open = || {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true).open(&log).unwrap()
    };
    let fill = |last: &str| {
        let line = format!("{}\n", "x".repeat(1023));
        open().write_all(line.repeat(10 * 1024).as_bytes()).unwrap();
        writeln!(open(), "{last}").unwrap();
    };
    let is_small = || std::fs::metadata(&log).unwrap().len() < 100_000;

    fill("before it started");
    let mut command = place.command("mehd", &[]);
    let running = command.stdout(Stdio::null()).stderr(open()).spawn();
    place.running = Some(running.unwrap());
    let logs = place
        .until("meh logs -n 30", |said| said.out.contains("ready"))
        .await;
    assert!(logs.out.contains("before it started"), "{}", logs.out);
    assert!(is_small());

    fill("while it ran");
    let mut running = place.running.take().unwrap();
    let mut stop = Command::new("kill");
    assert!(
        stop.arg(running.id().to_string())
            .status()
            .unwrap()
            .success()
    );
    running.wait().unwrap();
    assert!(is_small());
    let new = std::fs::read_to_string(&log).unwrap();
    assert!(new.contains("stopping"), "{new}");
    let before = std::fs::read_to_string(&older).unwrap();
    assert!(before.contains("ready") && before.ends_with("while it ran\n"));
    assert!(!before.contains("before it started"));
    let logs = place.done("meh logs -n 30");
    assert!(logs.out.contains("while it ran") && logs.out.contains("stopping"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_carries_on_after_mehd_was_killed_and_what_it_left_is_gone() {
    let mut place = Place::with_a_gateway().await.with_a_project().await;
    let login = place.start_a_thread("Fix the login", "Login").await;
    until_heard(&place, "Fix the login", 1).await;

    let second = place.run("mehd");
    assert_eq!(second.code, 1);
    assert!(second.problem.contains("meh is already running here"));
    let state = place.index().await.threads[&login].summary.now();
    assert!(state.is_running(), "the second one did harm: {state:?}");
    let kept = place.folder.join("home/.meh/run/failure");
    assert!(!kept.exists(), "it isn't why this one would ever stop");

    let mut left = Command::new(meh_testing::lasting_program(&place.folder))
        .arg("600")
        .env("MEH_THREAD", login.to_string())
        .spawn()
        .unwrap();
    place.stop();
    place.start();
    until_heard(&place, "Fix the login", 2).await;
    let status = left.try_wait().unwrap();
    let _ = left.kill();
    assert!(status.is_some(), "what the last mehd left still runs");
    place.until_in_a_turn(login).await;
    let has_failed = |event: &Event| {
        let EventKind::TurnFinished { end, .. } = &event.kind else {
            return false;
        };
        matches!(end, TurnEnd::Failed { .. })
    };
    let events = place.events(login).await;
    assert!(!events.iter().any(has_failed), "{events:?}");
}
