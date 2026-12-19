use crate::now_ms;
use meh_link::{
    api::{Button, Input, OnScreen, Open, Picture, Sight},
    pairing::Bytes,
};
use meh_proto::{
    extension::{Answer, Works},
    id::ThreadId,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream},
    sync::{mpsc, watch},
    task::JoinHandle,
};

pub const SCREEN: &str = "MEH_SCREEN";
const LARGEST: u64 = 8 * 1024 * 1024;
const LONGEST_WORDS: usize = 200;
const MOST_OPEN: usize = 32;
const MOST_WAITING: usize = 256;
const MOST_BUTTONS: usize = 8;
const MOST_CHOICES: usize = 100;
const LONGEST_ADDRESS: usize = 4000;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);
const COPIES_WITHIN: Duration = Duration::from_secs(2);
const STILL_WATCHED: Duration = Duration::from_secs(3);
const ENDS_WITH: &str = ".screen";

static LAST: LazyLock<AtomicU64> = LazyLock::new(|| AtomicU64::new(now_ms()));

fn next() -> u64 {
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FromProgram {
    Open {
        open: Vec<About>,
    },
    Picture {
        screen: String,
        picture: Bytes,
        width: u32,
        height: u32,
    },
    Copied {
        screen: String,
        copied: String,
    },
    Works(Answer),
}

#[derive(Clone, Deserialize)]
struct About {
    id: String,
    title: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    about: String,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    buttons: Vec<Button>,
}

impl About {
    fn on_screen(self, by: &str) -> OnScreen {
        let short = |words: String| words.chars().take(LONGEST_WORDS).collect::<String>();
        let buttons = self.buttons.into_iter().take(MOST_BUTTONS);
        let buttons = buttons.map(|button| Button {
            name: short(button.name),
            icon: short(button.icon),
            choices: button.choices.into_iter().take(MOST_CHOICES).collect(),
            ..button
        });
        OnScreen {
            by: by.to_owned(),
            id: self.id,
            title: short(self.title),
            icon: short(self.icon),
            about: short(self.about),
            address: self.address.filter(|at| at.len() <= LONGEST_ADDRESS),
            buttons: buttons.collect(),
        }
    }
}

#[derive(Debug, Serialize)]
struct ToProgram {
    screen: Arc<str>,
    #[serde(flatten)]
    does: Does,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Does {
    Input(Input),
    Ours(Ours),
}

#[derive(Debug, Serialize)]
#[serde(tag = "do", rename_all = "snake_case")]
enum Ours {
    Watch,
    Unwatch,
    Next,
}

#[derive(Clone, Default)]
struct Shows {
    at: u64,
    picture: Option<Arc<Picture>>,
    is_closed: bool,
}

pub struct Screen {
    id: Arc<str>,
    shows: watch::Sender<Shows>,
    to: mpsc::Sender<ToProgram>,
    copied: watch::Sender<String>,
    watchers: Mutex<Watchers>,
}

#[derive(Default)]
struct Watchers {
    now: usize,
    times: u64,
    told: bool,
}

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

struct All {
    known: Mutex<Known>,
    news: watch::Sender<()>,
    works: mpsc::UnboundedSender<(String, Works)>,
}

pub struct Screens {
    all: Arc<All>,
    works: tokio::sync::Mutex<mpsc::UnboundedReceiver<(String, Works)>>,
    folder: PathBuf,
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
    }

    fn opens(&self, key: &Key, to: &mpsc::Sender<ToProgram>, listed: Vec<About>) {
        let mut known = self.known.lock().unwrap();
        let Some(program) = known.programs.get_mut(key) else {
            return;
        };
        let mut before = std::mem::take(&mut program.open);
        let was: Vec<_> = before.iter().map(|(about, _)| about.clone()).collect();
        let mut seen = HashSet::new();
        for it in listed.into_iter().take(MOST_OPEN) {
            if it.id.is_empty() || it.id.len() > LONGEST_WORDS || !seen.insert(it.id.clone()) {
                continue;
            }
            let at = before.iter().position(|(about, _)| about.id == it.id);
            let screen = at.map(|at| before.remove(at).1);
            let screen = screen.unwrap_or_else(|| Arc::new(Screen::new(&it.id, to.clone())));
            program.open.push((it.on_screen(&key.1), screen));
        }
        before.iter().for_each(|(_, closed)| closed.closes());
        if program.open.iter().map(|(about, _)| about).ne(&was) {
            self.changed(known, key.0);
        }
    }

    fn of(&self, (thread, by): &Key, id: &str) -> Option<Arc<Screen>> {
        let known = self.known.lock().unwrap();
        let program = known.programs.get(&(*thread, by.clone()))?;
        let mut open = program.open.iter();
        open.find_map(|(about, screen)| (about.id == id).then(|| screen.clone()))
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
    pub fn new(folder: PathBuf) -> Self {
        for left in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if left.file_name().to_string_lossy().ends_with(ENDS_WITH) {
                let _ = std::fs::remove_file(left.path());
            }
        }
        let (works, says_if_it_works) = mpsc::unbounded_channel();
        Self {
            all: Arc::new(All {
                known: Mutex::default(),
                news: watch::Sender::default(),
                works,
            }),
            works: tokio::sync::Mutex::new(says_if_it_works),
            folder,
        }
    }

    pub fn listen(&self, thread: ThreadId, by: &str) -> io::Result<Listening> {
        std::fs::create_dir_all(&self.folder)?;
        std::fs::set_permissions(&self.folder, std::fs::Permissions::from_mode(0o700))?;
        let name = format!("{:08x}{ENDS_WITH}", rand::random::<u32>());
        let at = self.folder.join(name);
        let listener = UnixListener::bind(&at)?;
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o600))?;
        let (all, key) = (self.all.clone(), (thread, by.to_owned()));
        let accepting = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                serve(stream, &all, &key).await;
            }
        });
        Ok(Listening { at, accepting })
    }

    pub async fn says_if_it_works(&self) -> (String, Works) {
        match self.works.lock().await.recv().await {
            Some(said) => said,
            None => std::future::pending().await,
        }
    }

    pub fn of(&self, thread: ThreadId, by: &str, id: &str) -> Option<Arc<Screen>> {
        self.all.of(&(thread, by.to_owned()), id)
    }

    pub async fn open(&self, thread: ThreadId, after: u64) -> Open {
        let mut news = self.all.news.subscribe();
        let is_new = |_: &()| self.all.open(thread).at != after;
        let _ = tokio::time::timeout(ANSWERS_WITHIN, news.wait_for(is_new)).await;
        self.all.open(thread)
    }
}

impl Screen {
    fn new(id: &str, to: mpsc::Sender<ToProgram>) -> Self {
        Self {
            id: id.into(),
            shows: watch::Sender::default(),
            to,
            copied: watch::Sender::default(),
            watchers: Mutex::default(),
        }
    }

    fn closes(&self) {
        self.shows.send_modify(|shows| shows.is_closed = true);
    }

    fn tell(&self, ours: Ours) {
        let _ = self.send(Does::Ours(ours));
    }

    fn send(&self, does: Does) -> Result<(), String> {
        let screen = self.id.clone();
        let sent = self.to.try_send(ToProgram { screen, does });
        sent.map_err(|_| "it's too busy to take that".to_owned())
    }

    pub async fn see(self: Arc<Self>, after: u64) -> Sight {
        let mut news = self.shows.subscribe();
        let watching = Watching::start(self);
        let is_new =
            |shows: &Shows| shows.is_closed || shows.at != after && shows.picture.is_some();
        let shows = tokio::time::timeout(ANSWERS_WITHIN, news.wait_for(is_new)).await;
        let Ok(Ok(shows)) = shows.map(|shows| shows.map(|shows| shows.clone())) else {
            return Sight {
                at: after,
                is_open: true,
                picture: None,
            };
        };
        if shows.is_closed {
            return Sight::default();
        }
        watching.0.tell(Ours::Next);
        Sight {
            at: shows.at,
            is_open: true,
            picture: shows.picture.as_deref().cloned(),
        }
    }

    pub async fn use_it(&self, inputs: Vec<Input>) -> Result<Option<String>, String> {
        let copies = |input: &Input| matches!(input, Input::Copy { .. });
        let mut copied = inputs.iter().any(copies).then(|| self.copied.subscribe());
        for input in inputs {
            self.send(Does::Input(input))?;
        }
        let Some(copied) = &mut copied else {
            return Ok(None);
        };
        let answered = tokio::time::timeout(COPIES_WITHIN, copied.changed()).await;
        let text = matches!(answered, Ok(Ok(()))).then(|| copied.borrow().clone());
        Ok(text.filter(|text| !text.is_empty()))
    }
}

struct Watching(Arc<Screen>);

impl Watching {
    fn start(screen: Arc<Screen>) -> Self {
        let mut watchers = screen.watchers.lock().unwrap();
        watchers.now += 1;
        watchers.times += 1;
        if !std::mem::replace(&mut watchers.told, true) {
            screen.tell(Ours::Watch);
        }
        drop(watchers);
        Self(screen)
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        let mut watchers = self.0.watchers.lock().unwrap();
        watchers.now -= 1;
        if watchers.now > 0 {
            return;
        }
        let (screen, times) = (Arc::downgrade(&self.0), watchers.times);
        tokio::spawn(async move {
            tokio::time::sleep(STILL_WATCHED).await;
            let Some(screen) = screen.upgrade() else {
                return;
            };
            let mut watchers = screen.watchers.lock().unwrap();
            if watchers.times == times {
                watchers.told = false;
                screen.tell(Ours::Unwatch);
            }
        });
    }
}

async fn serve(stream: UnixStream, all: &All, key: &Key) {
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
            let mut line = serde_json::to_vec(&message).expect("a message is always valid JSON");
            line.push(b'\n');
            if writer.write_all(&line).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        () = writing => {}
        () = read(reader, all, key, &to) => {}
    }
}

async fn read(
    reader: impl tokio::io::AsyncRead + Unpin,
    all: &All,
    key: &Key,
    to: &mpsc::Sender<ToProgram>,
) {
    let mut reader = BufReader::new(reader);
    let mut line = vec![];
    loop {
        line.clear();
        let read = (&mut reader)
            .take(LARGEST)
            .read_until(b'\n', &mut line)
            .await;
        if !matches!(read, Ok(1..)) || line.last() != Some(&b'\n') {
            return;
        }
        match serde_json::from_slice(&line) {
            Ok(FromProgram::Picture {
                screen,
                picture,
                width,
                height,
            }) => {
                let picture = Picture {
                    jpeg: picture,
                    width,
                    height,
                };
                if let Some(screen) = all.of(key, &screen) {
                    screen.shows.send_modify(|shows| {
                        shows.at = next();
                        shows.picture = Some(Arc::new(picture));
                    });
                }
            }
            Ok(FromProgram::Copied { screen, copied }) => {
                if let Some(screen) = all.of(key, &screen) {
                    screen.copied.send_replace(copied);
                }
            }
            Ok(FromProgram::Open { open }) => all.opens(key, to, open),
            Ok(FromProgram::Works(answer)) => match answer.works() {
                Ok(works) => drop(all.works.send((key.1.clone(), works))),
                Err(_) => {
                    tracing::warn!("a screen sent something meh doesn't know");
                    return;
                }
            },
            Err(error) => {
                tracing::warn!("a screen sent something meh can't read: {error}");
                return;
            }
        }
    }
}
