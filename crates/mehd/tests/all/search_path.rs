use crate::{
    asks::{Asks, change},
    place::{Place, Said, until_heard},
};
use meh_link::api::{
    Index,
    extensions::{Check, ExtensionThere},
};
use meh_proto::extension::{Package, SERVERS, Works};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, process::Command};

fn found_by_the_last_agent(place: &Place, program: &str) -> bool {
    let heard = std::fs::read_to_string(place.folder.join("home/heard")).unwrap();
    let mut starts = heard.lines().filter_map(|line| {
        let asked: Value = serde_json::from_str(line).ok()?;
        let path = asked["params"]["env"]["PATH"].as_str()?;
        (asked["method"] == "start").then(|| path.to_owned())
    });
    let path = starts.next_back().unwrap();
    std::env::split_paths(&path).any(|folder| folder.join(program).is_file())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_added_to_path_while_mehd_runs_is_found_by_the_next_agent() {
    for (shell, file) in [
        ("/bin/zsh", ".zshrc"),
        ("/bin/bash", ".bashrc"),
        ("/usr/bin/fish", ".config/fish/config.fish"),
    ] {
        if !std::path::Path::new(shell).exists() {
            continue;
        }
        let mut place = Place::with_a_gateway().await.with_a_project().await;
        place.stop();
        let bare = [("SHELL", shell), ("PATH", "/usr/bin:/bin")];
        let file = place.folder.join("home").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "").unwrap();
        place.start_with(&bare);
        let is_up = |said: &Said| said.out.contains("Listening");
        place.until("meh status", is_up).await;

        place.start_a_thread("Look before", "Before").await;
        until_heard(&place, "Look before", 1).await;
        assert!(!found_by_the_last_agent(&place, "just-installed"));

        let folder = place.folder.join("new/bin");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("just-installed"), "").unwrap();
        let line = format!("export TOKEN=hush PATH=\"{}:$PATH\"\n", folder.display());
        std::fs::write(&file, line).unwrap();
        place.start_a_thread("Look after", "After").await;
        until_heard(&place, "Look after", 1).await;
        assert!(found_by_the_last_agent(&place, "just-installed"), "{shell}");

        let name = shell.rsplit('/').next().unwrap();
        let said = place.run("meh doctor").out;
        let fine = format!("✓ agents get the PATH of a new {name}");
        assert!(said.contains(&fine), "{said}");
        for written in ["home/heard", "mehd.log"] {
            let text = std::fs::read_to_string(place.folder.join(written)).unwrap();
            assert!(!text.contains("hush"), "{written}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_that_cant_answer_is_a_problem_until_it_can() {
    let mut place = Place::with_a_gateway().await.with_a_project().await;
    place.stop();
    let profile = place.folder.join("home/.profile");
    std::fs::write(&profile, "exit\n").unwrap();
    place.start_with(&[("PATH", "/usr/bin:/bin")]);
    let why = "sh ended before it said its PATH. Agents may miss programs";
    let shows = |said: &Said| said.out.contains(why);
    let said = place.until("meh device --json", shows).await;
    assert_eq!(said.json()[0]["problems"], json!([why]));
    let said = place.run("meh doctor").out;
    let only = format!("✗ {why}. They only get /usr/bin:/bin\n");
    assert!(said.contains(&only), "{said}");

    change(place.person(), [Asks::Extension(needs_a_wheel())]).await;
    let couldnt_say = |index: &Index| {
        let there = toy_in(index);
        there.works == Works::Unknown
            && matches!(there.check, Check::Failed { why: its } if its == why)
    };
    place.until_index(couldnt_say).await;

    let folder = place.folder.join("new");
    std::fs::create_dir(&folder).unwrap();
    let wheel = folder.join("wheel");
    std::fs::write(&wheel, "#!/bin/sh\necho wheel 2.1\n").unwrap();
    std::fs::set_permissions(&wheel, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(&profile, format!("PATH=\"{}:$PATH\"\n", folder.display())).unwrap();
    place.start_a_thread("Look again", "Again").await;
    let is_fine = |said: &Said| said.json()[0]["problems"] == json!([]);
    place.until("meh device --json", is_fine).await;
    let works = |index: &Index| toy_in(index).works == Works::READY;
    place.until_index(works).await;
}

fn toy_in(index: &Index) -> ExtensionThere {
    let mut all = index.workers.values();
    let its = all.find_map(|its| its.extensions.checked.as_ref()?.get("own:toy").cloned());
    its.unwrap_or_default()
}

fn needs_a_wheel() -> Package {
    let its = json!({"command": "node", "args": ["${PLUGIN_ROOT}/toy.mjs"]});
    let servers = json!({"mcpServers": {"toy": its}}).to_string();
    let wheel = json!({"program": "wheel", "version": "2.0", "from": "https://example.com/wheel"});
    let ours = json!({"api": 11, "name": "Toy", "server": {"requires": [wheel]}});
    let manifest =
        json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": ours}});
    Package {
        files: [
            (SERVERS.to_owned(), servers.into()),
            ("toy.mjs".to_owned(), "".into()),
        ]
        .into(),
        ..Package::new(manifest.to_string(), "")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn git_finds_what_a_new_worktree_needs() {
    let mut place = Place::with_a_gateway().await.with_a_project().await;
    place.stop();
    let home = place.folder.join("home");
    let settings = "[filter \"big\"]\n\tclean = cat\n\tsmudge = my-lfs\n\trequired = true\n";
    std::fs::write(home.join(".gitconfig"), settings).unwrap();
    let commit = "echo '*.big filter=big' > .gitattributes && echo big > a.big && git add . && \
                  git -c user.name=T -c user.email=t@example.com commit -q -m two";
    let committed = Command::new("sh")
        .args(["-c", commit])
        .current_dir(home.join("api"))
        .env("HOME", &home)
        .status();
    assert!(committed.unwrap().success());
    place.start_with(&[("PATH", "/usr/bin:/bin")]);
    let is_up = |said: &Said| said.out.contains("Listening");
    place.until("meh status", is_up).await;

    let folder = place.folder.join("new/bin");
    std::fs::create_dir_all(&folder).unwrap();
    let program = folder.join("my-lfs");
    std::fs::write(&program, "#!/bin/sh\ncat\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let line = format!("PATH=\"{}:$PATH\"\n", folder.display());
    std::fs::write(home.join(".profile"), line).unwrap();
    let look = place.start_a_thread("Look at it", "Look").await;
    place.until_in_a_turn(look).await;
    let mut made = std::fs::read_dir(home.join(".meh/worktrees/api")).unwrap();
    let its = made.next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_to_string(its.join("a.big")).unwrap(), "big\n");
}

#[cfg(target_os = "linux")]
async fn until_gone(pid: &str) {
    let process = std::path::Path::new("/proc").join(pid.trim());
    let is_there = async || process.exists();
    meh_testing::until(is_there, |is_there| !is_there).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_program_that_hides_from_others_is_stopped_with_its_shell() {
    let place = Place::new();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let has_an_agent = std::env::split_paths(&path).any(|it| it.join("ssh-agent").is_file());
    let hides = if has_an_agent {
        "eval \"$(ssh-agent -s)\"\necho $SSH_AGENT_PID > ~/left\n"
    } else {
        "setsid -f env -i sh -c 'echo $$ > left; exec sleep 600'\nsleep 1\n"
    };
    std::fs::write(place.folder.join("home/.profile"), hides).unwrap();
    assert_eq!(place.done("mehd path").json()["problem"], Value::Null);
    let left = std::fs::read_to_string(place.folder.join("home/left")).unwrap();
    until_gone(&left).await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn what_a_shell_left_is_stopped_although_nobody_waits_for_its_answer_anymore() {
    let place = Place::new();
    let leaves = "sleep 600 &\necho $! > ~/left\n";
    std::fs::write(place.folder.join("home/.profile"), leaves).unwrap();
    let mut asking = place.command("mehd path", &[]);
    let mut asking = asking.stdout(std::process::Stdio::piped()).spawn().unwrap();
    drop(asking.stdout.take());
    asking.wait().unwrap();
    let left = std::fs::read_to_string(place.folder.join("home/left")).unwrap();
    until_gone(&left).await;
}

#[cfg(target_os = "linux")]
#[test]
fn a_service_from_before_forgets_the_path_its_file_has() {
    let place = Place::new();
    let systemctl = place.folder.join("bin/systemctl");
    let says = "#!/bin/sh\necho 'PATH=/from-systemd:/usr/bin:/bin'\n";
    std::fs::write(systemctl, says).unwrap();
    let old = format!("{}/bin:/stale:/usr/bin:/bin", place.folder.display());
    let path = || {
        let said = place.run_with("mehd path", &[("PATH", &old)]);
        said.json()["path"].as_str().unwrap().to_owned()
    };
    assert!(
        path().contains("/stale"),
        "one started by hand keeps its own"
    );
    let file = place.folder.join("home/.config/systemd/user/mehd.service");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let unit = format!("[Service]\nEnvironment=\"PATH={old}\"\nRestart=always\n");
    std::fs::write(file, unit).unwrap();
    let now = path();
    assert!(!now.contains("/stale"), "{now}");
    assert!(now.contains("/from-systemd"), "{now}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_service_in_wsl_has_the_windows_folders_of_a_new_session() {
    let place = Place::new();
    let program = |name: &str, does: &str| {
        let text = format!("#!/bin/sh\n{does}\n");
        std::fs::write(place.folder.join("bin").join(name), text).unwrap();
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(place.folder.join("bin").join(name), mode).unwrap();
    };
    let bin = place.folder.join("bin").display().to_string();
    let services = format!("{bin}:/only/systemd:/usr/bin:/bin");
    let session = format!("{bin}:/usr/bin:/bin:/drives/c/Windows/System32:/drives/c/VS Code/bin");
    let asked = r#"[ "$1 $2" = '-u C:\Windows\System32\wsl.exe' ] || exit 1"#;
    let path_of = |own: &str| {
        let wsl = [
            ("PATH", own),
            ("MEH_PRETEND", "desk"),
            ("WSL_DISTRO_NAME", "Ubuntu 24"),
        ];
        let answer = place.run_with("mehd path", &wsl).json();
        assert_eq!(answer["problem"], Value::Null);
        answer["path"].as_str().unwrap().to_owned()
    };
    program("systemctl", &format!("echo 'PATH={services}'"));
    program("wslpath", &format!("{asked}\necho '{bin}/wsl.exe'"));
    let wants = "[ \"$*\" = '-d Ubuntu 24 -e printenv PATH' ] || exit 1";
    program("wsl.exe", &format!("{wants}\necho '{session}'"));
    let path = path_of(&services);
    assert!(path.contains(":/drives/c/VS Code/bin"), "{path}");
    assert!(path.contains(":/only/systemd"), "{path}");

    let own = format!("{bin}:/mine:/usr/bin:/bin");
    let kept = path_of(&own);
    assert!(
        kept.contains("/mine") && !kept.contains("/drives"),
        "{kept}"
    );

    let without_them = "PATH=$(printf %s \"$PATH\" | sed 's/:.drives.*//')\n";
    let profile = place.folder.join("home/.profile");
    std::fs::write(&profile, without_them).unwrap();
    assert!(
        !path_of(&services).contains("/drives"),
        "a terminal wouldn't"
    );
    std::fs::remove_file(&profile).unwrap();

    for cant in [
        "exit 1",
        "echo 'There is no distribution'",
        "echo '/ is not a path'",
        "printf '/\\0u\\0s\\0r\\0'",
        "sleep 600",
    ] {
        program("wsl.exe", cant);
        let path = path_of(&services);
        assert!(
            path.contains("/usr/bin") && !path.contains("/drives"),
            "{path}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_thread_asks_the_shell_once() {
    let place = Place::with_a_gateway().await.with_a_project().await;
    let profile = place.folder.join("home/.profile");
    std::fs::write(profile, "echo >> ~/asked\n").unwrap();
    place.start_a_thread("Look once", "Once").await;
    until_heard(&place, "Look once", 1).await;
    let asked = std::fs::read_to_string(place.folder.join("home/asked")).unwrap();
    assert_eq!(asked.lines().count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_setup_script_installs_is_found_by_the_agent_after_it() {
    let installs = "mkdir ~/new && touch ~/new/just-installed";
    let place = Place::with_a_gateway().await;
    let place = place.with_a_project_set_up_by(Some(installs)).await;
    let profile = place.folder.join("home/.profile");
    std::fs::write(profile, "[ ! -d ~/new ] || PATH=~/new:$PATH\n").unwrap();
    place.start_a_thread("Look at once", "Look").await;
    until_heard(&place, "Look at once", 1).await;
    assert!(found_by_the_last_agent(&place, "just-installed"));
}
