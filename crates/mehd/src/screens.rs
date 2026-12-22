use crate::{json_lines, now_ms};
use axum::body::{Body, Bytes as Raw};
use meh_link::{
    api::{Button, Choice, Frame, Input, OnScreen, Open, Picture},
    pairing::Bytes,
};
use meh_proto::{
    extension::{Answer, Works},
    id::ThreadId,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    convert::Infallible,
    io,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    pin::Pin,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::{broadcast, mpsc, watch},
    task::JoinHandle,
    time::{Instant, timeout},
};

pub const SCREEN: &str = "MEH_SCREEN";
const LARGEST: u64 = 8 * 1024 * 1024;
const LONGEST_WORDS: usize = 200;
const MOST_OPEN: usize = 32;
const MOST_WAITING: usize = 256;
const MOST_BUTTONS: usize = 8;
const MOST_CHOICES: usize = 100;
const LONGEST_ADDRESS: usize = 4000;
const LONGEST_SAID: usize = 4000;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);
const SAYS_WITHIN: Duration = Duration::from_secs(2);
const STILL_WATCHED: Duration = Duration::from_secs(3);
const SIGN_OF_LIFE: Duration = Duration::from_secs(10);
const SIGN: &str = ":\n\n";
const LOOKS_WITHIN: Duration = Duration::from_secs(5);
const CHANGES_WITHIN: Duration = Duration::from_millis(500);
const FRAMES_BEHIND: usize = 8;
const WHOLE_WITHIN: Duration = Duration::from_secs(3);
const ENDS_WITH: &str = ".s";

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
    Video {
        screen: String,
        video: Bytes,
        #[serde(default)]
        whole: bool,
        width: u32,
        height: u32,
    },
    Copied {
        screen: String,
        copied: String,
    },
    Pointed {
        screen: String,
        pointed: String,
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
    #[serde(default)]
    video: bool,
    #[serde(default)]
    looks: bool,
    #[serde(default)]
    used: u64,
}

fn up_to(most: usize, words: &str) -> String {
    words.chars().take(most).collect()
}

impl About {
    fn on_screen(self, by: &str) -> OnScreen {
        let short = |words: String| up_to(LONGEST_WORDS, &words);
        let said = |say: Option<String>| say.map(|say| up_to(LONGEST_SAID, &say));
        let choices = |all: Vec<Choice>| {
            let all = all.into_iter().take(MOST_CHOICES);
            let all = all.map(|choice| Choice {
                say: said(choice.say),
                ..choice
            });
            all.collect()
        };
        let buttons = self.buttons.into_iter().take(MOST_BUTTONS);
        let buttons = buttons.map(|button| Button {
            name: short(button.name),
            icon: short(button.icon),
            choices: choices(button.choices),
            say: said(button.say),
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
            looks: self.looks,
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
    Watch {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        video: bool,
    },
    Unwatch {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        video: bool,
    },
    Next,
    Whole,
}

#[derive(Clone, Default)]
struct Shows {
    at: u64,
    picture: Option<Raw>,
    jpeg: Option<Arc<Bytes>>,
    is_closed: bool,
}

pub struct Screen {
    id: Arc<str>,
    gives_video: AtomicBool,
    whole_comes_by: Mutex<Option<Instant>>,
    used: AtomicU64,
    shows: watch::Sender<Shows>,
    video: broadcast::Sender<Moment>,
    to: mpsc::Sender<ToProgram>,
    said: watch::Sender<String>,
    of_pictures: Mutex<Watchers>,
    of_video: Mutex<Watchers>,
    looks: Mutex<Looks>,
}

#[derive(Default)]
enum Looks {
    #[default]
    No,
    Now,
    OnceMore,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Used {
    pub thread: ThreadId,
    pub screen: OnScreen,
    pub jpeg: Bytes,
}

#[derive(Clone)]
struct Moment {
    is_whole: bool,
    line: Raw,
}

pub struct Followed {
    pub body: Body,
    pub _sending: Sending,
}

impl Followed {
    pub fn from_lines(lines: mpsc::Receiver<Raw>, sending: Sending) -> Self {
        Self {
            body: Body::from_stream(Lines(lines)),
            _sending: sending,
        }
    }
}

pub struct Sending(JoinHandle<()>);

impl Sending {
    pub fn new(handle: JoinHandle<()>) -> Self {
        Self(handle)
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Lines(mpsc::Receiver<Raw>);

impl futures_core::Stream for Lines {
    type Item = Result<Raw, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(context).map(|line| line.map(Ok))
    }
}

fn line(frame: &Frame) -> Raw {
    let frame = serde_json::to_string(frame).expect("a frame is always valid JSON");
    format!("data: {frame}\n\n").into()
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
            screen.gives_video.store(it.video, Ordering::Relaxed);
            if screen.used.swap(it.used, Ordering::Relaxed) < it.used {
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
        let Some((mut screen, its)) = self.of(key, id) else {
            return;
        };
        let mut looks = its.looks.lock().unwrap();
        if !matches!(*looks, Looks::No) {
            *looks = Looks::OnceMore;
            return;
        }
        *looks = Looks::Now;
        drop(looks);
        let (all, key, id) = (self.clone(), key.clone(), id.to_owned());
        tokio::spawn(async move {
            loop {
                if let Some(jpeg) = its.looks_now().await {
                    if let Some((now, _)) = all.of(&key, &id) {
                        screen = now;
                    }
                    if let Some(on_used) = &all.on_used {
                        on_used(Used {
                            thread: key.0,
                            screen: screen.clone(),
                            jpeg: Arc::unwrap_or_clone(jpeg),
                        });
                    }
                }
                let mut looks = its.looks.lock().unwrap();
                if matches!(*looks, Looks::Now) {
                    *looks = Looks::No;
                    return;
                }
                *looks = Looks::Now;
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
    pub fn new_with_prefix(
        folder: PathBuf,
        prefix: String,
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
            next_socket: AtomicU64::new(0),
        }
    }

    pub fn listen(&self, thread: ThreadId, by: &str) -> io::Result<Listening> {
        std::fs::create_dir_all(&self.folder)?;
        std::fs::set_permissions(&self.folder, std::fs::Permissions::from_mode(0o700))?;
        let number = self.next_socket.fetch_add(1, Ordering::Relaxed) + 1;
        let name = format!("{}{number:x}{ENDS_WITH}", self.prefix);
        let at = self.folder.join(name);
        let listener = crate::door::bind_unix(&at)?;
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o600))?;
        let (all, key) = (self.all.clone(), (thread, by.to_owned()));
        let accepting = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                serve(stream, &all, &key).await;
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

    pub fn of(&self, thread: ThreadId, by: &str, id: &str) -> Option<Arc<Screen>> {
        let (_, screen) = self.all.of(&(thread, by.to_owned()), id)?;
        Some(screen)
    }

    pub async fn open(&self, thread: ThreadId, after: u64) -> Open {
        let mut news = self.all.news.subscribe();
        let is_new = |_: &()| self.all.open(thread).at != after;
        let _ = tokio::time::timeout(ANSWERS_WITHIN, news.wait_for(is_new)).await;
        self.all.open(thread)
    }
}

impl Screen {
    fn new(about: &About, to: mpsc::Sender<ToProgram>) -> Self {
        Self {
            id: about.id.as_str().into(),
            gives_video: about.video.into(),
            whole_comes_by: Mutex::default(),
            used: AtomicU64::default(),
            shows: watch::Sender::default(),
            video: broadcast::Sender::new(FRAMES_BEHIND),
            to,
            said: watch::Sender::default(),
            of_pictures: Mutex::default(),
            of_video: Mutex::default(),
            looks: Mutex::default(),
        }
    }

    async fn looks_now(self: &Arc<Self>) -> Option<Arc<Bytes>> {
        let mut shows = self.shows.subscribe();
        let last = shows.borrow().at;
        let watching = Watching::start(self.clone(), false);
        let within = match watching.joined {
            true => CHANGES_WITHIN,
            false => LOOKS_WITHIN,
        };
        if watching.joined {
            self.tell(Ours::Next);
        }
        let is_new = |shows: &Shows| shows.is_closed || shows.at != last;
        let _ = timeout(within, shows.wait_for(is_new)).await;
        shows.borrow().jpeg.clone()
    }

    fn closes(&self) {
        self.shows.send_modify(|shows| shows.is_closed = true);
    }

    fn tell(&self, ours: Ours) {
        let _ = self.send(Does::Ours(ours));
    }

    fn asks_for_whole(&self) {
        let mut comes_by = self.whole_comes_by.lock().unwrap();
        let now = Instant::now();
        if comes_by.is_none_or(|by| by <= now) {
            *comes_by = Some(now + WHOLE_WITHIN);
            self.tell(Ours::Whole);
        }
    }

    fn films(&self, moment: Moment) {
        if moment.is_whole {
            *self.whole_comes_by.lock().unwrap() = None;
        }
        let _ = self.video.send(moment);
    }

    fn send(&self, does: Does) -> Result<(), String> {
        let screen = self.id.clone();
        let sent = self.to.try_send(ToProgram { screen, does });
        sent.map_err(|_| "it's too busy to take that".to_owned())
    }

    pub fn follow_lines(self: Arc<Self>, takes_video: bool) -> (mpsc::Receiver<Raw>, Sending) {
        let (out, lines) = mpsc::channel(1);
        let sending = tokio::spawn(async move {
            let mut shows = self.shows.subscribe();
            let closes = async {
                let _ = shows.wait_for(|shows| shows.is_closed).await.map(drop);
            };
            let sends = async {
                match takes_video && self.gives_video.load(Ordering::Relaxed) {
                    true => self.sends_video(&out).await,
                    false => self.sends_pictures(&out).await,
                }
            };
            tokio::select! {
                () = closes => {}
                () = sends => {}
            }
        });
        (lines, Sending(sending))
    }

    async fn sends_pictures(self: &Arc<Self>, out: &mpsc::Sender<Raw>) {
        let (mut news, mut at) = (self.shows.subscribe(), 0);
        let _watching = Watching::start(self.clone(), false);
        loop {
            let is_new = |shows: &Shows| shows.at != at && shows.picture.is_some();
            let next = async { news.wait_for(is_new).await.map(|shows| shows.clone()) };
            let next = match timeout(SIGN_OF_LIFE, next).await {
                Ok(Ok(shows)) => Some(shows),
                Ok(Err(_)) => return,
                Err(_) => None,
            };
            let picture = next.and_then(|shows| {
                at = shows.at;
                shows.picture
            });
            let is_a_picture = picture.is_some();
            let line = picture.unwrap_or_else(|| Raw::from_static(SIGN.as_bytes()));
            if out.send(line).await.is_err() {
                return;
            }
            if is_a_picture {
                self.tell(Ours::Next);
            }
        }
    }

    async fn sends_video(self: &Arc<Self>, out: &mpsc::Sender<Raw>) {
        let mut moments = self.video.subscribe();
        let watching = Watching::start(self.clone(), true);
        if watching.joined {
            self.asks_for_whole();
        }
        let mut waits_for_whole = true;
        loop {
            let line = match timeout(SIGN_OF_LIFE, moments.recv()).await {
                Ok(Ok(moment)) if waits_for_whole && !moment.is_whole => {
                    self.asks_for_whole();
                    continue;
                }
                Ok(Ok(moment)) => {
                    waits_for_whole = false;
                    moment.line
                }
                Ok(Err(broadcast::error::RecvError::Lagged(_))) => {
                    waits_for_whole = true;
                    self.asks_for_whole();
                    continue;
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => return,
                Err(_) => Raw::from_static(SIGN.as_bytes()),
            };
            if out.send(line).await.is_err() {
                return;
            }
        }
    }

    pub async fn use_it(&self, inputs: Vec<Input>) -> Result<Option<String>, String> {
        let asks = |input: &Input| matches!(input, Input::Copy { .. } | Input::Point { .. });
        let mut said = inputs.iter().any(asks).then(|| self.said.subscribe());
        for input in inputs {
            self.send(Does::Input(input))?;
        }
        let Some(said) = &mut said else {
            return Ok(None);
        };
        let answered = tokio::time::timeout(SAYS_WITHIN, said.changed()).await;
        let text = matches!(answered, Ok(Ok(()))).then(|| said.borrow().clone());
        Ok(text.filter(|text| !text.is_empty()))
    }
}

struct Watching {
    screen: Arc<Screen>,
    video: bool,
    joined: bool,
}

impl Screen {
    fn watchers(&self, video: bool) -> MutexGuard<'_, Watchers> {
        let watchers = match video {
            true => &self.of_video,
            false => &self.of_pictures,
        };
        watchers.lock().unwrap()
    }
}

impl Watching {
    fn start(screen: Arc<Screen>, video: bool) -> Self {
        let mut watchers = screen.watchers(video);
        watchers.now += 1;
        watchers.times += 1;
        let joined = std::mem::replace(&mut watchers.told, true);
        if !joined {
            if video {
                *screen.whole_comes_by.lock().unwrap() = Some(Instant::now() + WHOLE_WITHIN);
            }
            screen.tell(Ours::Watch { video });
        }
        drop(watchers);
        Self {
            screen,
            video,
            joined,
        }
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        let video = self.video;
        let mut watchers = self.screen.watchers(video);
        watchers.now -= 1;
        if watchers.now > 0 {
            return;
        }
        let (screen, times) = (Arc::downgrade(&self.screen), watchers.times);
        tokio::spawn(async move {
            tokio::time::sleep(STILL_WATCHED).await;
            let Some(screen) = screen.upgrade() else {
                return;
            };
            let mut watchers = screen.watchers(video);
            if watchers.times == times {
                watchers.told = false;
                screen.tell(Ours::Unwatch { video });
            }
        });
    }
}

async fn serve(stream: UnixStream, all: &Arc<All>, key: &Key) {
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
        () = read(reader, all, key, &to) => {}
    }
}

async fn read(
    reader: impl tokio::io::AsyncRead + Unpin,
    all: &Arc<All>,
    key: &Key,
    to: &mpsc::Sender<ToProgram>,
) {
    let mut reader = BufReader::new(reader);
    let mut told = vec![];
    loop {
        told.clear();
        let read = (&mut reader)
            .take(LARGEST)
            .read_until(b'\n', &mut told)
            .await;
        if !matches!(read, Ok(1..)) || told.last() != Some(&b'\n') {
            return;
        }
        match json_lines::read(&told) {
            Ok(FromProgram::Picture {
                screen,
                picture,
                width,
                height,
            }) => {
                let frame = Frame {
                    picture: Picture::Jpeg,
                    is_whole: true,
                    bytes: picture,
                    width,
                    height,
                };
                if let Some((_, screen)) = all.of(key, &screen) {
                    screen.shows.send_modify(|shows| {
                        shows.at = next();
                        shows.picture = Some(line(&frame));
                        shows.jpeg = Some(Arc::new(frame.bytes));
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
                let line = line(&Frame {
                    picture: Picture::H264,
                    is_whole,
                    bytes: video,
                    width,
                    height,
                });
                if let Some((_, screen)) = all.of(key, &screen) {
                    screen.films(Moment { is_whole, line });
                }
            }
            Ok(FromProgram::Copied { screen, copied }) => {
                if let Some((_, screen)) = all.of(key, &screen) {
                    screen.said.send_replace(copied);
                }
            }
            Ok(FromProgram::Pointed { screen, pointed }) => {
                if let Some((_, screen)) = all.of(key, &screen) {
                    screen.said.send_replace(up_to(LONGEST_SAID, &pointed));
                }
            }
            Ok(FromProgram::Open { open }) => all.opens(key, to, open),
            Ok(FromProgram::Works(answer)) => match answer.works() {
                Ok(works) => {
                    if let Some(on_works) = &all.on_works {
                        on_works(key.1.clone(), works);
                    }
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Filmed {
        screen: Arc<Screen>,
        told: mpsc::Receiver<ToProgram>,
    }

    impl Filmed {
        fn new() -> Self {
            let (to, told) = mpsc::channel(MOST_WAITING);
            let about = json_lines::read(br#"{"id":"a","title":"a","video":true}"#).unwrap();
            let screen = Arc::new(Screen::new(&about, to));
            Self { screen, told }
        }

        fn shows(&self, is_whole: bool, line: &'static str) {
            let line = Raw::from_static(line.as_bytes());
            self.screen.films(Moment { is_whole, line });
        }

        async fn was_told(&mut self) -> Vec<String> {
            meh_testing::comes_to_rest().await;
            let told = std::iter::from_fn(|| self.told.try_recv().ok());
            told.map(|it| {
                serde_json::to_value(it).unwrap()["do"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
        }
    }

    #[tokio::test]
    async fn who_fell_behind_shares_one_whole_picture() {
        let mut filmed = Filmed::new();
        let mut all: Vec<_> = (0..3)
            .map(|_| filmed.screen.clone().follow_lines(true))
            .collect();
        assert_eq!(filmed.was_told().await, ["watch"]);
        filmed.shows(true, "whole");
        for (lines, _) in &mut all {
            assert_eq!(lines.recv().await.unwrap(), "whole");
        }

        for _ in 0..FRAMES_BEHIND * 4 {
            filmed.shows(false, "part");
        }
        assert_eq!(filmed.was_told().await, ["whole"]);
        filmed.shows(true, "again");
        for (lines, _) in &mut all {
            while lines.recv().await.unwrap() != "again" {}
        }
        assert!(filmed.was_told().await.is_empty());
    }

    #[tokio::test]
    async fn a_whole_picture_that_never_came_is_asked_for_again() {
        let mut filmed = Filmed::new();
        let (_lines, _sending) = filmed.screen.clone().follow_lines(true);
        assert_eq!(filmed.was_told().await, ["watch"]);
        filmed.shows(false, "part");
        assert!(filmed.was_told().await.is_empty());
        meh_testing::lives_through(WHOLE_WITHIN).await;
        filmed.shows(false, "part");
        filmed.shows(false, "part");
        assert_eq!(filmed.was_told().await, ["whole"]);
    }
}
