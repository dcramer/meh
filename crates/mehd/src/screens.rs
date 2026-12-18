use meh_link::{
    api::{Input, Picture, Sight},
    pairing::Bytes,
};
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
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
const MOST_WAITING: usize = 256;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);
const COPIES_WITHIN: Duration = Duration::from_secs(2);
const STILL_WATCHED: Duration = Duration::from_secs(3);
const ENDS_WITH: &str = ".screen";

static LAST: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize)]
#[serde(untagged)]
enum FromProgram {
    Picture {
        picture: Bytes,
        width: u32,
        height: u32,
    },
    Copied {
        copied: String,
    },
    Says {
        says: Option<String>,
    },
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum ToProgram {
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
    says: Option<String>,
}

struct Screen {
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

type All = Arc<Mutex<HashMap<Key, Arc<Screen>>>>;

pub struct Screens {
    all: All,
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

struct Leaves {
    all: All,
    key: Key,
    screen: Weak<Screen>,
}

impl Drop for Leaves {
    fn drop(&mut self) {
        let mut all = self.all.lock().unwrap();
        let is_it = |held: &Arc<Screen>| self.screen.ptr_eq(&Arc::downgrade(held));
        if all.get(&self.key).is_some_and(is_it) {
            all.remove(&self.key);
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
        Self {
            all: All::default(),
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

    fn of(&self, thread: ThreadId, by: &str) -> Option<Arc<Screen>> {
        let all = self.all.lock().unwrap();
        all.get(&(thread, by.to_owned())).cloned()
    }

    pub fn says(&self, thread: ThreadId, by: &str) -> Option<String> {
        let screen = self.of(thread, by)?;
        let shows = screen.shows.borrow();
        shows.says.clone()
    }

    pub async fn see(&self, thread: ThreadId, by: &str, after: u64) -> Sight {
        let Some(screen) = self.of(thread, by) else {
            return Sight::default();
        };
        let mut news = screen.shows.subscribe();
        let (gone, watching) = (screen.to.clone(), Watching::start(screen));
        let is_new =
            |shows: &Shows| shows.says.is_none() || shows.at != after && shows.picture.is_some();
        let shows = tokio::select! {
            shows = news.wait_for(is_new) => shows.ok().map(|shows| shows.clone()),
            () = gone.closed() => return Sight::default(),
            () = tokio::time::sleep(ANSWERS_WITHIN) => None,
        };
        let Some(shows) = shows else {
            return Sight {
                at: after,
                is_open: true,
                picture: None,
            };
        };
        if shows.says.is_none() {
            return Sight::default();
        }
        watching.0.tell(Ours::Next);
        Sight {
            at: shows.at,
            is_open: true,
            picture: shows.picture.as_deref().cloned(),
        }
    }

    pub async fn use_it(
        &self,
        thread: ThreadId,
        by: &str,
        inputs: Vec<Input>,
    ) -> Result<Option<String>, String> {
        let screen = self.of(thread, by).ok_or("that closed")?;
        let copies = |input: &Input| matches!(input, Input::Copy { .. });
        let mut copied = inputs.iter().any(copies).then(|| screen.copied.subscribe());
        for input in inputs {
            let sent = screen.to.try_send(ToProgram::Input(input));
            sent.map_err(|_| "it's too busy to take that")?;
        }
        let Some(copied) = &mut copied else {
            return Ok(None);
        };
        let answered = tokio::time::timeout(COPIES_WITHIN, copied.changed()).await;
        let text = matches!(answered, Ok(Ok(()))).then(|| copied.borrow().clone());
        Ok(text.filter(|text| !text.is_empty()))
    }
}

impl Screen {
    fn tell(&self, ours: Ours) {
        let _ = self.to.try_send(ToProgram::Ours(ours));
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
    let screen = Arc::new(Screen {
        shows: watch::Sender::default(),
        to,
        copied: watch::Sender::default(),
        watchers: Mutex::default(),
    });
    let _leaves = Leaves {
        all: all.clone(),
        key: key.clone(),
        screen: Arc::downgrade(&screen),
    };
    all.lock().unwrap().insert(key.clone(), screen.clone());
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
        () = read(reader, &screen) => {}
    }
}

async fn read(reader: impl tokio::io::AsyncRead + Unpin, screen: &Screen) {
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
                picture,
                width,
                height,
            }) => {
                let picture = Picture {
                    jpeg: picture,
                    width,
                    height,
                };
                screen.shows.send_modify(|shows| {
                    shows.at = LAST.fetch_add(1, Ordering::Relaxed) + 1;
                    shows.picture = Some(Arc::new(picture));
                });
            }
            Ok(FromProgram::Copied { copied }) => {
                screen.copied.send_replace(copied);
            }
            Ok(FromProgram::Says { says }) => {
                let says = says.map(|says| says.chars().take(LONGEST_WORDS).collect());
                screen.shows.send_modify(|shows| {
                    if says.is_none() {
                        shows.picture = None;
                    }
                    shows.says = says;
                });
            }
            Err(error) => {
                tracing::warn!("a screen sent something meh can't read: {error}");
                return;
            }
        }
    }
}
