use super::{Answer, VARIABLE};
use crate::{home::home_folder, pc, processes, service};
use portable_pty::CommandBuilder;
use serde_json::json;
use std::{
    ffi::OsString,
    io::{self, Read, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

pub const LIMIT: Duration = Duration::from_secs(10);
pub const ASKING: &str = "MEH_ASKS_FOR_PATH";
const ANSWERS_WITHIN: Duration = Duration::from_secs(2);
const LOOK: Duration = Duration::from_millis(20);
const LAST_WORDS: Duration = Duration::from_millis(200);
const ENDS_WITHIN: Duration = Duration::from_millis(500);
const LONGEST: usize = 1024 * 1024;

#[derive(Debug, PartialEq)]
enum Silence {
    CouldNotStart,
    Ended,
    TookTooLong(Duration),
}

impl Silence {
    fn about(&self, shell: &str) -> String {
        may_miss(&match self {
            Self::CouldNotStart => format!("{shell} couldn't start"),
            Self::Ended => format!("{shell} ended before it said its PATH"),
            Self::TookTooLong(limit) => {
                format!("{shell} didn't start within {} s", limit.as_secs())
            }
        })
    }
}

pub fn may_miss(why: &str) -> String {
    format!("{why}. Agents may miss programs")
}

pub fn answer() -> io::Result<()> {
    let _ = rustix::process::setsid();
    processes::adopt_what_is_orphaned();
    let began = Instant::now();
    let given = given(std::env::var(VARIABLE).unwrap_or_default());
    let shell = PathBuf::from(CommandBuilder::new_default_prog().get_shell());
    let question = Question {
        program: std::env::current_exe()?,
        folder: home_folder(),
        environment: std::env::vars_os().collect(),
        limit: LIMIT,
        began,
        given,
        shell,
    };
    let (answer, left) = question.ask();
    let was_heard = writeln!(io::stdout(), "{}", json!(answer));
    left.into_iter().for_each(Left::stop);
    processes::stop_what_this_one_started(ENDS_WITHIN);
    was_heard
}

pub fn say(word: &str) -> io::Result<()> {
    let path = std::env::var_os(VARIABLE).unwrap_or_default();
    let (before, after) = around(word);
    let mut out = io::stdout().lock();
    out.write_all(before.as_bytes())?;
    out.write_all(path.as_encoded_bytes())?;
    writeln!(out, "{after}")
}

fn around(word: &str) -> (String, String) {
    (format!("{word}["), format!("]{word}"))
}

struct Given {
    path: String,
    stays: String,
}

impl Given {
    fn all_stays(path: String) -> Self {
        let stays = path.clone();
        Self { path, stays }
    }
}

fn given(own: String) -> Given {
    let is_old = own.is_empty() || service::was_given_by_an_older_setup(&own);
    let is_wsl = pc::is_wsl();
    if !is_old && !is_wsl {
        return Given::all_stays(own);
    }
    let systemds = within(ANSWERS_WITHIN, service::path_from_systemd);
    if !is_old && systemds.as_ref() != Some(&own) {
        return Given::all_stays(own);
    }
    let systemds = systemds.unwrap_or_else(|| service::PATH_WITHOUT_A_SHELL.to_owned());
    let windows_adds_its_folders = || within(ANSWERS_WITHIN, pc::path_of_a_new_session);
    match is_wsl.then(windows_adds_its_folders).flatten() {
        Some(session) => Given {
            path: with_what_it_lacks(&session, &systemds),
            stays: systemds,
        },
        None => Given::all_stays(systemds),
    }
}

fn within<T: Send + 'static>(
    limit: Duration,
    ask: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || tell.send(ask()));
    told.recv_timeout(limit).ok().flatten()
}

struct Question {
    shell: PathBuf,
    program: PathBuf,
    folder: PathBuf,
    environment: Vec<(OsString, OsString)>,
    given: Given,
    began: Instant,
    limit: Duration,
}

struct Left {
    shell: Child,
    mark: String,
}

impl Question {
    fn ask(self) -> (Answer, Option<Left>) {
        let name = self.shell.file_name().unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        if ["nologin", "false"].contains(&&*name) {
            let answer = Answer {
                path: self.given.path,
                ..Answer::default()
            };
            return (answer, None);
        }
        let (said, left) = self.listen(&name);
        let problem = said.as_ref().err().map(|silence| silence.about(&name));
        let answer = Answer {
            path: match said {
                Ok(path) => with_what_it_lacks(&path, &self.given.stays),
                Err(_) => self.given.path,
            },
            shell: name,
            problem,
            is_from_before: false,
        };
        (answer, left)
    }

    fn listen(&self, name: &str) -> (Result<String, Silence>, Option<Left>) {
        let [word, mark] = [(); 2].map(|()| format!("{:032x}", rand::random::<u128>()));
        let line = format!("{} path {word}", quoted(name, &self.program));
        let mut command = Command::new(&self.shell);
        if name == "bash" {
            let reads_bashrc_too = r#"exec "$0" -i -c "$1""#;
            command
                .args(["--login", "-i", "-c", reads_bashrc_too])
                .arg(&self.shell)
                .arg(line);
        } else {
            command.arg0(format!("-{name}")).args(["-i", "-c", &line]);
        }
        if self.folder.is_dir() {
            command.current_dir(&self.folder);
        }
        let shell = command
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .env(VARIABLE, &self.given.path)
            .env("TERM", "xterm-256color")
            .env(ASKING, &mark)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
        let Ok(mut shell) = shell else {
            return (Err(Silence::CouldNotStart), None);
        };
        let (tell, told) = mpsc::channel();
        if let Some(output) = shell.stdout.take() {
            std::thread::spawn(move || tell.send(find(output, &word)));
        }
        let mut ended = None;
        let said = loop {
            match told.recv_timeout(LOOK) {
                Ok(Some(path)) if !path.is_empty() => break Ok(path),
                Ok(_) | Err(RecvTimeoutError::Disconnected) => break Err(Silence::Ended),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.began.elapsed() >= self.limit {
                break Err(Silence::TookTooLong(self.limit));
            }
            if ended.is_none() && matches!(shell.try_wait(), Ok(Some(_))) {
                ended = Some(Instant::now());
            }
            if ended.is_some_and(|at| at.elapsed() >= LAST_WORDS) {
                break Err(Silence::Ended);
            }
        };
        (said, Some(Left { shell, mark }))
    }
}

fn with_what_it_lacks(path: &str, stays: &str) -> String {
    let mut all: Vec<_> = path.split(':').collect();
    for folder in stays.split(':') {
        if !all.contains(&folder) {
            all.push(folder);
        }
    }
    all.join(":")
}

fn quoted(shell: &str, program: &Path) -> String {
    let text = program.display().to_string();
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
    if text.chars().all(is_plain) {
        return text;
    }
    let runs = match shell {
        "nu" => "^",
        "pwsh" => "& ",
        _ => "",
    };
    format!("{runs}'{}'", text.replace('\'', r"'\''"))
}

fn find(mut output: impl Read, word: &str) -> Option<String> {
    let (before, after) = around(word);
    let position = |text: &[u8], of: &str| {
        let mut windows = text.windows(of.len());
        windows.position(|window| window == of.as_bytes())
    };
    let (mut heard, mut began) = (vec![], false);
    let mut chunk = [0; 16 * 1024];
    loop {
        let read = output.read(&mut chunk).ok().filter(|read| *read > 0)?;
        heard.extend_from_slice(&chunk[..read]);
        if !began {
            match position(&heard, &before) {
                Some(at) => {
                    heard.drain(..at + before.len());
                    began = true;
                }
                None => {
                    let noise = heard.len().saturating_sub(before.len());
                    heard.drain(..noise);
                }
            }
        }
        if began && let Some(at) = position(&heard, &after) {
            return Some(String::from_utf8_lossy(&heard[..at]).into_owned());
        }
        if heard.len() > LONGEST {
            return None;
        }
    }
}

impl Left {
    fn stop(mut self) {
        let started = Instant::now();
        while started.elapsed() < ENDS_WITHIN && matches!(self.shell.try_wait(), Ok(None)) {
            std::thread::sleep(LOOK);
        }
        processes::stop_with(&format!("{ASKING}={}", self.mark), ENDS_WITHIN);
        let group = format!("-{}", self.shell.id());
        let _ = Command::new("kill")
            .args(["-KILL", "--", &group])
            .stderr(Stdio::null())
            .status();
        let _ = self.shell.try_wait();
    }
}

#[cfg(test)]
mod tests;
