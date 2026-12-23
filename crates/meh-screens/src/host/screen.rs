use super::{
    hands::Hands,
    next,
    program::{About, Does, Ours, ToProgram},
    turns::Turns,
};
use bytes::Bytes as Raw;
use meh_link::{
    api::{AgentIsAt, Frame, InTurn, Input, MouseIs, Picture, Pointed, Said, Shows as Line, Takes},
    pairing::Bytes,
};
use serde::Serialize;
use std::{
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{broadcast, mpsc, watch},
    task::JoinHandle,
    time::{Instant, timeout},
};

const SAYS_WITHIN: Duration = Duration::from_secs(2);
const STILL_WATCHED: Duration = Duration::from_secs(3);
const SIGN_OF_LIFE: Duration = Duration::from_secs(10);
const SIGN: &str = ":\n\n";
const LOOKS_WITHIN: Duration = Duration::from_secs(5);
const CHANGES_WITHIN: Duration = Duration::from_millis(500);
const FRAMES_BEHIND: usize = 8;
const ANSWERS_BEHIND: usize = 32;
const WHOLE_WITHIN: Duration = Duration::from_secs(3);
const KEPT_FOR_LETTING_GO: usize = 16;
const TOO_BUSY: &str = "it's too busy to take that";

#[derive(Clone, Default)]
struct Shows {
    at: u64,
    picture: Option<Raw>,
    still: Option<Arc<Bytes>>,
    is_closed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Asks {
    Copy,
    Point,
    Over,
}

impl Asks {
    fn of(input: &Input) -> Option<Self> {
        match input {
            Input::Copy { .. } => Some(Self::Copy),
            Input::Point { over: true, .. } => Some(Self::Over),
            Input::Point { .. } => Some(Self::Point),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct Answer {
    pub ask: Option<u64>,
    pub to: Asks,
    pub said: Pointed,
}

pub struct Screen {
    id: Arc<str>,
    gives_video: AtomicBool,
    whole_comes_by: Mutex<Option<Instant>>,
    used: AtomicU64,
    shows: watch::Sender<Shows>,
    video: broadcast::Sender<Moment>,
    to: mpsc::Sender<ToProgram>,
    answers: broadcast::Sender<Answer>,
    last_ask: AtomicU64,
    agent: watch::Sender<Option<AgentIsAt>>,
    of_pictures: Mutex<Watchers>,
    of_video: Mutex<Watchers>,
    looks: Mutex<Looks>,
    hands: Mutex<Hands>,
    turns: Turns,
}

#[derive(Default)]
enum Looks {
    #[default]
    No,
    Now,
    OnceMore,
}

#[derive(Clone)]
struct Moment {
    is_whole: bool,
    line: Raw,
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

fn line(shows: &impl Serialize) -> Raw {
    let shows = serde_json::to_string(shows).expect("what a screen shows is always valid JSON");
    format!("data: {shows}\n\n").into()
}

#[derive(Default)]
struct Watchers {
    now: usize,
    times: u64,
    told: bool,
}

impl Screen {
    pub fn new(about: &About, to: mpsc::Sender<ToProgram>) -> Self {
        Self {
            id: about.id.as_str().into(),
            gives_video: about.video.into(),
            whole_comes_by: Mutex::default(),
            used: AtomicU64::default(),
            shows: watch::Sender::default(),
            video: broadcast::Sender::new(FRAMES_BEHIND),
            to,
            answers: broadcast::Sender::new(ANSWERS_BEHIND),
            last_ask: AtomicU64::default(),
            agent: watch::Sender::default(),
            of_pictures: Mutex::default(),
            of_video: Mutex::default(),
            looks: Mutex::default(),
            hands: Mutex::default(),
            turns: Turns::default(),
        }
    }

    pub fn was_used(self: Arc<Self>, tells: impl Fn(Arc<Bytes>) + Send + 'static) {
        let mut looks = self.looks.lock().unwrap();
        if !matches!(*looks, Looks::No) {
            *looks = Looks::OnceMore;
            return;
        }
        *looks = Looks::Now;
        drop(looks);
        tokio::spawn(async move {
            loop {
                if let Some(still) = self.looks_now().await {
                    tells(still);
                }
                let mut looks = self.looks.lock().unwrap();
                if matches!(*looks, Looks::Now) {
                    *looks = Looks::No;
                    return;
                }
                *looks = Looks::Now;
            }
        });
    }

    pub async fn looks_now(self: &Arc<Self>) -> Option<Arc<Bytes>> {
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
        shows.borrow().still.clone()
    }

    pub fn is_now(&self, about: &About) -> bool {
        self.gives_video.store(about.video, Ordering::Relaxed);
        self.agent.send_if_modified(|agent| {
            let is_new = about.agent.is_some() && *agent != about.agent;
            if is_new {
                *agent = about.agent;
            }
            is_new
        });
        self.used.swap(about.used, Ordering::Relaxed) < about.used
    }

    pub fn shows(&self, frame: Frame) {
        let size = (frame.width, frame.height);
        self.hands.lock().unwrap().now_shows(size);
        let (is_whole, line) = (frame.is_whole, line(&frame));
        match frame.picture {
            Picture::H264 => self.films(Moment { is_whole, line }),
            Picture::Still => self.shows.send_modify(|shows| {
                shows.at = next();
                shows.picture = Some(line);
                shows.still = Some(Arc::new(frame.bytes));
            }),
        }
    }

    pub fn says(&self, answer: Answer) {
        let _ = self.answers.send(answer);
    }

    pub fn closes(&self) {
        self.shows.send_modify(|shows| shows.is_closed = true);
    }

    fn tell(&self, ours: Ours) {
        let _ = self.send(Does::Ours(ours), None);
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

    fn send(&self, does: Does, ask: Option<u64>) -> Result<(), String> {
        let screen = self.id.clone();
        let sent = self.to.try_send(ToProgram { screen, ask, does });
        sent.map_err(|_| TOO_BUSY.to_owned())
    }

    pub fn follow_lines(self: Arc<Self>, takes: Takes) -> (mpsc::Receiver<Raw>, Sending) {
        let (out, lines) = mpsc::channel(1);
        let sending = tokio::spawn(async move {
            let mut shows = self.shows.subscribe();
            let closes = async {
                let _ = shows.wait_for(|shows| shows.is_closed).await.map(drop);
            };
            let sends = async {
                match takes.video && self.gives_video.load(Ordering::Relaxed) {
                    true => self.sends_video(&out, takes).await,
                    false => self.sends_pictures(&out, takes).await,
                }
            };
            tokio::select! {
                () = closes => {}
                () = sends => {}
            }
        });
        (lines, Sending(sending))
    }

    async fn sends_pictures(self: &Arc<Self>, out: &mpsc::Sender<Raw>, takes: Takes) {
        let (mut news, mut at) = (self.shows.subscribe(), 0);
        let mut agent = Agent::of(self, takes);
        let _watching = Watching::start(self.clone(), false);
        loop {
            let is_new = |shows: &Shows| shows.at != at && shows.picture.is_some();
            let next = async { news.wait_for(is_new).await.map(|shows| shows.clone()) };
            let next = async {
                tokio::select! {
                    line = agent.moves() => Err(line),
                    next = next => Ok(next),
                }
            };
            let next = match timeout(SIGN_OF_LIFE, next).await {
                Ok(Ok(Ok(shows))) => Some(shows),
                Ok(Ok(Err(_))) => return,
                Ok(Err(line)) => match out.send(line).await {
                    Ok(()) => continue,
                    Err(_) => return,
                },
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

    async fn sends_video(self: &Arc<Self>, out: &mpsc::Sender<Raw>, takes: Takes) {
        let mut moments = self.video.subscribe();
        let mut agent = Agent::of(self, takes);
        let watching = Watching::start(self.clone(), true);
        if watching.joined {
            self.asks_for_whole();
        }
        let mut waits_for_whole = true;
        loop {
            let next = async {
                tokio::select! {
                    line = agent.moves() => Err(line),
                    next = moments.recv() => Ok(next),
                }
            };
            let line = match timeout(SIGN_OF_LIFE, next).await {
                Ok(Err(line)) => line,
                Ok(Ok(Ok(moment))) if waits_for_whole && !moment.is_whole => {
                    self.asks_for_whole();
                    continue;
                }
                Ok(Ok(Ok(moment))) => {
                    waits_for_whole = false;
                    moment.line
                }
                Ok(Ok(Err(broadcast::error::RecvError::Lagged(_)))) => {
                    waits_for_whole = true;
                    self.asks_for_whole();
                    continue;
                }
                Ok(Ok(Err(broadcast::error::RecvError::Closed))) => return,
                Err(_) => Raw::from_static(SIGN.as_bytes()),
            };
            if out.send(line).await.is_err() {
                return;
            }
        }
    }

    pub async fn uses(
        &self,
        inputs: Vec<Input>,
        in_turn: Option<InTurn>,
    ) -> Result<Option<Said>, String> {
        let asks: Vec<_> = inputs.iter().filter_map(Asks::of).collect();
        let takes_a_box = |input: &Input| matches!(input, Input::Point { boxed: true, .. });
        let takes_a_box = inputs.iter().any(takes_a_box);
        let mut answers = self.answers.subscribe();
        let ask = (!asks.is_empty()).then(|| self.last_ask.fetch_add(1, Ordering::Relaxed) + 1);
        let does = || {
            let mut inputs = inputs.into_iter();
            inputs.try_for_each(|input| self.does(input, ask))
        };
        let done = match in_turn {
            Some(turn) => self.turns.once(turn, does).await,
            None => Some(does()),
        };
        let Some(done) = done else {
            return Ok(None);
        };
        done?;
        if ask.is_none() {
            return Ok(None);
        }
        let is_ours = |answer: &Answer| match answer.ask {
            Some(_) => answer.ask == ask,
            None => asks.contains(&answer.to),
        };
        let answered = async {
            loop {
                match answers.recv().await {
                    Ok(answer) if is_ours(&answer) => return Some(answer.said),
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        };
        let said = timeout(SAYS_WITHIN, answered).await.ok().flatten();
        let said = said.filter(|pointed| !pointed.said.is_empty());
        Ok(said.map(|pointed| match takes_a_box {
            true => Said::Pointed(pointed),
            false => Said::Words(pointed.said),
        }))
    }

    fn does(&self, input: Input, ask: Option<u64>) -> Result<(), String> {
        let ask = Asks::of(&input).and(ask);
        let lets_go = matches!(&input, Input::Mouse { is, .. } if *is == MouseIs::Up);
        if !lets_go && self.to.capacity() <= KEPT_FOR_LETTING_GO {
            return Err(TOO_BUSY.to_owned());
        }
        let lands = self.hands.lock().unwrap().as_it_lands(input);
        lands.map_or(Ok(()), |input| self.send(Does::Input(input), ask))
    }

    fn is_left_alone(&self) {
        let is_watched = [true, false].map(|video| self.watchers(video).now > 0);
        if is_watched == [false, false] {
            let held = self.hands.lock().unwrap().let_go();
            for up in held {
                let _ = self.send(Does::Input(up), None);
            }
        }
    }
}

struct Agent(Option<watch::Receiver<Option<AgentIsAt>>>);

impl Agent {
    fn of(screen: &Screen, takes: Takes) -> Self {
        let news = takes.agent.then(|| screen.agent.subscribe());
        Self(news.map(|mut news| {
            news.mark_changed();
            news
        }))
    }

    async fn moves(&mut self) -> Raw {
        while let Some(news) = &mut self.0 {
            if news.changed().await.is_err() {
                break;
            }
            if let Some(agent) = *news.borrow_and_update() {
                return line(&Line::Agent { agent });
            }
        }
        std::future::pending().await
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
            if watchers.times != times {
                return;
            }
            watchers.told = false;
            screen.tell(Ours::Unwatch { video });
            drop(watchers);
            screen.is_left_alone();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::MOST_WAITING;
    use meh_link::api::{Area, Held, MouseButton};
    use meh_proto::json_lines;

    const VIDEO: Takes = Takes {
        video: true,
        agent: false,
    };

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
            .map(|_| filmed.screen.clone().follow_lines(VIDEO))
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
        let (_lines, _sending) = filmed.screen.clone().follow_lines(VIDEO);
        assert_eq!(filmed.was_told().await, ["watch"]);
        filmed.shows(false, "part");
        assert!(filmed.was_told().await.is_empty());
        meh_testing::lives_through(WHOLE_WITHIN).await;
        filmed.shows(false, "part");
        filmed.shows(false, "part");
        assert_eq!(filmed.was_told().await, ["whole"]);
    }

    fn mouse(is: MouseIs, on: Option<(u32, u32)>) -> Input {
        Input::Mouse {
            is,
            x: 9.,
            y: 9.,
            button: Some(MouseButton::Left),
            clicks: 1,
            held: Held::default(),
            on,
        }
    }

    #[tokio::test]
    async fn who_leaves_with_a_button_down_lets_go_of_it() {
        let mut filmed = Filmed::new();
        let watching = filmed.screen.clone().follow_lines(VIDEO);
        assert_eq!(filmed.was_told().await, ["watch"]);
        let down = vec![mouse(MouseIs::Down, None)];
        filmed.screen.uses(down, None).await.unwrap();
        assert_eq!(filmed.was_told().await, ["mouse"]);
        drop(watching);
        meh_testing::lives_through(STILL_WATCHED).await;
        assert_eq!(filmed.was_told().await, ["unwatch", "mouse"]);
    }

    #[tokio::test]
    async fn a_busy_program_still_hears_a_button_go_up() {
        let mut filmed = Filmed::new();
        let does = async |input| filmed.screen.uses(vec![input], None).await;
        does(mouse(MouseIs::Down, None)).await.unwrap();
        let typed = Input::Text { text: "a".into() };
        while does(typed.clone()).await.is_ok() {}
        does(mouse(MouseIs::Up, None)).await.unwrap();
        assert_eq!(filmed.was_told().await.last().unwrap(), "mouse");
    }

    #[tokio::test]
    async fn copying_holds_up_nothing_that_comes_after_it() {
        let mut filmed = Filmed::new();
        let screen = filmed.screen.clone();
        let turn = |number| Some(InTurn { viewer: 1, number });
        let copies = tokio::spawn(async move {
            let copy = Input::Copy { cut: false };
            screen.uses(vec![copy], turn(1)).await
        });
        assert_eq!(filmed.was_told().await, ["copy"]);
        let typed = Input::Text { text: "a".into() };
        filmed.screen.uses(vec![typed], turn(2)).await.unwrap();
        assert_eq!(filmed.was_told().await, ["text"]);
        filmed.screen.says(answer(None, Asks::Copy, "words"));
        let copied = copies.await.unwrap().unwrap();
        assert_eq!(copied, Some(Said::Words("words".into())));
    }

    fn answer(ask: Option<u64>, to: Asks, said: &str) -> Answer {
        let said = Pointed {
            said: said.into(),
            area: Some(Area::default()),
            ..Pointed::default()
        };
        Answer { ask, to, said }
    }

    #[tokio::test]
    async fn each_who_asks_gets_their_own_answer() {
        let mut filmed = Filmed::new();
        let asks = |over, boxed| {
            let screen = filmed.screen.clone();
            tokio::spawn(async move {
                let point = Input::Point {
                    x: 1.,
                    y: 1.,
                    clicks: 0,
                    over,
                    boxed,
                };
                screen.uses(vec![point], None).await.unwrap()
            })
        };
        let over = asks(true, true);
        meh_testing::comes_to_rest().await;
        let click = asks(false, false);
        meh_testing::comes_to_rest().await;
        let told: Vec<_> = std::iter::from_fn(|| filmed.told.try_recv().ok()).collect();
        assert_eq!(
            told.iter().map(|it| it.ask).collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );

        let says = |ask, said| filmed.screen.says(answer(Some(ask), Asks::Point, said));
        says(2, "clicked");
        says(1, "hovered");
        assert_eq!(click.await.unwrap(), Some(Said::Words("clicked".into())));
        let hovered = over.await.unwrap().unwrap();
        assert_eq!(hovered.clone().pointed().said, "hovered");
        assert!(hovered.pointed().area.is_some());
    }

    #[tokio::test]
    async fn who_comes_later_still_sees_where_the_agent_is_if_they_take_it() {
        let filmed = Filmed::new();
        let at = |x: u32| {
            let about = format!(r#"{{"id":"a","title":"a","agent":{{"x":{x},"y":2}}}}"#);
            filmed
                .screen
                .is_now(&json_lines::read(about.as_bytes()).unwrap());
        };
        at(1);
        let follows = |agent| {
            let screen = filmed.screen.clone();
            screen.follow_lines(Takes {
                video: false,
                agent,
            })
        };
        let (mut without, _sending) = follows(false);
        let (mut with, _sending_too) = follows(true);
        let first = with.recv().await.unwrap();
        assert_eq!(
            first,
            "data: {\"agent\":{\"x\":1.0,\"y\":2.0,\"clicks\":0}}\n\n"
        );
        at(3);
        assert!(
            with.recv()
                .await
                .unwrap()
                .starts_with(b"data: {\"agent\":{\"x\":3.0")
        );
        meh_testing::comes_to_rest().await;
        assert!(without.try_recv().is_err());
    }
}
