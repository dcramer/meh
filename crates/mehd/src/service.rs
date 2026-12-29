use crate::{log, timed_command};
use meh_daemon_common::{
    home::{Home, home_folder},
    host_environment,
};
use rustix::process::geteuid;
use std::{
    fs, io,
    os::unix::{net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const LABEL: &str = "tools.meh.mehd";
const TO_LINGER: &str = "sudo loginctl enable-linger $USER";
const SECONDS_TO_STOP: u64 = 20;
const AS_FAST_AS_APPS: &str = "<key>ProcessType</key><string>Interactive</string>\n";

#[derive(Debug, PartialEq, Eq)]
pub enum Started {
    Service,
    UntilLogout { command: &'static str },
    ByItself,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Starts {
    ByItself,
    UntilLogout { command: &'static str },
    TurnedOff { command: String },
    NotSetUp,
    NoManager,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Manager {
    Launchd,
    Systemd,
    None,
}

fn manager() -> Manager {
    manager_if(ok(&mut asks_the_manager()))
}

fn asks_the_manager() -> Command {
    if cfg!(target_os = "macos") {
        let mut command = Command::new("launchctl");
        command.arg("managername");
        return command;
    }
    let mut command = users_systemctl();
    command.arg("show-environment");
    command
}

fn manager_if(it_answers: bool) -> Manager {
    match it_answers {
        true if cfg!(target_os = "macos") => Manager::Launchd,
        true => Manager::Systemd,
        false => Manager::None,
    }
}

fn manager_soon() -> Option<Manager> {
    let answer = timed_command::soon(&mut asks_the_manager())?;
    Some(manager_if(
        answer.is_ok_and(|answer| answer.status.success()),
    ))
}

fn users_systemctl() -> Command {
    let mut command = Command::new("systemctl");
    command.arg("--user");
    let its_own = Path::new("/run/user").join(geteuid().to_string());
    if its_own.is_dir() {
        command
            .env("XDG_RUNTIME_DIR", its_own)
            .env_remove("DBUS_SESSION_BUS_ADDRESS");
    }
    command
}

fn ok(command: &mut Command) -> bool {
    let command = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command.status().is_ok_and(|status| status.success())
}

fn run(command: &mut Command) -> io::Result<()> {
    let output = command.stdin(Stdio::null()).output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(io::Error::other(
        String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    ))
}

fn file(manager: Manager) -> Option<PathBuf> {
    match manager {
        Manager::Launchd => Some(
            home_folder()
                .join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist")),
        ),
        Manager::Systemd => {
            let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
            let config = config.unwrap_or_else(|| home_folder().join(".config"));
            Some(config.join("systemd/user/mehd.service"))
        }
        Manager::None => None,
    }
}

fn unit(program: &Path, home: &Home) -> String {
    let quote = |path: &Path| {
        let path = path.display().to_string();
        path.replace('\\', r"\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
    };
    format!(
        "[Unit]\nDescription=meh\nAfter=network-online.target\n\n[Service]\n\
         ExecStart=\"{}\"\nEnvironment=\"MEH_HOME={}\"\n\
         StandardError=append:{}\nRestart=always\nRestartSec=2\n\
         # Agents get mehd's own chance to stop them properly first.\n\
         KillMode=mixed\nTimeoutStopSec=20\n\
         # One that runs out of memory shouldn't take the others with it.\n\
         OOMPolicy=continue\n\n[Install]\nWantedBy=default.target\n",
        quote(program),
        quote(&home.0),
        log::file(home).display().to_string().replace('%', "%%"),
    )
}

fn in_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn plist(program: &Path, home: &Home) -> String {
    let path = |path: &Path| in_xml(&path.display().to_string());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>{LABEL}</string>\n\
         <key>ProgramArguments</key><array><string>{}</string></array>\n\
         <key>EnvironmentVariables</key><dict>\n\
         <key>MEH_HOME</key><string>{}</string>\n</dict>\n\
         <key>StandardErrorPath</key><string>{}</string>\n\
         {AS_FAST_AS_APPS}<key>RunAtLoad</key><true/>\n<key>KeepAlive</key><true/>\n\
         <key>ExitTimeOut</key><integer>{SECONDS_TO_STOP}</integer>\n</dict></plist>\n",
        path(program),
        path(&home.0),
        path(&log::file(home)),
    )
}

fn made_as_fast_as_apps(plist: &str, program: &Path, home: &Home) -> Option<String> {
    let has = |path: &Path| {
        let path = in_xml(&path.display().to_string());
        plist.contains(&format!("<string>{path}</string>"))
    };
    let next = "<key>RunAtLoad</key>";
    let is_its_own = has(program) && has(&home.0) && plist.contains(next);
    if !is_its_own || plist.contains("<key>ProcessType</key>") {
        return None;
    }
    Some(plist.replacen(next, &format!("{AS_FAST_AS_APPS}{next}"), 1))
}

fn make_as_fast_as_apps(file: &Path, program: &Path, home: &Home) -> io::Result<bool> {
    let Ok(file) = file.canonicalize() else {
        return Ok(false);
    };
    let Some(text) = made_as_fast_as_apps(&fs::read_to_string(&file)?, program, home) else {
        return Ok(false);
    };
    let beside = file.with_extension("new");
    let replaced = fs::write(&beside, text).and_then(|()| fs::rename(&beside, &file));
    if replaced.is_err() {
        let _ = fs::remove_file(&beside);
    }
    replaced.map(|()| true)
}

pub fn be_as_fast_as_apps_from_the_next_login(program: &Path, home: &Home) {
    let Some(file) = file(Manager::Launchd).filter(|_| cfg!(target_os = "macos")) else {
        return;
    };
    match make_as_fast_as_apps(&file, program, home) {
        Ok(true) => tracing::info!("runs as fast as apps from the next login or meh restart"),
        Ok(false) => {}
        Err(error) => tracing::warn!(%error, "couldn't change its launchd file"),
    }
}

pub fn was_given_by_an_older_setup(path: &str) -> bool {
    let (manager, line) = if cfg!(target_os = "macos") {
        let path = in_xml(path);
        let line = format!("<key>PATH</key><string>{path}</string>");
        (Manager::Launchd, line)
    } else {
        let path = path.replace('%', "%%");
        (Manager::Systemd, format!("Environment=\"PATH={path}\"\n"))
    };
    let text = file(manager).and_then(|file| fs::read_to_string(file).ok());
    text.is_some_and(|text| text.contains(&line))
}

pub const PATH_WITHOUT_A_SHELL: &str = if cfg!(target_os = "macos") {
    "/usr/bin:/bin:/usr/sbin:/sbin"
} else {
    "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
};

pub fn path_from_systemd() -> Option<String> {
    path_in(&timed_command::says(
        users_systemctl().arg("show-environment"),
    )?)
}

fn path_in(environment: &str) -> Option<String> {
    let mut lines = environment.lines();
    let path = lines.find_map(|line| line.strip_prefix("PATH="))?;
    let quoted = path.strip_prefix('$').unwrap_or(path);
    let path = shlex::split(quoted)?.into_iter().next();
    path.filter(|path| !path.is_empty())
}

pub fn program() -> io::Result<PathBuf> {
    let own = std::env::current_exe()?.canonicalize()?;
    if own.file_stem().is_none_or(|name| name != "meh") {
        return Ok(own);
    }
    let mehd = own.with_file_name("mehd");
    if mehd.exists() {
        return Ok(mehd);
    }
    let folder = own.parent().unwrap_or(Path::new("/")).display();
    let text = format!("there's no mehd in {folder}, next to this meh, so nothing can be started");
    Err(io::Error::new(io::ErrorKind::NotFound, text))
}

pub fn start(program: &Path, home: &Home) -> io::Result<Started> {
    fs::create_dir_all(&home.0)?;
    let manager = manager();
    if let Some(file) = file(manager) {
        fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
        let text = if manager == Manager::Launchd {
            plist(program, home)
        } else {
            unit(program, home)
        };
        fs::write(&file, text)?;
    }
    match manager {
        Manager::Launchd => {
            let domain = launchd_domain();
            let file = file(manager).unwrap_or_default();
            unload(&domain)?;
            let service = format!("{domain}/{LABEL}");
            let _ = run(Command::new("launchctl").args(["enable", &service]));
            run(Command::new("launchctl")
                .arg("bootstrap")
                .arg(domain)
                .arg(file))?;
            Ok(Started::Service)
        }
        Manager::Systemd => {
            let systemctl = |args: &[&str]| run(users_systemctl().args(args));
            systemctl(&["daemon-reload"])?;
            systemctl(&["enable", "mehd.service"])?;
            systemctl(&["restart", "mehd.service"])?;
            if ok(Command::new("loginctl").arg("enable-linger")) || lingers() {
                return Ok(Started::Service);
            }
            Ok(Started::UntilLogout { command: TO_LINGER })
        }
        Manager::None => {
            stop_loose(home);
            let file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log::file(home))?;
            Command::new(program)
                .env("MEH_HOME", &home.0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(file)
                .process_group(0)
                .spawn()?;
            Ok(Started::ByItself)
        }
    }
}

pub fn starts_it_again() -> bool {
    manager() != Manager::None
}

pub fn remove(home: &Home) -> io::Result<()> {
    let manager = manager();
    match manager {
        Manager::Launchd => {
            unload(&launchd_domain())?;
        }
        Manager::Systemd => {
            let _ = run(users_systemctl().args(["disable", "--now", "mehd.service"]));
        }
        Manager::None => {}
    }
    stop_loose(home);
    if let Some(file) = file(manager).filter(|file| file.exists()) {
        fs::remove_file(file)?;
    }
    if manager == Manager::Systemd {
        let _ = run(users_systemctl().arg("daemon-reload"));
    }
    Ok(())
}

pub fn to_stay_on() -> Option<String> {
    if cfg!(target_os = "macos") || host_environment::is_wsl() {
        return None;
    }
    match how_it_starts() {
        Starts::UntilLogout { command } => Some(format!(
            "It stops when you log out there. To keep it running, run: {command}"
        )),
        Starts::NoManager => Some(
            "There's no systemd, so mehd doesn't start by itself. After each restart, run this there: meh start"
                .to_owned(),
        ),
        Starts::TurnedOff { command } => Some(format!(
            "Its service is turned off, so it doesn't start by itself. To turn it on, run this there: {command}"
        )),
        Starts::ByItself | Starts::NotSetUp | Starts::Unknown => None,
    }
}

pub fn how_it_starts() -> Starts {
    ask_how_it_starts().unwrap_or(Starts::Unknown)
}

fn ask_how_it_starts() -> Option<Starts> {
    let manager = manager_soon()?;
    let has_a_file = file(manager).is_some_and(|file| file.exists());
    Some(match manager {
        Manager::None => Starts::NoManager,
        Manager::Launchd if !has_a_file => Starts::NotSetUp,
        Manager::Launchd => {
            let domain = launchd_domain();
            let command = format!("launchctl enable {domain}/{LABEL}");
            let mut asks = Command::new("launchctl");
            asks.args(["print-disabled", &domain]);
            let says = timed_command::says(&mut asks).filter(|says| !says.is_empty())?;
            if is_disabled_in(&says) {
                Starts::TurnedOff { command }
            } else {
                Starts::ByItself
            }
        }
        Manager::Systemd => {
            let mut asks = users_systemctl();
            asks.args(["is-enabled", "mehd.service"]);
            let turned_off = |command: &str| Starts::TurnedOff {
                command: command.to_owned(),
            };
            let goes_on = || Some(lingers_in(&timed_command::says(&mut asks_if_it_lingers())?));
            match timed_command::says(&mut asks)?.trim() {
                "enabled" if host_environment::is_wsl() || goes_on()? => Starts::ByItself,
                "enabled" => Starts::UntilLogout { command: TO_LINGER },
                "disabled" | "enabled-runtime" | "linked" | "linked-runtime" => {
                    turned_off("systemctl --user enable mehd.service")
                }
                "masked" => turned_off("systemctl --user unmask mehd.service && meh start"),
                "" if has_a_file => return None,
                _ => Starts::NotSetUp,
            }
        }
    })
}

fn is_disabled_in(launchd_says: &str) -> bool {
    let name = format!("\"{LABEL}\"");
    let mut services = launchd_says
        .lines()
        .filter_map(|line| line.split_once("=>"));
    services
        .any(|(service, is)| service.trim() == name && ["disabled", "true"].contains(&is.trim()))
}

fn said(command: &mut Command) -> String {
    let output = command.stdin(Stdio::null()).output();
    output.map_or_else(
        |_| String::new(),
        |output| String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

fn lingers() -> bool {
    lingers_in(&said(&mut asks_if_it_lingers()))
}

fn asks_if_it_lingers() -> Command {
    let mut command = Command::new("loginctl");
    command.args(["show-user", &geteuid().to_string(), "--property=Linger"]);
    command
}

fn lingers_in(loginctl_says: &str) -> bool {
    loginctl_says.trim() == "Linger=yes"
}

fn unload(domain: &str) -> io::Result<()> {
    let service = format!("{domain}/{LABEL}");
    let is_loaded = || ok(Command::new("launchctl").args(["print", &service]));
    let _ = run(Command::new("launchctl").args(["bootout", &service]));
    let until = Instant::now() + Duration::from_secs(SECONDS_TO_STOP + 5);
    while is_loaded() {
        if Instant::now() > until {
            let text = format!(
                "launchd still has {service} {SECONDS_TO_STOP}s after it was told to stop it"
            );
            return Err(io::Error::new(io::ErrorKind::TimedOut, text));
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn launchd_domain() -> String {
    format!("gui/{}", geteuid())
}

pub fn not_as_root() -> io::Result<()> {
    if geteuid().is_root() {
        return Err(io::Error::other(
            "run this as yourself, not root. Agents get the same rights as the user they run as",
        ));
    }
    Ok(())
}

pub fn is_running(pid: &str) -> bool {
    let asked = Command::new("ps").args(["-o", "stat=", "-p", pid]).output();
    let state = asked.map(|asked| String::from_utf8_lossy(&asked.stdout).trim().to_owned());
    state.is_ok_and(|state| !state.is_empty() && !state.starts_with('Z'))
}

fn stop_loose(home: &Home) {
    stop_within(Duration::from_secs(SECONDS_TO_STOP), home);
}

fn stop_within(patience: Duration, home: &Home) {
    let Ok(pid) = fs::read_to_string(home.0.join("run/mehd.pid")) else {
        return;
    };
    let pid = pid.trim();
    let socket = home.0.join("run/mehd.sock");
    let answers = || UnixStream::connect(&socket).is_ok();
    if !answers() || pid.parse::<u32>().is_err() {
        return;
    }
    for signal in ["-TERM", "-KILL"] {
        let _ = run(Command::new("kill").args([signal, pid]));
        let asked = Instant::now();
        while asked.elapsed() < patience {
            if !answers() && !is_running(pid) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Read,
        os::unix::{net::UnixListener, process::ExitStatusExt},
    };

    #[test]
    fn a_mehd_that_hangs_is_stopped_too() {
        let home = meh_testing::TestDir::new();
        fs::create_dir_all(home.join("run")).unwrap();
        let hears_nothing = "trap '' TERM; echo ready; exec sleep 600";
        let mut hung = Command::new("sh");
        let hung = hung.args(["-c", hears_nothing]).stdout(Stdio::piped());
        let mut hung = hung.spawn().unwrap();
        let mut ready = [0; 6];
        let said = hung.stdout.as_mut().unwrap().read_exact(&mut ready);
        said.unwrap();
        let pid = hung.id().to_string();
        fs::write(home.join("run/mehd.pid"), &pid).unwrap();
        let listens = UnixListener::bind(home.join("run/mehd.sock")).unwrap();
        let ends = thread::spawn(move || {
            let end = hung.wait().unwrap();
            drop(listens);
            end
        });
        stop_within(Duration::from_secs(2), &Home(home.to_path_buf()));
        assert!(!is_running(&pid));
        assert_eq!(ends.join().unwrap().signal(), Some(9));
    }

    #[test]
    fn odd_paths_survive_service_files() {
        let home = Home("/home/a b/100%".into());
        let unit = unit(Path::new("/opt/a \"b\"/mehd"), &home);
        assert!(unit.contains(r#"ExecStart="/opt/a \"b\"/mehd""#), "{unit}");
        assert!(unit.contains("MEH_HOME=/home/a b/100%%"), "{unit}");
        let plist = plist(Path::new("/opt/a&b/mehd"), &home);
        assert!(
            plist.contains("<string>/opt/a&amp;b/mehd</string>"),
            "{plist}"
        );
        assert!(!unit.contains("PATH=") && !plist.contains("PATH"));
    }

    #[test]
    fn launchd_runs_mehd_as_fast_as_apps_also_where_it_was_set_up_before() {
        let folder = meh_testing::TestDir::new();
        let file = folder.join("tools.meh.mehd.plist");
        let (program, home) = (Path::new("/opt/a&b/mehd"), Home("/home/sam/.meh".into()));
        let new = plist(program, &home);
        assert!(new.contains(AS_FAST_AS_APPS), "{new}");
        let path = "<key>PATH</key><string>/old</string>\n<key>MEH_HOME</key>";
        let new = new.replace("<key>MEH_HOME</key>", path);
        let old = new.replace(AS_FAST_AS_APPS, "");
        let after = |text: &str, program: &str, home: &str| {
            fs::write(&file, text).unwrap();
            let home = Home(home.into());
            let changed = make_as_fast_as_apps(&file, Path::new(program), &home).unwrap();
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
            (changed, fs::read_to_string(&file).unwrap())
        };
        let (own, its_home) = ("/opt/a&b/mehd", "/home/sam/.meh");
        assert_eq!(after(&old, own, its_home), (true, new.clone()));
        assert_eq!(after(&new, own, its_home), (false, new.clone()));
        let chosen = new.replace("Interactive", "Background");
        assert_eq!(after(&chosen, own, its_home), (false, chosen.clone()));
        assert_eq!(after(&old, "/tmp/mehd", its_home), (false, old.clone()));
        assert_eq!(after(&old, own, "/tmp/meh"), (false, old.clone()));
        fs::remove_file(&file).unwrap();
        assert!(!make_as_fast_as_apps(&file, program, &home).unwrap());
    }

    #[test]
    fn a_service_turned_off_in_launchd_is_noticed() {
        let says = |is: &str| {
            format!(
                "disabled services = {{\n\t\"com.acme.sync\" => disabled\n\
                 \t\"tools.meh.mehd\" => {is}\n}}\n"
            )
        };
        assert!(is_disabled_in(&says("disabled")));
        assert!(is_disabled_in(&says("true")));
        assert!(!is_disabled_in(&says("enabled")));
        assert!(!is_disabled_in(&says("false")));
        assert!(!is_disabled_in("\t\"com.acme.sync\" => disabled\n"));
    }

    #[test]
    fn the_systems_path_is_read_from_what_systemd_says() {
        let said = "HOME=/home/sam\nMANPATH=/no\nPATH=/usr/bin:/snap/bin\nSHELL=/bin/zsh\n";
        assert_eq!(path_in(said).as_deref(), Some("/usr/bin:/snap/bin"));
        let quoted = "PATH=$'/opt/a b:/usr/bin'\n";
        assert_eq!(path_in(quoted).as_deref(), Some("/opt/a b:/usr/bin"));
        assert_eq!(path_in("HOME=/home/sam\n"), None);
    }
}
