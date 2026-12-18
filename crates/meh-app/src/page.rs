use crate::{
    fence,
    opening::{Opening, Screen},
    web::Web,
};
use gpui_kit::*;
use meh_client::{
    copies::{Copies, Copy, OLDER_TURNS},
    frames,
    holds::Held,
    link::{Following, Link, Since},
    prefs::Place,
    sending::Sending,
    subthreads,
    tabs::Things,
};
use meh_link::api::{SuggestionAct, ThreadNews, TurnPage};
use meh_proto::{
    content::{Block, Data},
    event::{Event, EventKind},
    id::{BlobId, MessageId, QuestionId, SuggestionId, ThreadId, WaitId},
    pr::PrCard,
    thread::Summary,
};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::Span;
use wry::{RequestAsyncResponder, http::Response};

const DRAW: &str = "draw";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRef {
    pub seq: u64,
    pub index: usize,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "call", rename_all = "camelCase")]
pub enum Said {
    Answer {
        question: QuestionId,
        text: String,
    },
    OpenPanel {
        name: String,
        detail: String,
    },
    OpenLink {
        url: String,
    },
    DontResume,
    Resume,
    SignIn,
    EditMessage {
        message: MessageId,
        text: String,
    },
    RemoveMessage {
        message: MessageId,
    },
    MoveMessage {
        message: MessageId,
        before: Option<MessageId>,
    },
    StopAndSend,
    CancelWait {
        wait: WaitId,
    },
    Suggestion {
        suggestion: SuggestionId,
        act: SuggestionAct,
    },
    UpdateNow,
    StartAnyway,
    StopTask {
        task: String,
    },
    Broke {
        kind: String,
        error: String,
        stack: String,
    },
    AskToFix {
        seq: u64,
    },
    Copy {
        text: String,
    },
    CopyBlock {
        block: BlockRef,
    },
    SaveBlock {
        block: BlockRef,
    },
    NeedEvents {
        after: u64,
    },
    NeedStep {
        seq: u64,
    },
    NeedTurn {
        seq: u64,
    },
    Drawn {
        script: f64,
    },
    Place {
        place: Option<Place>,
    },
    Key {
        key: String,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    },
    Released {
        key: String,
    },
    Closable {
        on: bool,
    },
    Queues {
        on: bool,
    },
    State {
        text: String,
    },
    System {
        #[serde(rename = "lessMotion")]
        less_motion: bool,
    },
    Pressed,
    Entered,
    Dragged,
    App {
        id: u64,
        block: BlockRef,
        method: String,
        params: Value,
    },
}

enum Posted {
    Ready,
    Said(ThreadId, Said),
}

type Unsent = BTreeMap<BlobId, (String, Vec<u8>)>;

#[derive(Default)]
struct Served {
    copies: Copies,
    link: Option<Link>,
    thread: Option<ThreadId>,
    copy: Option<Copy>,
    only: Option<Event>,
    unsent: Unsent,
}

impl Served {
    fn events(&self) -> &[Event] {
        match (&self.only, &self.copy) {
            (Some(only), _) => std::slice::from_ref(only),
            (None, Some(copy)) => &copy.events,
            (None, None) => &[],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadsPr {
    pub thread: ThreadId,
    pub card: Option<PrCard>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Subthreads {
    pub of: ThreadId,
    pub now: BTreeMap<ThreadId, subthreads::Now>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HeldThread {
    pub thread: ThreadId,
    pub held: Option<Held>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    No,
    Loading,
    Offline,
    Gone,
}

pub struct Page {
    web: Rc<Web>,
    token: String,
    ready: bool,
    served: Arc<Mutex<Served>>,
    shown: bool,
    pub waiting: Waiting,
    place: Option<Place>,
    finds: Option<(u64, Vec<String>)>,
    copies: Copies,
    kept: Option<(ThreadId, u64)>,
    sending: Sending,
    starting: BTreeMap<ThreadId, Summary>,
    following: Option<Task<()>>,
    setup: Value,
    inset: (f32, bool),
    number: Option<usize>,
    state: String,
    closable: bool,
    queues: bool,
    elsewhere: Option<String>,
    pr: Option<ThreadsPr>,
    subthreads: Option<Subthreads>,
    held: Option<HeldThread>,
    only: Option<(BlockRef, Block)>,
    opening: Option<Opening>,
    starting_web: Option<Span>,
    drawing: Option<Span>,
}

pub enum PageEvent {
    Said(ThreadId, Said),
    Arrived(ThreadId, MessageId),
    Failed(String),
}
impl EventEmitter<PageEvent> for Page {}

fn said_by_a_person(event: &Event) -> Option<MessageId> {
    match event.kind {
        EventKind::UserMessage {
            id,
            device: Some(_),
            ..
        } => Some(id),
        _ => None,
    }
}

impl Page {
    pub fn new(copies: Copies, window: &Window, cx: &mut App) -> Entity<Self> {
        let served = Arc::new(Mutex::new(Served {
            copies: copies.clone(),
            ..Served::default()
        }));
        let (post, mut posts) = unbounded_channel();
        let token = format!("{:032x}", rand::rng().random::<u128>());
        let background = if crate::look::look(cx).dark {
            (0x16, 0x17, 0x19, 0xff)
        } else {
            (0xff, 0xff, 0xff, 0xff)
        };
        let web = Rc::<Web>::default();
        let (serves, tells) = (served.clone(), token.clone());
        let page = cx.new(|_| Self {
            web,
            token,
            ready: false,
            served,
            shown: false,
            waiting: Waiting::No,
            place: None,
            finds: None,
            copies,
            kept: None,
            sending: Sending::default(),
            starting: BTreeMap::new(),
            following: None,
            setup: Value::Null,
            inset: (0., false),
            number: None,
            state: String::new(),
            closable: false,
            queues: false,
            elsewhere: None,
            pr: None,
            subthreads: None,
            held: None,
            only: None,
            opening: None,
            starting_web: None,
            drawing: None,
        });
        let (hears, web) = (page.downgrade(), Rc::downgrade(&page.read(cx).web));
        window
            .spawn(cx, async move |cx| {
                let mut context = None;
                let builder = fence::inside(&mut context)
                    .with_background_color(background)
                    .with_incognito(true)
                    .with_clipboard(true)
                    .with_devtools(cfg!(debug_assertions))
                    .with_asynchronous_custom_protocol("meh".into(), serve_page(serves.clone()))
                    .with_asynchronous_custom_protocol(
                        "meh-app".into(),
                        serve_frame(serves.clone()),
                    )
                    .with_ipc_handler(listen(tells, serves.clone(), post))
                    .with_navigation_handler(|url| is_own(&url))
                    .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                    .with_download_started_handler(|_, _| false)
                    .with_url(format!("{}/", origin("meh", "page")));
                let builder = if crate::names::wanted() {
                    builder.with_initialization_script(crate::names::PAGE)
                } else {
                    builder
                };
                match Web::make(&web, cx, builder) {
                    Ok(()) => {
                        let _ = hears.update(cx, |_, cx| cx.notify());
                        hear(&mut posts, &hears, cx).await;
                    }
                    Err(error) => {
                        let why = error.to_string();
                        let _ = hears.update(cx, |_, cx| cx.emit(PageEvent::Failed(why)));
                    }
                }
            })
            .detach();
        page
    }

    pub fn web(&self) -> &Rc<Web> {
        &self.web
    }

    pub fn thread(&self) -> Option<ThreadId> {
        self.lock().thread
    }

    pub fn is_shown(&self) -> bool {
        self.ready && self.shown
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Served> {
        self.served
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn call(&self, method: &str, arguments: &[&dyn erased::Json]) {
        if self.ready {
            let arguments: Vec<_> = arguments.iter().map(|value| value.json()).collect();
            self.web
                .run(&format!("meh.{method}({})", arguments.join(",")));
        }
    }

    pub fn set_up(&mut self, theme: &str, pace: f32, names: Value) {
        let setup = json!({
            "token": self.token,
            "theme": theme,
            "motion": "system",
            "pace": pace,
            "capabilities": {"device": "desktop", "frames": format!("{}/", origin("meh-app", "frame"))},
            "names": names,
        });
        if self.setup == setup {
            return;
        }
        let was = std::mem::replace(&mut self.setup, setup);
        if was.is_null() {
            return self.begin();
        }
        if was["theme"] != self.setup["theme"] {
            self.call("theme", &[&self.setup["theme"]]);
        }
        if was["names"] != self.setup["names"] {
            self.call("names", &[&self.setup["names"]]);
        }
    }

    fn begin(&self) {
        self.call("start", &[&self.setup]);
        self.call("inset", &[&self.inset.0, &self.inset.1]);
        self.call("round", &[&true]);
        self.call("place", &[&self.elsewhere]);
        self.call("choose", &[&self.number]);
        self.tell_pr();
        self.tell_subthreads();
        self.tell_held();
    }

    pub fn set_inset(&mut self, bottom: Pixels, can_join: bool) {
        let inset = (f32::from(bottom).round(), can_join);
        if self.inset != inset {
            self.inset = inset;
            self.call("inset", &[&inset.0, &inset.1]);
        }
    }

    pub fn state(&self) -> &str {
        &self.state
    }

    pub fn set_elsewhere(&mut self, computer: Option<String>) {
        if self.elsewhere != computer {
            self.elsewhere = computer;
            self.call("place", &[&self.elsewhere]);
        }
    }

    pub fn set_pr(&mut self, pr: Option<ThreadsPr>) {
        if self.pr != pr {
            self.pr = pr;
            self.tell_pr();
        }
    }

    fn tell_pr(&self) {
        if let Some(pr) = &self.pr {
            self.call("pullRequest", &[&pr.thread, &pr.card]);
        }
    }

    pub fn set_subthreads(&mut self, subthreads: Option<Subthreads>) {
        if self.subthreads != subthreads {
            self.subthreads = subthreads;
            self.tell_subthreads();
        }
    }

    fn tell_subthreads(&self) {
        if let Some(all) = &self.subthreads {
            self.call("subthreads", &[&all.of, &all.now]);
        }
    }

    pub fn set_held(&mut self, held: Option<HeldThread>) {
        if self.held != held {
            self.held = held;
            self.tell_held();
        }
    }

    fn tell_held(&self) {
        if let Some(HeldThread { thread, held }) = &self.held {
            self.call("held", &[thread, held]);
        }
    }

    pub fn open(
        &mut self,
        link: &Link,
        thread: ThreadId,
        place: Option<Place>,
        cx: &mut Context<Self>,
    ) {
        if self.thread() == Some(thread) {
            return;
        }
        self.close();
        if let Some(summary) = self.starting.get(&thread).cloned() {
            self.copies.open(thread);
            self.serve(link, thread, Some(Copy::starting(summary)));
            self.place = None;
            self.load();
            return cx.notify();
        }
        let copy = self.copies.open(thread);
        let after = copy.as_ref().map_or(0, Copy::seq);
        self.serve(link, thread, copy);
        self.waiting = Waiting::Loading;
        self.place = place;
        self.opens(Screen::Thread);
        if let Some(opening) = &self.opening {
            opening.was_here(after > 0);
        }
        if after > 0 {
            self.load();
        }
        self.follow(link, thread, Since::Newest(after), cx);
        cx.notify();
    }

    fn serve(&self, link: &Link, thread: ThreadId, copy: Option<Copy>) {
        let mut served = self.lock();
        served.link = Some(link.clone());
        served.thread = Some(thread);
        served.copy = copy;
    }

    fn follow(&mut self, link: &Link, thread: ThreadId, since: Since, cx: &mut Context<Self>) {
        let ask = || link.follow_thread(thread, since);
        let following = match &self.opening {
            Some(opening) => opening.within(ask),
            None => ask(),
        };
        self.following = Some(cx.spawn(async move |page, cx| follow(following, page, cx).await));
    }

    pub fn starts(&mut self, thread: ThreadId, summary: &Summary, content: &[Block]) {
        self.starting.insert(thread, summary.clone());
        self.sends(thread, summary, None, content);
    }

    pub fn started(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.starting.remove(&thread);
        if self.thread() != Some(thread) {
            return self.forget_unsent(thread);
        }
        let link = self.lock().link.clone();
        if let Some(link) = link {
            self.follow(&link, thread, Since::Start, cx);
        }
    }

    pub fn didnt_start(&mut self, thread: ThreadId) {
        self.starting.remove(&thread);
        self.forget_unsent(thread);
    }

    fn forget_unsent(&mut self, thread: ThreadId) {
        self.sending.forget_thread(thread);
        self.drop_unsent();
    }

    pub fn sends(
        &mut self,
        thread: ThreadId,
        summary: &Summary,
        id: Option<MessageId>,
        content: &[Block],
    ) -> u64 {
        let now = meh_client::now_ms();
        let (content, unsent) = lift(content, now);
        self.lock().unsent.extend(unsent);
        let is_open = self.shown && self.thread() == Some(thread);
        let message = self.sending.add(thread, summary, id, content, now).clone();
        if is_open {
            self.call("sending", &[&message]);
        }
        message.number
    }

    pub fn sent(&mut self, thread: ThreadId, number: u64) {
        if self.thread() != Some(thread) {
            self.sending.forget(number);
            self.drop_unsent();
        }
    }

    pub fn wasnt_sent(&mut self, number: u64) {
        self.sending.forget(number);
        self.drop_unsent();
        self.call("unsent", &[&number]);
    }

    pub fn has_message(&self, thread: ThreadId, id: MessageId) -> bool {
        let is_it = |event: &Event| said_by_a_person(event) == Some(id);
        let has_it = |copy: &Copy| copy.events.iter().any(is_it);
        if self.thread() == Some(thread) {
            return self.lock().copy.as_ref().is_some_and(has_it);
        }
        self.copies.with(thread, has_it).unwrap_or(false)
    }

    fn drop_unsent(&self) {
        if self.sending.is_empty() {
            self.lock().unsent.clear();
        }
    }

    pub fn open_only(
        &mut self,
        link: &Link,
        thread: ThreadId,
        event: Event,
        at: BlockRef,
        block: Block,
    ) {
        self.lock().only = Some(event);
        self.serve(link, thread, None);
        self.only = Some((at, block));
        self.opens(Screen::Block);
        self.load();
    }

    fn opens(&mut self, screen: Screen) {
        let opening = Opening::of(screen);
        self.starting_web = (!self.ready).then(|| opening.step("start web view"));
        self.opening = Some(opening);
    }

    fn stops_opening(&mut self) -> Option<Opening> {
        (self.starting_web, self.drawing) = (None, None);
        self.opening.take()
    }

    fn opening_failed(&mut self, why: &str) {
        if let Some(opening) = self.stops_opening() {
            opening.failed(why);
        }
    }

    fn drawn(&mut self, script_ms: f64) {
        let Some(drawing) = self.drawing.take() else {
            return;
        };
        drawing.record("meh.script_ms", script_ms);
        drop(drawing);
        if let Some(opening) = self.stops_opening() {
            opening.shown();
        }
    }

    pub fn find(&mut self, thread: ThreadId, seq: u64, words: Vec<String>) {
        if self.thread() == Some(thread) {
            self.finds = Some((seq, words));
            if self.is_shown() {
                self.tell_what_to_find();
            }
        }
    }

    fn tell_what_to_find(&mut self) {
        if let Some((seq, words)) = self.finds.take() {
            self.call("find", &[&seq, &words]);
        }
    }

    pub fn close(&mut self) {
        self.following = None;
        drop(self.stops_opening());
        self.finds = None;
        self.shown = false;
        self.waiting = Waiting::No;
        self.state.clear();
        self.closable = false;
        self.queues = false;
        let (thread, copy) = {
            let mut served = self.lock();
            served.link = None;
            (served.thread.take(), served.copy.take())
        };
        if let Some(thread) = thread {
            self.copies.close(thread, copy);
        }
    }

    fn load(&mut self) {
        let step = |name| {
            let opening = self.opening.as_ref().filter(|_| self.ready);
            opening.map(|opening| opening.step(name))
        };
        if let (Some((at, block)), Some(thread)) = (&self.only, self.thread()) {
            self.call("only", &[&thread, at, block]);
            self.drawing = step(DRAW);
            return;
        }
        let Some(thread) = self.thread().filter(|_| self.lock().copy.is_some()) else {
            return;
        };
        let handing_over = step("hand over");
        let (events, count) =
            self.read(|copy| (erased::Json::json(&copy.events), copy.events.len()));
        if let Some(handing_over) = &handing_over {
            handing_over.record("meh.bytes", events.len());
        }
        self.call(
            "load",
            &[
                &thread,
                &self.summary(),
                &erased::Ready(events),
                &self.place,
                &self.sending.to(thread),
            ],
        );
        drop(handing_over);
        let drawing = step(DRAW);
        if let Some(opening) = &self.opening {
            opening.has_events(count);
        }
        self.drawing = drawing;
        if self.ready {
            self.tell_what_to_find();
        }
        self.shown = true;
    }

    fn news(&mut self, news: Vec<ThreadNews>, cx: &mut Context<Self>) {
        for news in news {
            match news {
                ThreadNews::Turns { page } => {
                    let copy = Copy::from(*page);
                    let known = self.read(Copy::seq);
                    let new = copy.events.iter().filter(|event| event.seq > known);
                    for event in new {
                        let arrived = self.thread().zip(said_by_a_person(event));
                        self.landed(event);
                        if let Some((thread, id)) = arrived {
                            cx.emit(PageEvent::Arrived(thread, id));
                        }
                    }
                    self.lock().copy = Some(copy);
                    if self.shown {
                        self.load();
                    }
                }
                ThreadNews::Event { event } => {
                    let arrived = self.thread().zip(said_by_a_person(&event));
                    self.event(event);
                    if let Some((thread, id)) = arrived {
                        cx.emit(PageEvent::Arrived(thread, id));
                    }
                }
                ThreadNews::Live { live } => self.call("live", &[&live]),
                ThreadNews::CaughtUp => {
                    self.waiting = Waiting::No;
                    if !self.shown {
                        self.load();
                    }
                    self.bring_older(cx);
                }
                ThreadNews::Offline => {
                    self.waiting = Waiting::Offline;
                    if !self.shown {
                        self.opening_failed("offline");
                    }
                }
                ThreadNews::Gone => {
                    self.waiting = Waiting::Gone;
                    self.opening_failed("gone");
                    self.shown = false;
                }
            }
        }
        self.keep_at_rest();
        cx.notify();
    }

    fn keep_at_rest(&mut self) {
        let Some(thread) = self.thread().filter(|_| self.waiting == Waiting::No) else {
            return;
        };
        let (seq, is_working) = self.read(|copy| (copy.summary.seq, copy.summary.is_working()));
        if !is_working && self.kept != Some((thread, seq)) {
            self.kept = Some((thread, seq));
            self.read(|copy| self.copies.keep(thread, copy));
        }
    }

    fn event(&mut self, event: Event) {
        let added = {
            let copy = &mut self.lock().copy;
            match copy {
                Some(copy) => copy.add(event.clone()),
                None => Copy::start(event.clone()).map(|started| *copy = Some(started)),
            }
        };
        if added.is_err() {
            return;
        }
        let landed = self.landed(&event);
        if self.shown {
            self.call("append", &[&event, &self.summary(), &landed]);
        }
        if landed.is_some() {
            self.drop_unsent();
        }
    }

    fn read<T: Default>(&self, read: impl FnOnce(&Copy) -> T) -> T {
        self.lock().copy.as_ref().map(read).unwrap_or_default()
    }

    fn change<T>(&self, change: impl FnOnce(&mut Copy) -> T) -> Option<T> {
        self.lock().copy.as_mut().map(change)
    }

    fn summary(&self) -> Option<Summary> {
        self.read(|copy| Some(copy.summary.clone()))
    }

    fn bring_older(&self, cx: &mut Context<Self>) {
        let (link, thread) = {
            let served = self.lock();
            (served.link.clone(), served.thread)
        };
        let (Some(link), Some(thread)) = (link, thread) else {
            return;
        };
        cx.spawn(async move |page, cx| {
            loop {
                let before = page.update(cx, |page, _| {
                    let is_open = page.thread() == Some(thread);
                    page.read(Copy::before).filter(|_| is_open)
                });
                let Ok(Some(before)) = before else { return };
                let asked = link.turns(thread, Some(before), OLDER_TURNS);
                let Ok(older) = asked.await else { return };
                let took = page.update(cx, |page, cx| page.take_older(thread, older, cx));
                if !took.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn take_older(&self, thread: ThreadId, page: TurnPage, cx: &mut Context<Self>) -> bool {
        if self.thread() != Some(thread) {
            return false;
        }
        let older = self.change(|copy| copy.put_older(page)).unwrap_or_default();
        if self.shown && !older.is_empty() {
            self.call("older", &[&older]);
        }
        cx.notify();
        !older.is_empty()
    }

    fn landed(&mut self, event: &Event) -> Option<u64> {
        let (thread, own) = {
            let served = self.lock();
            (served.thread?, served.link.as_ref()?.paired().device)
        };
        self.sending.landed(thread, own, event)
    }

    fn post(&mut self, posted: Posted, cx: &mut Context<Self>) {
        match posted {
            Posted::Ready => {
                self.ready = true;
                self.starting_web = None;
                self.closable = false;
                self.queues = false;
                if !self.setup.is_null() {
                    self.begin();
                }
                if self.waiting == Waiting::No || self.shown {
                    self.load();
                }
                cx.notify();
            }
            Posted::Said(thread, _) if Some(thread) != self.thread() => {}
            Posted::Said(_, Said::Drawn { script }) => self.drawn(script),
            Posted::Said(_, Said::NeedEvents { after }) => {
                let is_missing = |event: &&Event| event.seq > after;
                let missed: Vec<_> =
                    self.read(|copy| copy.events.iter().filter(is_missing).cloned().collect());
                let summary = self.summary();
                missed
                    .iter()
                    .for_each(|event| self.call("append", &[event, &summary]));
            }
            Posted::Said(thread, Said::NeedStep { seq }) => self.bring_step(thread, seq, cx),
            Posted::Said(thread, Said::NeedTurn { seq }) => self.bring_turn(thread, seq, cx),
            Posted::Said(thread, said) => {
                if let Said::Place { place } = &said {
                    self.place = place.clone();
                }
                if let Said::Closable { on } = &said {
                    self.closable = *on;
                }
                if let Said::Queues { on } = &said {
                    self.queues = *on;
                }
                if let Said::State { text } = &said {
                    self.state.clone_from(text);
                }
                cx.emit(PageEvent::Said(thread, said));
            }
        }
    }

    fn bring_step(&self, thread: ThreadId, seq: u64, cx: &mut Context<Self>) {
        let Some(link) = self.lock().link.clone() else {
            return;
        };
        let asked = link.step(thread, seq);
        cx.spawn(async move |page, cx| {
            let step = asked.await.ok().flatten();
            let _ = page.update(cx, |page, _| {
                if page.thread() == Some(thread) {
                    page.call("step", &[&seq, &step]);
                }
            });
        })
        .detach();
    }

    fn bring_turn(&self, thread: ThreadId, seq: u64, cx: &mut Context<Self>) {
        let Some(link) = self.lock().link.clone() else {
            return;
        };
        let asked = link.turn(thread, seq);
        cx.spawn(async move |page, cx| {
            let turn = asked.await.ok().flatten();
            let _ = page.update(cx, |page, _| {
                if page.thread() != Some(thread) {
                    return;
                }
                let whole = turn.and_then(|turn| page.change(|copy| copy.put_turn(turn)));
                page.call("turn", &[&seq, &whole]);
            });
        })
        .detach();
    }

    pub fn reply(&self, text: &str) {
        self.call("reply", &[&text]);
    }

    pub fn set_number(&mut self, number: Option<usize>) {
        if self.number != number {
            self.number = number;
            self.call("choose", &[&number]);
        }
    }

    pub fn latest(&self) {
        self.call("latest", &[]);
    }

    pub fn has_something_open(&self) -> bool {
        self.is_shown() && self.closable
    }

    pub fn has_a_queue(&self) -> bool {
        self.is_shown() && self.queues
    }

    pub fn dismiss(&self) {
        self.call("dismiss", &[]);
    }

    pub fn choice(&self, question: QuestionId, number: usize) -> Option<String> {
        let chosen = |event: &Event| match &event.kind {
            EventKind::Asked { id, choices, .. } if *id == question => {
                choices.get(number.checked_sub(1)?).cloned()
            }
            _ => None,
        };
        self.read(|copy| copy.events.iter().rev().find_map(chosen))
    }

    pub fn app_reply(&self, id: u64, reply: &Result<Value, String>) {
        let reply = match reply {
            Ok(result) => json!({"result": result}),
            Err(error) => json!({"error": error}),
        };
        self.call("appReply", &[&id, &reply]);
    }

    pub fn block(&self, at: BlockRef) -> Option<Block> {
        self.read(|copy| frames::block(&copy.events, at.seq, at.index).cloned())
    }

    pub fn reworded(&self, message: MessageId, text: &str) -> Option<Vec<Block>> {
        let served = self.lock();
        let content = served
            .copy
            .as_ref()?
            .events
            .iter()
            .rev()
            .find_map(|event| match &event.kind {
                EventKind::UserMessage { id, content, .. }
                | EventKind::MessageEdited { id, content }
                    if *id == message =>
                {
                    Some(content)
                }
                _ => None,
            })?;
        let mut content: Vec<_> = content
            .iter()
            .filter(|block| !matches!(block, Block::Text { .. }))
            .cloned()
            .collect();
        if !text.trim().is_empty() {
            content.push(Block::text(text.trim()));
        }
        Some(content)
    }

    pub fn read_things(&self, things: &mut Things) {
        self.read(|copy| things.read(&copy.events));
    }

    pub fn event_at(&self, seq: u64) -> Option<Event> {
        self.read(|copy| copy.events.iter().find(|event| event.seq == seq).cloned())
    }
}

mod erased {
    pub trait Json {
        fn json(&self) -> String;
    }

    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> String {
            serde_json::to_string(self).unwrap_or_else(|_| "null".into())
        }
    }

    pub struct Ready(pub String);

    impl serde::Serialize for Ready {
        fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
            let value: &serde_json::value::RawValue =
                serde_json::from_str(&self.0).map_err(serde::ser::Error::custom)?;
            value.serialize(to)
        }
    }
}

fn lift(content: &[Block], now_ms: u64) -> (Vec<Block>, Unsent) {
    let mut lifted = BTreeMap::new();
    let mut content = content.to_vec();
    for block in &mut content {
        let (Block::Image { mime, data, .. }
        | Block::Audio { mime, data }
        | Block::Resource { mime, data, .. }) = block
        else {
            continue;
        };
        let Data::Base64(text) = data else { continue };
        let Some(bytes) = crate::decode(text) else {
            continue;
        };
        let id = BlobId::made_at(now_ms);
        *data = Data::Blob {
            id,
            bytes: bytes.len() as u64,
            text: false,
        };
        lifted.insert(id, (mime.clone(), bytes));
    }
    (content, lifted)
}

async fn follow(mut following: Following<ThreadNews>, page: WeakEntity<Page>, cx: &mut AsyncApp) {
    while let Some(first) = following.news.recv().await {
        let mut news = vec![first];
        while let Ok(more) = following.news.try_recv() {
            news.push(more);
        }
        if page.update(cx, |page, cx| page.news(news, cx)).is_err() {
            return;
        }
    }
}

async fn hear(posts: &mut UnboundedReceiver<Posted>, page: &WeakEntity<Page>, cx: &mut AsyncApp) {
    while let Some(posted) = posts.recv().await {
        if page.update(cx, |page, cx| page.post(posted, cx)).is_err() {
            return;
        }
    }
}

pub fn origin(scheme: &str, host: &str) -> String {
    if cfg!(any(windows, target_os = "android")) {
        format!("http://{scheme}.localhost")
    } else {
        format!("{scheme}://{host}")
    }
}

fn is_own(url: &str) -> bool {
    [origin("meh", "page"), origin("meh-app", "frame")]
        .iter()
        .any(|own| url.starts_with(&format!("{own}/")))
        || url == "about:blank"
}

fn listen(
    token: String,
    served: Arc<Mutex<Served>>,
    post: UnboundedSender<Posted>,
) -> impl Fn(wry::http::Request<String>) {
    move |request| {
        let Ok(message) = serde_json::from_str::<Value>(request.body()) else {
            return;
        };
        if crate::names::heard(&message) {
            return;
        }
        let thread = served.lock().ok().and_then(|served| served.thread);
        if message["call"] == "ready" && message.get("token").is_none() {
            let _ = post.send(Posted::Ready);
            return;
        }
        if message["token"].as_str() != Some(token.as_str()) {
            return;
        }
        let from = message["thread"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .or(thread);
        match (from, serde_json::from_value(message)) {
            (Some(from), Ok(said)) => drop(post.send(Posted::Said(from, said))),
            (_, Err(error)) => {
                meh_telemetry::report!(error, "the conversation page said something odd")
            }
            _ => {}
        }
    }
}

type Serve = Box<dyn Fn(&str, wry::http::Request<Vec<u8>>, RequestAsyncResponder) + Send + Sync>;

fn answer(
    status: u16,
    mime: &str,
    policy: Option<String>,
    body: Cow<'static, [u8]>,
) -> Response<Cow<'static, [u8]>> {
    let mut response = Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store");
    if let Some(policy) = policy {
        response = response.header("Content-Security-Policy", policy);
    }
    response.body(body).unwrap_or_default()
}

fn missing() -> Response<Cow<'static, [u8]>> {
    answer(404, "text/plain", None, Cow::Borrowed(b"Not here."))
}

fn blob_answer(mime: &str, bytes: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    let policy = Some("default-src 'none'; sandbox".into());
    answer(200, mime, policy, bytes.into())
}

fn serve_page(served: Arc<Mutex<Served>>) -> Serve {
    Box::new(move |_, request, responder| {
        let path = request.uri().path();
        if path == "/" {
            return responder.respond(answer(
                200,
                "text/html; charset=utf-8",
                None,
                Cow::Borrowed(meh_pages::CONVERSATION.as_bytes()),
            ));
        }
        let blob = path
            .strip_prefix("/blob/")
            .and_then(|id| id.parse::<BlobId>().ok());
        let unsent = served
            .lock()
            .ok()
            .and_then(|served| served.unsent.get(&blob?).cloned());
        if let Some((mime, bytes)) = unsent {
            return responder.respond(blob_answer(&mime, bytes));
        }
        let open = served
            .lock()
            .ok()
            .and_then(|served| Some((served.link.clone()?, served.thread?, served.copies.clone())));
        let (Some(blob), Some((link, thread, copies))) = (blob, open) else {
            return responder.respond(missing());
        };
        let asked = copies.blob(&link, thread, blob);
        link.spawn(async move {
            responder.respond(match asked.await {
                Ok((mime, bytes)) => blob_answer(&mime, bytes),
                Err(_) => missing(),
            });
        });
    })
}

fn goes_before(block: &Block) -> &'static str {
    match block {
        Block::Resource { .. } => meh_pages::BEFORE_A_SHOWN_PAGE,
        _ => "",
    }
}

fn serve_frame(served: Arc<Mutex<Served>>) -> Serve {
    Box::new(move |_, request, responder| {
        let found = (|| {
            let mut parts = request.uri().path().trim_start_matches('/').split('/');
            let thread: ThreadId = parts.next()?.parse().ok()?;
            let (seq, index) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            let served = served.lock().ok()?;
            let link = served
                .link
                .clone()
                .filter(|_| served.thread == Some(thread))?;
            let block = frames::block(served.events(), seq, index)?;
            let (html, domains) = frames::html(block)?;
            fence::open_to(domains);
            let before = goes_before(block);
            let policy = frames::policy(domains);
            let from = (link, served.copies.clone(), thread);
            Some((from, html.clone(), before, policy))
        })();
        let Some(((link, copies, thread), html, before, policy)) = found else {
            return responder.respond(missing());
        };
        let page = move |bytes: Vec<u8>| {
            let whole = [before.as_bytes(), &bytes].concat();
            answer(200, "text/html; charset=utf-8", Some(policy), whole.into())
        };
        match html {
            Data::Text(text) => responder.respond(page(text.into_bytes())),
            Data::Base64(text) => responder.respond(match crate::decode(&text) {
                Some(bytes) => page(bytes),
                None => missing(),
            }),
            Data::Blob { id, .. } => {
                let asked = copies.blob(&link, thread, id);
                link.spawn(async move {
                    responder.respond(match asked.await {
                        Ok((_, bytes)) => page(bytes),
                        Err(_) => missing(),
                    });
                });
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn heard(messages: &[Value]) -> Vec<Posted> {
        let thread = ThreadId::made_at(1);
        let served = Arc::new(Mutex::new(Served {
            thread: Some(thread),
            ..Served::default()
        }));
        let (post, mut posts) = unbounded_channel();
        let listen = listen("secret".into(), served, post);
        for message in messages {
            listen(wry::http::Request::new(message.to_string()));
        }
        drop(listen);
        std::iter::from_fn(|| posts.try_recv().ok()).collect()
    }

    #[test]
    fn only_messages_with_the_token_count() {
        let link =
            |token: &str| json!({"token": token, "call": "openLink", "url": "https://x.dev"});
        assert!(
            heard(&[
                link("guess"),
                json!({"call": "openLink", "url": "https://x.dev"})
            ])
            .is_empty()
        );
        let heard = heard(&[link("secret")]);
        assert!(
            matches!(&heard[..], [Posted::Said(_, Said::OpenLink { url })] if url == "https://x.dev")
        );
    }

    #[test]
    fn a_picture_on_its_way_is_served_from_here() {
        let picture = Block::Image {
            mime: "image/png".into(),
            data: Data::Base64("aGk=".into()),
            name: None,
            size: None,
        };
        let (content, lifted) = lift(&[Block::text("Look"), picture], 1);
        assert_eq!(content[0], Block::text("Look"));
        let Block::Image {
            data: Data::Blob { id, bytes: 2, .. },
            ..
        } = &content[1]
        else {
            panic!("{content:?}");
        };
        assert_eq!(lifted[id], ("image/png".to_owned(), b"hi".to_vec()));
    }

    #[test]
    fn a_page_an_agent_made_starts_with_the_apps_look_and_an_app_is_left_alone() {
        let made: Block = serde_json::from_value(json!({
            "type": "resource", "uri": "meh://shown/a", "mime": "text/html", "data": {"text": "<p>hi"},
        }))
        .unwrap();
        let app: Block = serde_json::from_value(json!({
            "type": "app", "server": "board", "uri": "ui://board/a", "html": {"text": "<p>hi"},
            "input": null, "result": null,
        }))
        .unwrap();
        assert!(goes_before(&made).starts_with("<!doctype html><style>"));
        assert_eq!(goes_before(&app), "");
    }

    #[test]
    fn it_never_leaves_its_own_page() {
        assert!(is_own(&format!("{}/", origin("meh", "page"))));
        for url in [
            "https://example.com/",
            "file:///etc/passwd",
            "meh://pages/",
            "data:text/html,x",
        ] {
            assert!(!is_own(url), "{url}");
        }
    }
}
