mod input_sequencer;
mod pointer_state;
mod program;
mod rate_control;
mod screen;
mod viewers;

pub use screen::Sending;

use crate::mime_of;
use bytes::Bytes as Raw;
use meh_link::{
    api::{Drew, Frame, InTurn, Input, OnScreen, Open, Picture, Pointed, Said, Takes},
    pairing::Bytes,
};
use meh_proto::{extension::Works, id::ThreadId, json_lines};
use program::{About, FromProgram, LONGEST_WORDS, ToProgram, as_drawn, as_said};
use screen::{Answer, Asks, Screen};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{mpsc, watch},
    task::JoinHandle,
    time::timeout,
};

pub const SCREEN: &str = "MEH_SCREEN";
const LARGEST: u64 = 8 * 1024 * 1024;
const MOST_OPEN: usize = 32;
const MOST_WAITING: usize = 256;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);
const ENDS_WITH: &str = ".s";
const CLOSED: &str = "that closed";

static LAST: LazyLock<AtomicU64> = LazyLock::new(|| {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    AtomicU64::new(since.map_or(0, |since| since.as_millis() as u64))
});

fn next() -> u64 {
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Used {
    pub thread: ThreadId,
    pub screen: OnScreen,
    #[serde(alias = "jpeg")]
    pub picture: Bytes,
}

pub type Binds = fn(&Path) -> io::Result<UnixListener>;

type Key = (ThreadId, String);

struct Program {
    open: Vec<(OnScreen, Arc<Screen>)>,
    to: mpsc::Sender<ToProgram>,
}

#[derive(Default)]
struct Known {
    programs: HashMap<Key, Program>,
    at: HashMap<ThreadId, u64>,
}

pub type ScreenChange = Arc<dyn Fn(ThreadId, Open) + Send + Sync>;
pub type WorksReport = Arc<dyn Fn(String, Works) + Send + Sync>;
pub type UsedReport = Arc<dyn Fn(Used) + Send + Sync>;

#[derive(Default)]
struct All {
    known: Mutex<Known>,
    news: watch::Sender<()>,
    on_change: Option<ScreenChange>,
    on_works: Option<WorksReport>,
    on_used: Option<UsedReport>,
}

pub struct Screens {
    all: Arc<All>,
    folder: PathBuf,
    prefix: String,
    binds: Binds,
    next_socket: AtomicU64,
}

pub struct Listening {
    pub at: PathBuf,
    accepting: JoinHandle<()>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.accepting.abort();
        let _ = std::fs::remove_file(&self.at);
    }
}

struct Leaves<'a> {
    all: &'a All,
    key: &'a Key,
    to: mpsc::Sender<ToProgram>,
}

impl Drop for Leaves<'_> {
    fn drop(&mut self) {
        let mut known = self.all.known.lock().unwrap();
        let its = known.programs.get(self.key);
        if its.is_none_or(|its| !its.to.same_channel(&self.to)) {
            return;
        }
        for (_, screen) in known
            .programs
            .remove(self.key)
            .into_iter()
            .flat_map(|its| its.open)
        {
            screen.closes();
        }
        self.all.changed(known, self.key.0);
    }
}

impl All {
    fn changed(&self, mut known: MutexGuard<'_, Known>, thread: ThreadId) {
        let has_any = known.programs.keys().any(|(its, _)| *its == thread);
        if has_any {
            known.at.insert(thread, next());
        } else {
            known.at.remove(&thread);
        }
        drop(known);
        self.news.send_replace(());
        if let Some(on_change) = &self.on_change {
            on_change(thread, self.open(thread));
        }
    }

    fn opens(self: &Arc<Self>, key: &Key, to: &mpsc::Sender<ToProgram>, listed: Vec<About>) {
        let mut known = self.known.lock().unwrap();
        let Some(program) = known.programs.get_mut(key) else {
            return;
        };
        let mut before = std::mem::take(&mut program.open);
        let was: Vec<_> = before.iter().map(|(about, _)| about.clone()).collect();
        let mut seen = HashSet::new();
        let mut used = vec![];
        for it in listed.into_iter().take(MOST_OPEN) {
            if it.id.is_empty() || it.id.len() > LONGEST_WORDS || !seen.insert(it.id.clone()) {
                continue;
            }
            let at = before.iter().position(|(about, _)| about.id == it.id);
            let screen = at.map(|at| before.remove(at).1);
            let screen = screen.unwrap_or_else(|| Arc::new(Screen::new(&it, to.clone())));
            if screen.is_now(&it) {
                used.push(it.id.clone());
            }
            program.open.push((it.on_screen(&key.1), screen));
        }
        before.iter().for_each(|(_, closed)| closed.closes());
        if program.open.iter().map(|(about, _)| about).ne(&was) {
            self.changed(known, key.0);
        } else {
            drop(known);
        }
        for id in used {
            self.was_used(key, &id);
        }
    }

    fn of(&self, (thread, by): &Key, id: &str) -> Option<(OnScreen, Arc<Screen>)> {
        let known = self.known.lock().unwrap();
        let program = known.programs.get(&(*thread, by.clone()))?;
        program
            .open
            .iter()
            .find(|(about, _)| about.id == id)
            .cloned()
    }

    fn was_used(self: &Arc<Self>, key: &Key, id: &str) {
        let Some((screen, its)) = self.of(key, id) else {
            return;
        };
        let (all, key, id) = (self.clone(), key.clone(), id.to_owned());
        its.was_used(move |picture| {
            let now = all.of(&key, &id).map(|(now, _)| now);
            if let Some(on_used) = &all.on_used {
                on_used(Used {
                    thread: key.0,
                    screen: now.unwrap_or_else(|| screen.clone()),
                    picture: Arc::unwrap_or_clone(picture),
                });
            }
        });
    }

    fn open(&self, thread: ThreadId) -> Open {
        let known = self.known.lock().unwrap();
        let programs = known.programs.iter().filter(|((its, _), _)| *its == thread);
        let mut programs: Vec<_> = programs.collect();
        programs.sort_by(|((_, a), _), ((_, b), _)| a.cmp(b));
        let all = programs.into_iter().flat_map(|(_, its)| &its.open);
        Open {
            at: known.at.get(&thread).copied().unwrap_or_default(),
            all: all.map(|(about, _)| about.clone()).collect(),
        }
    }
}

impl Screens {
    pub fn new(
        folder: PathBuf,
        prefix: String,
        binds: Binds,
        on_change: Option<ScreenChange>,
        on_works: Option<WorksReport>,
        on_used: Option<UsedReport>,
    ) -> Self {
        for left in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = left.file_name().to_string_lossy().into_owned();
            if name.starts_with(&prefix) && name.ends_with(ENDS_WITH) {
                let _ = std::fs::remove_file(left.path());
            }
        }
        Self {
            all: Arc::new(All {
                known: Mutex::default(),
                news: watch::Sender::default(),
                on_change,
                on_works,
                on_used,
            }),
            folder,
            prefix,
            binds,
            next_socket: AtomicU64::new(0),
        }
    }

    pub fn listen(&self, thread: ThreadId, by: &str) -> io::Result<Listening> {
        self.listen_with(thread, by, true)
    }

    pub fn listen_with(
        &self,
        thread: ThreadId,
        by: &str,
        allow_screens: bool,
    ) -> io::Result<Listening> {
        std::fs::create_dir_all(&self.folder)?;
        std::fs::set_permissions(&self.folder, std::fs::Permissions::from_mode(0o700))?;
        let number = self.next_socket.fetch_add(1, Ordering::Relaxed) + 1;
        let name = format!("{}{number:x}{ENDS_WITH}", self.prefix);
        let at = self.folder.join(name);
        let listener = (self.binds)(&at)?;
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o600))?;
        let (all, key) = (self.all.clone(), (thread, by.to_owned()));
        let accepting = tokio::spawn(async move {
            let mut active: Option<JoinHandle<()>> = None;
            while let Ok((stream, _)) = listener.accept().await {
                if let Some(prev) = active.take() {
                    prev.abort();
                }
                let (all, key) = (all.clone(), key.clone());
                active = Some(tokio::spawn(async move {
                    serve(stream, &all, &key, allow_screens).await;
                }));
            }
            if let Some(prev) = active {
                prev.abort();
            }
        });
        Ok(Listening { at, accepting })
    }

    pub fn all_open(&self) -> Vec<(ThreadId, Open)> {
        let threads: Vec<ThreadId> = self.all.known.lock().unwrap().at.keys().copied().collect();
        threads
            .into_iter()
            .map(|thread| (thread, self.all.open(thread)))
            .collect()
    }

    pub fn has_any(&self) -> bool {
        !self.all.known.lock().unwrap().programs.is_empty()
    }

    fn of(&self, thread: ThreadId, by: &str, id: &str) -> Result<Arc<Screen>, String> {
        let its = self.all.of(&(thread, by.to_owned()), id);
        its.map(|(_, screen)| screen)
            .ok_or_else(|| CLOSED.to_owned())
    }

    pub fn has(&self, thread: ThreadId, by: &str, id: &str) -> bool {
        self.of(thread, by, id).is_ok()
    }

    pub fn follow(
        &self,
        thread: ThreadId,
        by: &str,
        id: &str,
        takes: Takes,
    ) -> Result<(mpsc::Receiver<Raw>, Sending), String> {
        let followed = self.of(thread, by, id)?.follow_lines(takes);
        followed.ok_or_else(|| "someone watches under that name".to_owned())
    }

    pub fn drew(&self, thread: ThreadId, by: &str, id: &str, drew: Drew) -> Result<(), String> {
        match self.of(thread, by, id)?.drew(drew) {
            true => Ok(()),
            false => Err(CLOSED.to_owned()),
        }
    }

    pub async fn looks(
        &self,
        thread: ThreadId,
        by: &str,
        id: &str,
    ) -> Result<Option<Bytes>, String> {
        let shown = self.of(thread, by, id)?.looks_now().await;
        Ok(shown.map(Arc::unwrap_or_clone))
    }

    pub async fn uses(
        &self,
        thread: ThreadId,
        by: &str,
        id: &str,
        inputs: Vec<Input>,
        in_turn: Option<InTurn>,
    ) -> Result<Option<Said>, String> {
        let screen = self.of(thread, by, id)?;
        screen.uses(inputs, in_turn).await
    }

    pub async fn open(&self, thread: ThreadId, after: u64) -> Open {
        let mut news = self.all.news.subscribe();
        let is_new = |_: &()| self.all.open(thread).at != after;
        let _ = timeout(ANSWERS_WITHIN, news.wait_for(is_new)).await;
        self.all.open(thread)
    }
}

async fn serve(stream: UnixStream, all: &Arc<All>, key: &Key, allow_screens: bool) {
    let (reader, mut writer) = stream.into_split();
    let (to, mut telling) = mpsc::channel::<ToProgram>(MOST_WAITING);
    let program = Program {
        open: vec![],
        to: to.clone(),
    };
    let before = all
        .known
        .lock()
        .unwrap()
        .programs
        .insert(key.clone(), program);
    for (_, screen) in before.into_iter().flat_map(|its| its.open) {
        screen.closes();
    }
    let _leaves = Leaves {
        all,
        key,
        to: to.clone(),
    };
    let writing = async {
        while let Some(message) = telling.recv().await {
            let line = json_lines::write(&message);
            if writer.write_all(line.as_bytes()).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        () = writing => {}
        read = read(reader, all, key, &to, allow_screens) => {
            if let Err(why) = read {
                tracing::warn!(extension = key.1, "a screen was closed: {why}");
            }
        }
    }
}

async fn read(
    reader: impl tokio::io::AsyncRead + Unpin,
    all: &Arc<All>,
    key: &Key,
    to: &mpsc::Sender<ToProgram>,
    allow_screens: bool,
) -> Result<(), String> {
    let mut reader = BufReader::new(reader);
    let mut told = vec![];
    loop {
        told.clear();
        let read = (&mut reader)
            .take(LARGEST)
            .read_until(b'\n', &mut told)
            .await;
        if !matches!(read, Ok(1..)) {
            return Ok(());
        }
        if told.last() != Some(&b'\n') {
            let is_too_much = told.len() as u64 == LARGEST;
            let most = LARGEST / 1024 / 1024;
            return match is_too_much {
                true => Err(format!("it sent more than {most} MB at once")),
                false => Ok(()),
            };
        }
        match json_lines::read(&told) {
            Ok(FromProgram::Picture {
                screen,
                picture,
                width,
                height,
            }) => {
                if !allow_screens {
                    continue;
                }
                if !program::valid_dimensions(width, height) {
                    continue;
                }
                if mime_of(&picture.0).is_none() {
                    return Err("it sent a picture that isn't a PNG or JPEG".to_owned());
                }
                if let Some((_, screen)) = all.of(key, &screen) {
                    screen.shows(Frame {
                        picture: Picture::Still,
                        is_whole: true,
                        bytes: picture,
                        width,
                        height,
                        number: None,
                    });
                }
            }
            Ok(FromProgram::Video {
                screen,
                video,
                whole: is_whole,
                width,
                height,
            }) => {
                if !allow_screens || !program::valid_dimensions(width, height) {
                    continue;
                }
                if let Some((_, screen)) = all.of(key, &screen) {
                    screen.shows(Frame {
                        picture: Picture::H264,
                        is_whole,
                        bytes: video,
                        width,
                        height,
                        number: None,
                    });
                }
            }
            Ok(FromProgram::Copied {
                screen,
                copied,
                ask,
            }) => {
                if !allow_screens {
                    continue;
                }
                if let Some((_, screen)) = all.of(key, &screen) {
                    screen.says(Answer {
                        ask,
                        to: Asks::Copy,
                        said: Pointed {
                            said: program::as_copied(&copied),
                            ..Pointed::default()
                        },
                    });
                }
            }
            Ok(FromProgram::Pointed {
                screen,
                pointed,
                area,
                shape,
                ask,
            }) => {
                if !allow_screens {
                    continue;
                }
                if let Some((_, screen)) = all.of(key, &screen) {
                    let said = as_said(&pointed);
                    screen.says(Answer {
                        ask,
                        to: Asks::Point,
                        said: Pointed {
                            said,
                            area: area.filter(program::valid_area),
                            shape: as_drawn(shape),
                        },
                    });
                }
            }
            Ok(FromProgram::Open { open }) => {
                if !allow_screens {
                    continue;
                }
                all.opens(key, to, open);
            }
            Ok(FromProgram::Works(answer)) => match answer.works() {
                Ok(works) => {
                    if let Some(on_works) = &all.on_works {
                        on_works(key.1.clone(), works);
                    }
                }
                Err(_) => {
                    let is_unknown_message = serde_json::from_slice::<serde_json::Value>(&told)
                        .ok()
                        .and_then(|value| value.as_object().cloned())
                        .is_some_and(|map| {
                            !map.contains_key("ready") && !map.contains_key("missing")
                        });
                    if is_unknown_message {
                        tracing::debug!(extension = key.1, "ignoring unknown screen message");
                        continue;
                    }
                    return Err("it sent something meh doesn't know".to_owned());
                }
            },
            Err(error) => {
                return Err(format!("it sent something meh can't read: {error}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_older_runner_says_was_used_is_read() {
        let thread: ThreadId = "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap();
        let old =
            serde_json::json!({"thread": thread, "screen": OnScreen::default(), "jpeg": "aGk="});
        let used: Used = serde_json::from_value(old).unwrap();
        assert_eq!((used.thread, &*used.picture.0), (thread, &b"hi"[..]));
    }
}
