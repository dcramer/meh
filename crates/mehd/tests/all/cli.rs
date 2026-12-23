use crate::{
    asks::{Asks, change},
    place::{Place, Said, once_its_up},
};
use meh_link::{
    api::settings::Change,
    client::{Client, Paired},
    keys::DeviceKey,
    pairing::DeviceKind,
    problem::Reason,
    release::Version,
};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, path::PathBuf};

#[test]
fn meh_alone_never_starts_or_makes_anything() {
    let place = Place::new();
    let said = place.done("meh");
    assert!(said.out.contains("isn't set up yet"), "{}", said.out);
    assert!(said.out.contains("meh setup gateway"), "{}", said.out);
    assert!(!place.folder.join("home/.meh").exists());
    for line in ["meh status", "meh device"] {
        let said = place.run(line);
        assert_eq!((said.code, said.out.as_str()), (8, ""), "{line}");
        assert_eq!(
            said.problem,
            "error: this device isn't set up\n  Try: meh setup gateway, or meh setup join <address>\n"
        );
    }
    assert_eq!(place.done("meh --json").json()["set_up"], false);
    assert!(!place.folder.join("home/.meh").exists());
}

#[test]
fn both_programs_say_their_version_and_what_they_are_for() {
    let place = Place::new();
    let version = meh_link::release::VERSION;
    assert_eq!(place.done("meh --version").out, format!("meh {version}\n"));
    assert_eq!(
        place.done("mehd --version").out,
        format!("mehd {version}\n")
    );
    assert!(
        place
            .done("mehd --help")
            .out
            .contains("Everything you type is meh")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_joins_as_a_device_of_its_own() {
    let place = Place::with_a_gateway().await;
    let (folder, said) = place.join_as_script("deploy-bot");
    assert_eq!(said.json()["gateway"], "atlas");
    let mode = |path: PathBuf| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(folder.clone()), 0o700);
    assert_eq!(mode(folder.join("device.key")), 0o600);

    let app = std::fs::read(folder.join("app.json")).unwrap();
    let app: Value = serde_json::from_slice(&app).unwrap();
    let paired: Paired = serde_json::from_value(app["paired"].clone()).unwrap();
    let device = paired.device;
    let key = DeviceKey::load_or_create(&folder.join("device.key")).unwrap();
    let client = Client::new(paired, key).unwrap();
    let index = once_its_up(&client).await;
    assert_eq!(index.state.devices[&device].kind, DeviceKind::Script);
    assert_eq!(index.state.devices[&device].name, "deploy-bot");

    let home = folder.display().to_string();
    let as_script = [("MEH_APP_HOME", home.as_str())];
    let said = place.run_with("meh device --json", &as_script);
    assert_eq!(said.json()[0]["name"], "atlas", "{}", said.problem);
    let tag = Asks::Set(Change::DeviceTag {
        device: *index.workers.keys().next().unwrap(),
        tag: "big".into(),
        on: true,
    });
    change(&client, [tag]).await;
    let audited = place.done("meh audit").out;
    assert!(
        audited.contains("\tdeploy-bot\ttagged atlas with big"),
        "{audited}"
    );

    let (_, again) = place.join_as_script("deploy-bot");
    assert_eq!(again.code, 3, "{}", again.problem);
    let said = place.run("meh setup join atlas --script other");
    assert_eq!(said.code, 2);
    assert!(
        said.problem.contains("a script needs a code"),
        "{}",
        said.problem
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_again_brings_a_device_back_unless_it_was_removed() {
    let place = Place::with_a_gateway().await;
    let home = place.folder.join("worker");
    let shown = home.display().to_string();
    let on_worker = [("MEH_HOME", shown.as_str())];
    let device = || {
        let settings = std::fs::read(home.join("meh.json")).unwrap();
        let settings: Value = serde_json::from_slice(&settings).unwrap();
        settings["device"].as_str().unwrap().to_owned()
    };
    let join = |more: &str| {
        let code = place.done("meh setup code --json").json();
        let link = code["link"].as_str().unwrap();
        let said = place.run_with(&format!("meh setup join '{link}'{more}"), &on_worker);
        assert_eq!(said.code, 0, "{}", said.problem);
        said.out
    };
    let is_linked = async || {
        let asks = async || place.run_with("meh status", &on_worker);
        meh_testing::until(asks, |said| said.code == 0).await;
    };
    let pid = || std::fs::read_to_string(home.join("run/mehd.pid")).unwrap();

    let code = place.done("meh setup code --json").json();
    let line = format!("meh setup join '{}'", code["link"].as_str().unwrap());
    let in_a_terminal = [on_worker[0], ("TERM", "xterm-256color")];
    let said = place.type_in_a_terminal(&line, &in_a_terminal, "");
    for step in [
        " Joining your gateway\x1b[K\r\x1b[K",
        "\x1b[32m✓\x1b[0m Joined atlas as ",
    ] {
        assert!(said.contains(step), "{said:?}");
    }
    is_linked().await;
    let (first, running) = (device(), pid());
    let said = join("");
    assert!(said.contains("still belongs to atlas"), "{said}");
    assert!(!said.contains(['\x1b', '✓']), "no terminal: {said:?}");
    assert_eq!(pid(), running, "one that's connected isn't interrupted");

    for more in ["", " --leave"] {
        assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
        join(more);
        is_linked().await;
        assert_eq!(device(), first, "it's still the same device");
    }

    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
    let file = home.join("meh.json");
    let settings = std::fs::read_to_string(&file).unwrap();
    let here = format!("127.0.0.1:{}", place.port.number);
    assert!(settings.contains(&here), "{settings}");
    let nowhere = crate::Port::reserve();
    let elsewhere = format!("127.0.0.1:{}", nowhere.number);
    std::fs::write(&file, settings.replace(&here, &elsewhere)).unwrap();
    join("");
    is_linked().await;
    assert_eq!(device(), first, "it only has a new address");
    let settings = std::fs::read_to_string(&file).unwrap();
    assert!(settings.contains(&here), "it remembers: {settings}");

    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
    let name = place.run_with("meh setup join", &on_worker);
    assert_ne!(name.code, 0, "it still has to know where");
    let settings = std::fs::read_to_string(home.join("meh.json")).unwrap();
    let settings: Value = serde_json::from_str(&settings).unwrap();
    let name = settings["name"].as_str().unwrap();
    place.done(&format!("meh device remove '{name}' --yes"));
    join(" --leave");
    is_linked().await;
    assert_ne!(device(), first, "a removed one is let in as a new one");
    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_a_worker_only_its_gateway_or_a_client_looks_after_your_devices() {
    let place = Place::with_a_gateway().await;
    let home = place.folder.join("worker").display().to_string();
    let on_worker = [("MEH_HOME", home.as_str())];
    let run = |line: &str| place.run_with(line, &on_worker);
    let link = || {
        let code = place.done("meh setup code --json").json();
        code["link"].as_str().unwrap().to_owned()
    };
    let joined = run(&format!("meh setup join '{}'", link()));
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let asks = async || run("meh status");
    meh_testing::until(asks, |said| said.code == 0).await;

    for line in ["meh device", "meh audit", "meh update --all"] {
        let refused = run(line);
        assert_eq!(refused.code, 3, "{line}: {}", refused.out);
        assert_eq!(
            refused.problem,
            "error: this device only runs threads, so it can't look after your devices\n  \
             Try: the same command on atlas, your gateway\n"
        );
    }
    let said = run("meh");
    assert_eq!(said.code, 0, "{}", said.problem);
    assert!(said.out.contains("connected to atlas"), "{}", said.out);
    let status = run("meh --json").json();
    assert!(status["others"].is_null());
    assert_eq!(status["channel"], "dev");
    let update = run("meh update --check");
    assert_eq!(update.code, 0, "{}", update.problem);

    let said = run(&format!("meh setup join '{}' --script here", link()));
    assert_eq!(said.code, 0, "{}", said.problem);
    assert!(said.out.contains("meh uses it here"), "{}", said.out);
    assert_eq!(run("meh --json").json()["others"], json!([]));
    let all = run("meh device --json").json();
    let this = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|it| it["this"] == true);
    assert_eq!(this.count(), 1, "it knows which device it's on: {all}");
    assert_eq!(run("meh stop").code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_script_is_refused_until_its_resumed() {
    let place = Place::with_a_gateway().await;
    let (robot, joined) = place.join_as_script("robot");
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let robot = robot.display().to_string();
    let as_robot = [("MEH_APP_HOME", robot.as_str())];
    let asks = || place.run_with("meh device", &as_robot);
    assert_eq!(asks().code, 0);

    let early = place.done("meh device resume robot").out;
    assert!(early.contains("robot isn't suspended"), "{early}");
    for _ in 0..2 {
        let said = place.done("meh device suspend robot").out;
        assert!(said.contains("robot is suspended"), "{said}");
    }
    let refused = asks();
    assert_eq!(refused.code, 3, "{}", refused.problem);
    assert!(refused.problem.contains("suspended"), "{}", refused.problem);
    let gateway = place.run("meh device suspend atlas");
    assert_eq!(gateway.code, 3, "{}", gateway.problem);
    place.done("meh device resume robot");
    assert_eq!(asks().code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn at_the_gateway_you_can_cut_off_a_client_thats_called_the_same() {
    let place = Place::with_a_gateway().await;
    let (robot, joined) = place.join_as_script("atlas");
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let robot = robot.display().to_string();
    let as_robot = [("MEH_APP_HOME", robot.as_str())];
    let asks = || place.run_with("meh device", &as_robot).code;
    assert_eq!(asks(), 0);
    place.done("meh device suspend atlas");
    assert_eq!(asks(), 3);
    place.done("meh device resume atlas");
    assert_eq!(asks(), 0);
    let said = place.done("meh device remove atlas --yes").out;
    assert!(said.contains("meh setup code"), "{said}");
    assert_eq!(asks(), 3);
    let gateway = place.run("meh device remove atlas --yes");
    assert!(gateway.problem.contains("your gateway"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_can_be_let_in_without_interrupting_a_gateway() {
    let place = Place::with_a_gateway().await;
    let running = || std::fs::read_to_string(place.folder.join("home/.meh/run/mehd.pid")).unwrap();
    let before = running();
    let said = place.done("meh setup gateway --code K7Q4M2");
    assert!(said.out.contains("#K7Q4M2"), "{}", said.out);
    assert_eq!(running(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_couldnt_join_another_one_is_still_itself() {
    let mut place = Place::with_a_gateway().await;
    let identity = || {
        let home = place.folder.join("home/.meh");
        let settings = std::fs::read(home.join("meh.json")).unwrap();
        let settings: Value = serde_json::from_slice(&settings).unwrap();
        let key = std::fs::read(home.join("device.key")).unwrap();
        (settings["device"].clone(), key)
    };
    let before = identity();
    place.done("meh setup reset --yes");
    let nowhere = crate::Port::reserve();
    let line = format!("meh setup join 127.0.0.1:{} --code K7Q4M2", nowhere.number);
    assert_eq!(place.run(&line).code, 4);
    assert_eq!(identity(), before);
    let said = place.done("meh setup gateway --listen 127.0.0.1");
    assert!(said.out.contains("is a gateway now"), "{}", said.out);
    place.done("meh stop");
    place.running = None;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_gateway_takes_another_port_if_its_own_is_gone_by_then() {
    let mut place = Place::with_a_gateway().await;
    place.done("meh stop");
    place.running = None;
    let _another_program = std::net::TcpListener::bind(("127.0.0.1", place.port.number)).unwrap();
    let said = place.done("meh setup gateway --code K7Q4M2");
    let taken = format!("127.0.0.1:{}", place.port.number);
    assert!(said.out.contains("#K7Q4M2"), "{}", said.out);
    assert!(!said.out.contains(&taken), "{}", said.out);
    place.done("meh stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_doctor_leaves_no_program_it_asked() {
    let mut place = Place::with_a_gateway().await;
    place.done("meh stop");
    place.running = None;
    let its_pid = place.folder.join("its-pid");
    let hangs = format!(
        "#!/bin/sh\necho $$ > {0}.new\nmv {0}.new {0}\nexec sleep 600\n",
        its_pid.display()
    );
    let git = place.folder.join("bin/git");
    let _ = std::fs::remove_file(&git);
    std::fs::write(&git, hangs).unwrap();
    std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut doctor = place.command("meh doctor", &[]).spawn().unwrap();
    let asked = async || std::fs::read_to_string(&its_pid).ok();
    let its_pid = meh_testing::until(asked, Option::is_some).await.unwrap();
    let kill = |args: [&str; 2]| std::process::Command::new("kill").args(args).status();
    kill(["-INT", &doctor.id().to_string()]).unwrap();
    let ended = meh_testing::until(async || doctor.try_wait().unwrap(), Option::is_some).await;
    assert_eq!(ended.unwrap().code(), Some(130));
    let is_there = async || kill(["-0", its_pid.trim()]).unwrap().success();
    meh_testing::until(is_there, |is_there| !is_there).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_others_know_keeps_its_port() {
    let mut place = Place::with_a_gateway().await;
    assert_eq!(place.join_as_script("robot").1.code, 0);
    place.done("meh stop");
    place.running = None;
    let another_program = std::net::TcpListener::bind(("127.0.0.1", place.port.number)).unwrap();
    let said = place.run("meh setup gateway --code K7Q4M2 --json");
    assert_eq!(said.code, 4);
    let Some(Reason::DidntStart { why: Some(why) }) = said.reason() else {
        panic!("{}", said.problem);
    };
    let taken = format!("another program already uses port {}", place.port.number);
    assert_eq!(why, taken);

    drop(another_program);
    place.done("meh start");
    assert!(!place.folder.join("home/.meh/run/failure").exists());
    place.done("meh stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_says_which_gateway_it_has_and_if_that_answers() {
    let mut place = Place::with_a_gateway().await;
    let home = place.folder.join("worker").display().to_string();
    let on_worker = [("MEH_HOME", home.as_str())];
    let link = place.done("meh setup code --json").json()["link"].clone();
    let join = format!("meh setup join '{}' --json", link.as_str().unwrap());
    let joined = place.run_with(&join, &on_worker);
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let name = joined.json()["name"].as_str().unwrap().to_owned();

    let has = |answers| {
        let gateway = "atlas".to_owned();
        Some(Reason::HasAnotherGateway { gateway, answers })
    };
    let become_one = "meh setup gateway --code K7Q4M2 --json";
    let refused = place.run_with(become_one, &on_worker);
    assert_eq!((refused.code, refused.reason()), (1, has(true)));

    let looks = format!("meh doctor '{name}' --json");
    let has_a_report = |said: &Said| !said.out.is_empty();
    let looked = place.until(&looks, has_a_report).await;
    let report = looked.json()["report"].as_str().unwrap().to_owned();
    let is_bad = report.lines().any(|line| line.starts_with("BAD "));
    assert_eq!(looked.code, i32::from(is_bad), "{report}");

    place.stop();
    let refused = place.run_with(become_one, &on_worker);
    assert_eq!((refused.code, refused.reason()), (1, has(false)));
    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
}

#[test]
fn mehd_takes_only_flags() {
    let place = Place::new();
    for line in ["mehd code", "mehd reset", "mehd device list"] {
        let said = place.run(line);
        assert_eq!(
            (said.code, said.problem.as_str()),
            (
                2,
                "meh: mehd takes no commands. Everything you type is meh\n  Try: meh --help\n"
            ),
            "{line}"
        );
    }
    let said = place.run("mehd --join");
    assert_eq!(said.code, 2);
    assert!(said.problem.contains("--join"), "{}", said.problem);
    assert!(!place.folder.join("home/.meh").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_exit_code_means_one_thing() {
    let mut place = Place::with_a_gateway().await;
    let refused = place.run("meh device remove atlas --yes");
    let failed = place.run("meh doctor nobody");
    let wrong = place.run("meh device remove");
    place.stop();
    let away = place.run("meh device");
    let as_json = place.run("meh device --json");
    let nobody = place.run_with("meh device", &[("MEH_APP_HOME", "/nowhere")]);

    assert!(
        nobody.problem.contains("nothing has joined"),
        "{}",
        nobody.problem
    );
    assert_eq!(failed.code, 1, "{}", failed.problem);
    assert_eq!(wrong.code, 2, "{}", wrong.problem);
    assert_eq!(refused.code, 3, "{}", refused.problem);
    assert_eq!(away.code, 4, "{}", away.problem);
    for said in [&failed, &refused, &away] {
        assert!(said.problem.starts_with("error: "), "{}", said.problem);
        assert!(said.problem.contains("\n  Try: "), "{}", said.problem);
    }
    let problem: Value = serde_json::from_str(&as_json.problem).unwrap();
    assert_eq!(problem["error"]["exit"], "unreachable");
    assert_eq!((as_json.code, as_json.out.as_str()), (4, ""));
}

#[tokio::test(flavor = "multi_thread")]
async fn meh_alone_says_what_it_knows_although_something_is_off() {
    let mut place = Place::with_a_gateway().await;
    let home = place.folder.join("worker").display().to_string();
    let on_worker = [("MEH_HOME", home.as_str()), ("MEH_PRETEND", "gpu-01")];
    let link = place.done("meh setup code --json").json()["link"].clone();
    let join = format!("meh setup join '{}' --json", link.as_str().unwrap());
    let joined = place.run_with(&join, &on_worker);
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let on_the_worker = async || place.run_with("meh", &on_worker);
    let said = meh_testing::until(on_the_worker, |said| said.code == 0).await;
    assert!(said.out.contains("gpu-01, connected to atlas."), "{said:?}");
    let all_is_well = place.done("meh");
    assert!(!all_is_well.out.contains("gpu-01"), "{all_is_well:?}");

    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
    let stopped = place.run_with("meh", &on_worker);
    assert_eq!(stopped.code, 4);
    assert!(
        stopped.out.contains(" on gpu-01, which belongs to atlas."),
        "{stopped:?}"
    );
    assert_eq!(
        stopped.problem,
        "error: mehd isn't running on this device\n  Until it runs, threads here stand still.\n  \
         Try: meh start, or meh doctor to find out why\n"
    );
    let is_away = |said: &Said| said.out.contains("\ngpu-01 has been offline since ");
    for line in ["meh", "meh status"] {
        let said = place.until(line, is_away).await;
        assert!(said.out.ends_with("  meh doctor gpu-01\n"), "{said:?}");
        assert_eq!(said.code, 0, "it's fine itself: {said:?}");
    }
    let others = place.done("meh --json").json()["others"].clone();
    assert_eq!(others[0]["name"], "gpu-01", "{others}");
    let suspended = place.done("meh device suspend gpu-01 --json").json();
    assert_eq!(suspended["suspended"], true);
    assert_eq!(place.done("meh --json").json()["others"], json!([]));
    place.done("meh device resume gpu-01");

    place.stop();
    assert_eq!(place.run_with("meh start", &on_worker).code, 0);
    let alone = place.run_with("meh", &on_worker);
    assert_eq!(alone.code, 4);
    assert!(
        alone.out.contains("gpu-01, not connected to atlas."),
        "{alone:?}"
    );
    assert!(alone.problem.contains("Check that it's on"), "{alone:?}");
    let gateway = place.run("meh --json");
    assert_eq!(gateway.code, 4);
    assert_eq!(gateway.json()["name"], "atlas");
    assert!(gateway.json()["release"].is_null());
    let why = &gateway.problem;
    assert!(why.contains("your apps and other devices can't"), "{why}");
    assert_eq!(place.run_with("meh stop", &on_worker).code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_thats_cut_off_says_so_and_how_to_come_back() {
    let place = Place::with_a_gateway().await;
    let home = place.folder.join("worker").display().to_string();
    let on_worker = [("MEH_HOME", home.as_str()), ("MEH_PRETEND", "gpu-01")];
    let run = |line: &str| place.run_with(line, &on_worker);
    let link = place.done("meh setup code --json").json()["link"].clone();
    let joined = run(&format!("meh setup join '{}'", link.as_str().unwrap()));
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let until = |code: i32| meh_testing::until(async || run("meh"), move |said| said.code == code);
    until(0).await;

    place.done("meh device suspend gpu-01");
    let suspended = until(3).await;
    assert_eq!(
        suspended.problem,
        "error: atlas says this device is suspended. Resume it on another one of yours\n"
    );
    let doctor = run("meh doctor").out;
    assert!(
        doctor.contains("✗ atlas says this device is suspended"),
        "{doctor}"
    );

    place.done("meh device remove gpu-01 --yes");
    assert_eq!(run("meh restart").code, 0);
    let is_removed = |said: &Said| said.problem.contains("was removed");
    let removed = meh_testing::until(async || run("meh"), is_removed).await;
    assert_eq!(removed.code, 3);
    let back = "  Try: meh setup reset, and then meh setup join <address>\n";
    assert!(removed.problem.ends_with(back), "{removed:?}");
    let doctor = run("meh doctor").out;
    assert!(
        doctor.contains("or was removed. Run: meh setup reset"),
        "{doctor}"
    );
    assert_eq!(run("meh stop").code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_person_at_a_terminal_is_asked() {
    let place = Place::with_a_gateway().await;
    let (robot, joined) = place.join_as_script("robot");
    assert_eq!(joined.code, 0, "{}", joined.problem);
    let robot = robot.display().to_string();
    let as_robot = [("MEH_APP_HOME", robot.as_str())];
    let is_let_in = || place.run_with("meh device", &as_robot).code == 0;

    let said = place.run("meh device remove robot");
    assert_eq!(said.code, 2);
    assert!(said.problem.contains("--yes"), "{}", said.problem);
    let said = place.type_in_a_terminal("meh device remove robot", &[], "n\n");
    assert!(
        said.contains("Remove robot? It's cut off right away. Continue? [y/N]"),
        "{said}"
    );
    assert!(said.contains("Nothing changed."), "{said}");
    assert!(is_let_in());
    let said = place.type_in_a_terminal("meh device", &[], "");
    assert!(said.contains("atlas  online  0 running"), "{said}");
    let said = place.done("meh device").out;
    assert!(said.contains("atlas\tonline\t0 running"), "{said}");
    let said = place.type_in_a_terminal("meh device remove robot", &[], "y\n");
    assert!(said.contains("Removed robot."), "{said}");
    assert!(!is_let_in());
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_mehd_you_built_takes_the_next_one_once_it_can_be_put_in_place() {
    let mut place = Place::with_a_gateway().await;
    place.stop();
    let newer = place.has_a_newer_mehd_built();
    let mehd = place.folder.join("bin/mehd");
    let starts = place.folder.join("bin/leaves-one");
    let script = format!("#!/bin/sh\ntrue &\nexec '{}'\n", mehd.display());
    std::fs::write(&starts, script).unwrap();
    std::fs::set_permissions(&starts, std::fs::Permissions::from_mode(0o755)).unwrap();
    let running = place.command("leaves-one", &[]).spawn().unwrap();
    let pid = running.id();
    place.running = Some(running);
    let is_up = |said: &Said| said.out.contains("Listening");
    place.until("meh status", is_up).await;

    let none = place.run("meh update --from bin");
    assert_eq!(none.code, 2);
    assert!(
        none.problem.contains("needs a folder with a release.txt"),
        "{}",
        none.problem
    );

    let updates = place.folder.join("home/.meh/updates");
    let in_its_way = updates.join("previous");
    std::fs::create_dir_all(&in_its_way).unwrap();
    let own = std::fs::read(&mehd).unwrap();
    place.run("meh update --from built");
    let why = "Update failed: the old one couldn't be replaced: ";
    let failed = |said: &Said| said.out.contains(why);
    let said = place.until("meh update --check", failed).await;
    let is_a_release = Version::own().is_release();
    let tries_again = said.out.contains("again within a day");
    assert_eq!(tries_again, is_a_release, "{}", said.out);
    let still = std::fs::read_to_string(place.folder.join("home/.meh/run/mehd.pid"));
    assert_eq!(still.unwrap().trim(), pid.to_string(), "it never stopped");
    assert!(std::fs::read(&mehd).unwrap() == own);
    assert!(!mehd.with_extension("new").exists());
    assert!(!updates.join("trial.json").exists());

    std::fs::remove_dir(in_its_way).unwrap();
    place
        .until("meh update --from built", Said::is_updated)
        .await;
    assert!(std::fs::read(&mehd).unwrap() == newer);
    let nobody_waited_for = crate::runner_updates::zombie_children_of(pid);
    assert_eq!(nobody_waited_for, Vec::<String>::new());
}
