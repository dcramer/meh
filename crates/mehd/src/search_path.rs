pub mod shell;

use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use shell::LIMIT;
use std::{
    collections::HashMap,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::watch,
    time::timeout,
};
use tracing::Instrument;

const VARIABLE: &str = "PATH";
const FOR_THE_ANSWER_TO_ARRIVE: Duration = Duration::from_secs(2);
const IF_IT_FAILED_LAST_TIME: Duration = Duration::from_secs(1);
const ONE_START: Duration = Duration::from_secs(5);

pub type Variable = (String, String);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub shell: String,
    pub path: String,
    pub problem: Option<String>,
    #[serde(default)]
    pub is_from_before: bool,
}

impl Answer {
    pub fn doubt(&self) -> Option<&str> {
        let problem = self.problem.as_deref();
        problem.filter(|_| !self.is_from_before)
    }

    pub fn variable(&self) -> Variable {
        (VARIABLE.to_owned(), self.path.clone())
    }
}

#[derive(Default)]
struct Known {
    answer: Option<Answer>,
    answers: u64,
    wanted: u64,
    heard_at: Option<Instant>,
}

impl Known {
    fn hear(&mut self, mut answer: Answer) {
        if answer.problem.is_some()
            && let Some(before) = self.answer.take()
            && (before.problem.is_none() || before.is_from_before)
        {
            answer.path = before.path;
            answer.is_from_before = true;
        }
        self.answer = Some(answer);
        self.answers += 1;
        self.heard_at = Some(Instant::now());
    }

    fn is_for_a_start_that_wants(&self, wanted: u64) -> bool {
        let is_new = self.heard_at.is_some_and(|at| at.elapsed() < ONE_START);
        self.answers < wanted || is_new
    }

    fn problem(&self) -> Option<&str> {
        self.answer.as_ref()?.problem.as_deref()
    }
}

#[derive(Clone)]
struct SearchPath {
    program: PathBuf,
    known: Arc<watch::Sender<Known>>,
    starting: Arc<Mutex<HashMap<ThreadId, u64>>>,
}

static OF_THIS_DEVICE: OnceLock<SearchPath> = OnceLock::new();

pub fn ask_with(program: PathBuf) {
    let path = SearchPath::new(program);
    path.ask();
    let _ = OF_THIS_DEVICE.set(path);
}

pub async fn first() -> Option<Variable> {
    OF_THIS_DEVICE.get()?.heard(1).await
}

pub async fn now() -> Option<Variable> {
    OF_THIS_DEVICE.get()?.now().await
}

pub async fn answers_now() -> Option<Answer> {
    OF_THIS_DEVICE.get()?.answers_now().await
}

pub async fn is_sure() {
    match OF_THIS_DEVICE.get() {
        Some(path) => path.is_sure().await,
        None => std::future::pending().await,
    }
}

pub async fn to_start(thread: ThreadId) -> Option<Variable> {
    OF_THIS_DEVICE.get()?.to_start(thread).await
}

pub fn may_have_changed(thread: ThreadId) {
    if let Some(path) = OF_THIS_DEVICE.get() {
        path.starting.lock().unwrap().remove(&thread);
    }
}

pub fn latest() -> Option<Variable> {
    OF_THIS_DEVICE.get()?.latest()
}

pub fn command(name: &str) -> std::process::Command {
    let Some((variable, path)) = latest() else {
        return std::process::Command::new(name);
    };
    let program = found_in(&path, name).unwrap_or_else(|| name.into());
    let mut command = std::process::Command::new(program);
    command.env(variable, path);
    command
}

pub fn found(name: &str) -> Option<PathBuf> {
    let path = latest().map(|(_, path)| path);
    let path = path.or_else(|| std::env::var(VARIABLE).ok())?;
    found_in(&path, name)
}

pub fn found_in(path: &str, name: &str) -> Option<PathBuf> {
    all_in(path, name).next()
}

pub fn all_in(path: &str, name: &str) -> impl Iterator<Item = PathBuf> {
    let all = std::env::split_paths(path).map(move |folder| folder.join(name));
    all.filter(|program| program.is_absolute() && can_run(program))
}

fn can_run(program: &Path) -> bool {
    let about = program.metadata();
    about.is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0)
}

pub fn answer() -> Option<Answer> {
    OF_THIS_DEVICE.get()?.known.borrow().answer.clone()
}

pub async fn problem_other_than(shown: Option<&str>) -> Option<String> {
    let Some(path) = OF_THIS_DEVICE.get() else {
        return std::future::pending().await;
    };
    let mut known = path.known.subscribe();
    let changed = known.wait_for(|known| known.problem() != shown).await;
    changed.ok()?.problem().map(str::to_owned)
}

impl SearchPath {
    fn new(program: PathBuf) -> Self {
        Self {
            program,
            known: Arc::default(),
            starting: Arc::default(),
        }
    }

    fn latest(&self) -> Option<Variable> {
        self.known.borrow().answer.as_ref().map(Answer::variable)
    }

    async fn now(&self) -> Option<Variable> {
        self.heard(self.ask()).await
    }

    async fn answers_now(&self) -> Option<Answer> {
        self.now().await?;
        self.known.borrow().answer.clone()
    }

    async fn is_sure(&self) {
        let mut known = self.known.subscribe();
        let is_sure = |known: &Known| {
            let answer = known.answer.as_ref();
            answer.is_some_and(|answer| answer.doubt().is_none())
        };
        let _ = known.wait_for(is_sure).await;
    }

    async fn to_start(&self, thread: ThreadId) -> Option<Variable> {
        let wanted = {
            let mut starting = self.starting.lock().unwrap();
            starting.retain(|_, wanted| self.known.borrow().is_for_a_start_that_wants(*wanted));
            *starting.entry(thread).or_insert_with(|| self.ask())
        };
        self.heard(wanted).await
    }

    async fn heard(&self, wanted: u64) -> Option<Variable> {
        let mut known = self.known.subscribe();
        let is_in = |known: &Known| known.answers >= wanted;
        let is_in_or_failed = |known: &Known| is_in(known) || known.problem().is_some();
        let _ = known.wait_for(is_in_or_failed).await;
        let _ = timeout(IF_IT_FAILED_LAST_TIME, known.wait_for(is_in)).await;
        self.latest()
    }

    fn ask(&self) -> u64 {
        let (mut wanted, mut is_idle) = (0, false);
        self.known.send_modify(|known| {
            is_idle = known.wanted == known.answers;
            let begins_from_now_on = if is_idle { 1 } else { 2 };
            known.wanted = known.answers + begins_from_now_on;
            wanted = known.wanted;
        });
        if is_idle {
            let its = self.clone();
            tokio::spawn(async move {
                while its.is_wanted() {
                    let span = meh_telemetry::process("mehd", "path");
                    let answer = its.ask_the_shell().instrument(span).await;
                    its.hear(answer);
                }
            });
        }
        wanted
    }

    fn is_wanted(&self) -> bool {
        let known = self.known.borrow();
        known.answers < known.wanted
    }

    fn hear(&self, answer: Answer) {
        let before = self.known.borrow().problem().map(str::to_owned);
        match &answer.problem {
            Some(problem) if before.as_ref() != Some(problem) => {
                tracing::warn!("exception.message" = problem, "couldn't get PATH");
            }
            None if before.is_some() => tracing::info!("got PATH again"),
            _ => {}
        }
        self.known.send_modify(|known| known.hear(answer));
    }

    async fn ask_the_shell(&self) -> Answer {
        let asking = timeout(LIMIT + FOR_THE_ANSWER_TO_ARRIVE, self.run());
        let answer = asking.await.ok().and_then(Result::ok).flatten();
        answer.unwrap_or_else(|| Answer {
            path: std::env::var(VARIABLE).unwrap_or_default(),
            problem: Some(shell::may_miss("mehd couldn't ask your shell for PATH")),
            ..Answer::default()
        })
    }

    async fn run(&self) -> std::io::Result<Option<Answer>> {
        let mut asking = Command::new(&self.program)
            .arg("path")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut line = String::new();
        if let Some(said) = asking.stdout.take() {
            BufReader::new(said).read_line(&mut line).await?;
        }
        let it_stops_what_the_shell_left = async move { asking.wait().await };
        tokio::spawn(it_stops_what_the_shell_left);
        Ok(serde_json::from_str(&line).ok())
    }
}

#[cfg(test)]
mod tests;
