use crate::{
    home::{Home, home_folder},
    pc,
};
use std::{
    fs, io,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub const LABEL: &str = "tools.meh.mehd";

#[derive(Debug, PartialEq, Eq)]
pub enum Started {
    Service,
    UntilLogout { command: String },
    ByItself,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Manager {
    Launchd,
    Systemd,
    None,
}

fn manager() -> Manager {
    if cfg!(target_os = "macos") {
        return Manager::Launchd;
    }
    let running = ok(Command::new("systemctl").args(["--user", "show-environment"]));
    if running {
        Manager::Systemd
    } else {
        Manager::None
    }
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

pub fn log_file(home: &Home) -> PathBuf {
    home.0.join("mehd.log")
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
         ExecStart=\"{}\"\nEnvironment=\"MEH_HOME={}\"\nEnvironment=\"PATH={}\"\n\
         StandardError=append:{}\nRestart=always\nRestartSec=2\n\
         # Agents get mehd's own chance to stop them properly first.\n\
         KillMode=mixed\nTimeoutStopSec=20\n\
         # One that runs out of memory shouldn't take the others with it.\n\
         OOMPolicy=continue\n\n[Install]\nWantedBy=default.target\n",
        quote(program),
        quote(&home.0),
        std::env::var("PATH").unwrap_or_default().replace('%', "%%"),
        log_file(home).display().to_string().replace('%', "%%"),
    )
}

fn plist(program: &Path, home: &Home) -> String {
    let escape = |text: String| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let path = |path: &Path| escape(path.display().to_string());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>{LABEL}</string>\n\
         <key>ProgramArguments</key><array><string>{}</string></array>\n\
         <key>EnvironmentVariables</key><dict>\n\
         <key>MEH_HOME</key><string>{}</string>\n\
         <key>PATH</key><string>{}</string>\n</dict>\n\
         <key>StandardErrorPath</key><string>{}</string>\n\
         <key>RunAtLoad</key><true/>\n<key>KeepAlive</key><true/>\n\
         <key>ExitTimeOut</key><integer>20</integer>\n</dict></plist>\n",
        path(program),
        path(&home.0),
        escape(std::env::var("PATH").unwrap_or_default()),
        path(&log_file(home)),
    )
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
            let domain = launchd_domain()?;
            let file = file(manager).unwrap_or_default();
            let _ = run(Command::new("launchctl").args(["bootout", &format!("{domain}/{LABEL}")]));
            run(Command::new("launchctl")
                .arg("bootstrap")
                .arg(domain)
                .arg(file))?;
            Ok(Started::Service)
        }
        Manager::Systemd => {
            let systemctl = |args: &[&str]| run(Command::new("systemctl").arg("--user").args(args));
            systemctl(&["daemon-reload"])?;
            systemctl(&["enable", "mehd.service"])?;
            systemctl(&["restart", "mehd.service"])?;
            if ok(Command::new("loginctl").arg("enable-linger")) {
                return Ok(Started::Service);
            }
            Ok(Started::UntilLogout {
                command: to_linger(),
            })
        }
        Manager::None => {
            stop_loose(home);
            let log = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_file(home))?;
            Command::new(program)
                .env("MEH_HOME", &home.0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(log)
                .process_group(0)
                .spawn()?;
            Ok(Started::ByItself)
        }
    }
}

pub fn remove(home: &Home) -> io::Result<()> {
    let manager = manager();
    match manager {
        Manager::Launchd => {
            let service = format!("{}/{LABEL}", launchd_domain()?);
            let _ = run(Command::new("launchctl").args(["bootout", &service]));
        }
        Manager::Systemd => {
            let _ =
                run(Command::new("systemctl").args(["--user", "disable", "--now", "mehd.service"]));
        }
        Manager::None => {}
    }
    stop_loose(home);
    if let Some(file) = file(manager).filter(|file| file.exists()) {
        fs::remove_file(file)?;
    }
    if manager == Manager::Systemd {
        let _ = run(Command::new("systemctl").args(["--user", "daemon-reload"]));
    }
    Ok(())
}

pub fn to_stay_on() -> Option<String> {
    if cfg!(target_os = "macos") || pc::is_wsl() {
        return None;
    }
    let lingers = || {
        let asked = Command::new("loginctl")
            .args(["show-user", &user_name(), "--property=Linger"])
            .output();
        asked.is_ok_and(|asked| asked.stdout.starts_with(b"Linger=yes"))
    };
    match manager() {
        Manager::Launchd => None,
        Manager::Systemd if !is_installed() || lingers() => None,
        Manager::Systemd => Some(format!(
            "It stops when you log out there. To keep it running, run: {}",
            to_linger()
        )),
        Manager::None => Some(
            "There's no systemd, so mehd doesn't start by itself. After each restart, run this there: meh start"
                .to_owned(),
        ),
    }
}

fn user_name() -> String {
    std::env::var("USER").unwrap_or_default()
}

fn to_linger() -> String {
    format!("sudo loginctl enable-linger {}", user_name())
}

pub fn is_installed() -> bool {
    file(manager()).is_some_and(|file| file.exists())
}

fn launchd_domain() -> io::Result<String> {
    Ok(format!("gui/{}", user_id()?))
}

fn user_id() -> io::Result<String> {
    let output = Command::new("id").arg("-u").output()?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn not_as_root() -> io::Result<()> {
    if user_id()? == "0" {
        return Err(io::Error::other(
            "run this as yourself, not root. Agents get the same rights as the user they run as",
        ));
    }
    Ok(())
}

fn stop_loose(home: &Home) {
    let Ok(pid) = fs::read_to_string(home.0.join("run/mehd.pid")) else {
        return;
    };
    let pid = pid.trim();
    let socket = home.0.join("run/mehd.sock");
    let answers = || std::os::unix::net::UnixStream::connect(&socket).is_ok();
    if !answers() || pid.parse::<u32>().is_err() {
        return;
    }
    let _ = run(Command::new("kill").arg(pid));
    for _ in 0..200 {
        if !answers() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
