use crate::place::Place;
use serde_json::json;
use std::{
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    time::{Duration, Instant},
};

const ANSWERS: &str = "[ \"$*\" != '--user show-environment' ] || exit 0";
const WITHOUT_A_MANAGER: &str = "✗ neither systemd nor launchd runs for this user, so it won't start by itself. After each restart, run: meh start";
const NO_ANSWER: &str =
    "✗ systemd doesn't answer, so meh can't tell if it starts by itself. Try again: meh doctor";

fn pretend(place: &Place, name: &str, does: &str) {
    let path = place.folder.join("bin").join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{does}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn unit(place: &Place) -> PathBuf {
    place.folder.join("home/.config/systemd/user/mehd.service")
}

fn set_up() -> Place {
    let place = Place::new();
    let settings = json!({
        "device": "01K0000000000000000000000A",
        "name": "atlas",
        "role": {"role": "gateway", "listen": ["127.0.0.1"], "port": place.port.number},
    });
    std::fs::create_dir_all(place.folder.join("home/.meh")).unwrap();
    std::fs::write(
        place.folder.join("home/.meh/meh.json"),
        settings.to_string(),
    )
    .unwrap();
    std::fs::create_dir_all(unit(&place).parent().unwrap()).unwrap();
    std::fs::write(unit(&place), "[Service]\n").unwrap();
    place
}

#[track_caller]
fn doctor_says(place: &Place, wanted: &str) {
    let said = place.run("meh doctor").out;
    assert!(said.contains(&format!("{wanted}\n")), "{said}");
}

#[test]
fn doctor_asks_systemd_if_mehd_starts_by_itself() {
    let place = set_up();
    let is_enabled = |says: &str| {
        let asked = "[ \"$*\" = '--user is-enabled mehd.service' ] || exit 1";
        pretend(
            &place,
            "systemctl",
            &format!("{ANSWERS}\n{asked}\necho {says}"),
        );
    };
    let user = std::process::Command::new("id").arg("-un").output();
    let user = String::from_utf8(user.unwrap().stdout).unwrap();
    let user = user.trim();
    let lingers = |says: &str| {
        let asked = format!("[ \"$*\" = 'show-user {user} --property=Linger' ] || exit 1");
        pretend(&place, "loginctl", &format!("{asked}\necho Linger={says}"));
    };

    is_enabled("enabled");
    lingers("yes");
    doctor_says(&place, "✓ it starts by itself");

    lingers("no");
    doctor_says(
        &place,
        "✗ it stops when you log out. To keep it running, run: sudo loginctl enable-linger $USER",
    );

    let to_enable = "systemctl --user enable mehd.service";
    let to_unmask = "systemctl --user unmask mehd.service && meh start";
    for (state, command) in [
        ("disabled", to_enable),
        ("linked", to_enable),
        ("masked", to_unmask),
    ] {
        is_enabled(state);
        let off = "✗ its service is turned off, so it won't start by itself. Run:";
        doctor_says(&place, &format!("{off} {command}"));
    }

    is_enabled("''");
    doctor_says(&place, NO_ANSWER);

    let not_set_up = "✗ meh has no service here, so unless you made your own, it won't start by itself. Run: meh start";
    for state in ["not-found", "static"] {
        is_enabled(state);
        doctor_says(&place, not_set_up);
    }
    std::fs::remove_file(unit(&place)).unwrap();
    is_enabled("''");
    doctor_says(&place, not_set_up);
}

#[test]
fn doctor_finds_systemd_where_no_login_says_where_it_is() {
    let place = set_up();
    let id = std::process::Command::new("id").arg("-u").output().unwrap();
    let id = String::from_utf8(id.stdout).unwrap();
    let own = format!("/run/user/{}", id.trim());
    let is_there = std::path::Path::new(&own).is_dir();
    pretend(
        &place,
        "systemctl",
        &format!(
            "[ \"$XDG_RUNTIME_DIR$DBUS_SESSION_BUS_ADDRESS\" = {own} ] || exit 1\necho enabled"
        ),
    );
    pretend(&place, "loginctl", "echo Linger=yes");
    let wanted = if is_there {
        "✓ it starts by itself"
    } else {
        WITHOUT_A_MANAGER
    };
    doctor_says(&place, wanted);

    let from_somebody_elses_login = [
        ("XDG_RUNTIME_DIR", "/run/user/somebody"),
        (
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/run/user/somebody/bus",
        ),
    ];
    let said = place.run_with("meh doctor", &from_somebody_elses_login).out;
    assert!(said.contains(wanted), "{said}");
}

#[test]
fn doctor_says_what_to_do_without_systemd() {
    let place = set_up();
    doctor_says(&place, WITHOUT_A_MANAGER);
}

#[test]
fn doctor_doesnt_wait_for_a_systemd_that_hangs() {
    let place = set_up();
    pretend(&place, "systemctl", "exec sleep 20");
    let asked = Instant::now();
    doctor_says(&place, NO_ANSWER);
    assert!(asked.elapsed() < Duration::from_secs(15));
}

#[test]
fn doctor_doesnt_say_to_start_a_device_that_isnt_set_up() {
    let said = Place::new().run("meh doctor").out;
    assert!(said.contains("✗ this device isn't set up"), "{said}");
    assert!(!said.contains("start by itself"), "{said}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_service_keeps_the_variables_it_was_given_and_takes_none_from_a_shell() {
    let place = Place::with_a_gateway().await;
    pretend(&place, "systemctl", "exit 0");
    let given = unit(&place).with_file_name("mehd.service.d/override.conf");
    let says = "[Service]\nEnvironment=MEH_LOG=debug\n";
    std::fs::create_dir_all(given.parent().unwrap()).unwrap();
    std::fs::write(&given, says).unwrap();
    let shell = [("MEH_LOG", "trace"), ("MEH_RELEASES", "https://mirror")];
    let restarted = place.run_with("meh restart", &shell);
    assert_eq!(restarted.code, 0, "{}", restarted.problem);
    assert_eq!(std::fs::read_to_string(given).unwrap(), says);
    let unit = std::fs::read_to_string(unit(&place)).unwrap();
    assert!(unit.contains("MEH_HOME="), "{unit}");
    assert!(
        !unit.contains("MEH_LOG") && !unit.contains("MEH_RELEASES"),
        "{unit}"
    );
}
