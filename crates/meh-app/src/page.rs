//! The conversation: one web view, reused as you switch threads (IA7).
//!
//! The page draws a thread from its events and says what you did in it. This file
//! feeds it, serves what it asks for, and decides which of its messages to believe.

use crate::web::Web;
use gpui_kit::*;
use meh_client::{
    frames,
    link::{Following, Link},
    prefs::Place,
};
use meh_link::api::ThreadNews;
use meh_proto::{
    content::{Block, Data},
    event::{Event, EventKind},
    id::{BlobId, QuestionId, ThreadId},
    thread::Summary,
};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::VecDeque,
    rc::Rc,
    sync::{Arc, Mutex},
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use wry::{RequestAsyncResponder, WebViewBuilder, http::Response};

const PAGE: &str = include_str!("../assets/conversation.html");
/// Threads kept in memory, so going back to one is instant.
const KEPT: usize = 12;

/// Which block of which event. Matches the page's `BlockRef`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRef {
    pub seq: u64,
    pub index: usize,
}

/// What the page says. Names match `bridge.ts`.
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
    /// What the system asks for, which a web view knows on every system.
    System {
        #[serde(rename = "lessMotion")]
        less_motion: bool,
    },
    /// Something in the page was clicked, which closes any menu over it.
    Pressed,
    /// The mouse came in, which the window doesn't hear about.
    Entered,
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

/// What the web view's own threads may read: enough to serve blobs and frames.
#[derive(Default)]
struct Served {
    link: Option<Link>,
    thread: Option<ThreadId>,
    events: Vec<Event>,
}

struct Kept {
    thread: ThreadId,
    events: Vec<Event>,
    summary: Option<Summary>,
}

/// Why there's no conversation to show yet.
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
    summary: Option<Summary>,
    shown: bool,
    pub waiting: Waiting,
    /// Where you were reading, for whenever the page has to load the thread.
    place: Option<Place>,
    kept: VecDeque<Kept>,
    following: Option<Task<()>>,
    setup: Value,
    /// Showing only this, and no conversation.
    only: Option<(BlockRef, Block)>,
}

pub enum PageEvent {
    Said(ThreadId, Said),
}
impl EventEmitter<PageEvent> for Page {}

impl Page {
    pub fn new(window: &mut Window, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let served = Arc::<Mutex<Served>>::default();
        let (post, mut posts) = unbounded_channel();
        let token = format!("{:032x}", rand::rng().random::<u128>());
        let background = if crate::look::look(cx).dark {
            (0x16, 0x17, 0x19, 0xff)
        } else {
            (0xff, 0xff, 0xff, 0xff)
        };
        let builder = WebViewBuilder::new()
            .with_background_color(background)
            .with_incognito(true)
            .with_clipboard(true)
            .with_devtools(cfg!(debug_assertions))
            .with_asynchronous_custom_protocol("meh".into(), serve_page(served.clone()))
            .with_asynchronous_custom_protocol("meh-app".into(), serve_frame(served.clone()))
            .with_ipc_handler(listen(token.clone(), served.clone(), post))
            // It never leaves its own page. Links come through the bridge.
            .with_navigation_handler(|url| is_own(&url))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_url(format!("{}/", origin("meh", "page")));
        let builder = if crate::names::wanted() {
            builder.with_initialization_script(crate::names::PAGE)
        } else {
            builder
        };
        let web = Web::new(window, builder)?;
        let page = cx.new(|_| Self {
            web,
            token,
            ready: false,
            served,
            summary: None,
            shown: false,
            waiting: Waiting::No,
            place: None,
            kept: VecDeque::new(),
            following: None,
            setup: Value::Null,
            only: None,
        });
        let hears = page.downgrade();
        cx.spawn(async move |cx| hear(&mut posts, &hears, cx).await)
            .detach();
        Ok(page)
    }

    pub fn web(&self) -> &Rc<Web> {
        &self.web
    }

    pub fn thread(&self) -> Option<ThreadId> {
        self.lock().thread
    }

    /// Whether there's something to look at, rather than a reason there isn't.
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

    /// Names, theme and so on. Sent again whenever they change.
    pub fn set_up(&mut self, theme: &str, motion: &str, pace: f32, names: Value) {
        let setup = json!({
            "token": self.token,
            "theme": theme,
            "motion": motion,
            "pace": pace,
            "capabilities": {"device": "desktop", "frames": format!("{}/", origin("meh-app", "frame"))},
            "names": names,
        });
        if self.setup == setup {
            return;
        }
        let was = std::mem::replace(&mut self.setup, setup);
        if was.is_null() {
            return self.call("start", &[&self.setup]);
        }
        if was["theme"] != self.setup["theme"] {
            self.call("theme", &[&self.setup["theme"]]);
        }
        if was["motion"] != self.setup["motion"] {
            self.call("motion", &[&self.setup["motion"]]);
        }
        if was["names"] != self.setup["names"] {
            self.call("names", &[&self.setup["names"]]);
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
        let at = self.kept.iter().position(|kept| kept.thread == thread);
        let kept = at.and_then(|at| self.kept.remove(at));
        let (events, summary) = kept.map_or((vec![], None), |kept| (kept.events, kept.summary));
        let after = events.last().map_or(0, |event| event.seq);
        *self.lock() = Served {
            link: Some(link.clone()),
            thread: Some(thread),
            events,
        };
        self.summary = summary;
        self.waiting = Waiting::Loading;
        self.place = place;
        if after > 0 {
            self.load();
        }
        let following = link.follow_thread(thread, after);
        self.following = Some(cx.spawn(async move |page, cx| follow(following, page, cx).await));
        cx.notify();
    }

    /// Show one block and nothing else. For a page of its own, which stays that way.
    pub fn open_only(
        &mut self,
        link: &Link,
        thread: ThreadId,
        event: Event,
        at: BlockRef,
        block: Block,
    ) {
        *self.lock() = Served {
            link: Some(link.clone()),
            thread: Some(thread),
            events: vec![event],
        };
        self.only = Some((at, block));
        self.load();
    }

    /// Put the open thread away, but remember it for a while.
    pub fn close(&mut self) {
        self.following = None;
        self.shown = false;
        self.waiting = Waiting::No;
        let served = std::mem::take(&mut *self.lock());
        if let Some(thread) = served.thread {
            self.kept.push_front(Kept {
                thread,
                events: served.events,
                summary: self.summary.take(),
            });
            self.kept.truncate(KEPT);
        }
    }

    fn load(&mut self) {
        if let (Some((at, block)), Some(thread)) = (&self.only, self.thread()) {
            return self.call("only", &[&thread, at, block]);
        }
        let (Some(thread), Some(summary)) = (self.thread(), &self.summary) else {
            return;
        };
        let events = serde_json::to_string(&self.lock().events).unwrap_or_else(|_| "[]".into());
        self.call(
            "load",
            &[&thread, summary, &erased::Ready(events), &self.place],
        );
        self.shown = true;
    }

    fn news(&mut self, news: Vec<ThreadNews>, cx: &mut Context<Self>) {
        for news in news {
            match news {
                ThreadNews::Event { event } => self.event(event),
                ThreadNews::Live { live } => self.call("live", &[&live]),
                ThreadNews::CaughtUp => {
                    self.waiting = Waiting::No;
                    if !self.shown {
                        self.load();
                    }
                }
                ThreadNews::Offline => self.waiting = Waiting::Offline,
                ThreadNews::Gone => {
                    self.waiting = Waiting::Gone;
                    self.shown = false;
                }
            }
        }
        cx.notify();
    }

    fn event(&mut self, event: Event) {
        let applied = match &mut self.summary {
            Some(summary) => summary.apply(&event),
            None => Summary::start(&event).map(|summary| self.summary = Some(summary)),
        };
        // The stream has no gaps, so this can only be one that was already here.
        if applied.is_err() {
            return;
        }
        if self.shown {
            self.call("append", &[&event, &self.summary]);
        }
        let mut served = self.lock();
        if served.events.last().is_none_or(|last| last.seq < event.seq) {
            served.events.push(event);
        }
    }

    fn post(&mut self, posted: Posted, cx: &mut Context<Self>) {
        match posted {
            Posted::Ready => {
                self.ready = true;
                if !self.setup.is_null() {
                    self.call("start", &[&self.setup]);
                }
                if self.waiting == Waiting::No || self.shown {
                    self.load();
                }
                cx.notify();
            }
            // Late, from before you switched.
            Posted::Said(thread, _) if Some(thread) != self.thread() => {}
            Posted::Said(_, Said::NeedEvents { after }) => {
                let missed: Vec<_> = self
                    .lock()
                    .events
                    .iter()
                    .filter(|e| e.seq > after)
                    .cloned()
                    .collect();
                missed
                    .iter()
                    .for_each(|event| self.call("append", &[event, &self.summary]));
            }
            Posted::Said(thread, said) => {
                if let Said::Place { place } = &said {
                    self.place = place.clone();
                }
                cx.emit(PageEvent::Said(thread, said));
            }
        }
    }

    /// Answer the open question in your own words. The page checks it isn't a key first.
    pub fn reply(&self, text: &str) {
        self.call("reply", &[&text]);
    }

    /// Go to the end, and follow along from there.
    pub fn latest(&self) {
        self.call("latest", &[]);
    }

    /// What the open question offers under this number (NY2).
    pub fn choice(&self, question: QuestionId, number: usize) -> Option<String> {
        self.lock()
            .events
            .iter()
            .rev()
            .find_map(|event| match &event.kind {
                EventKind::Asked { id, choices, .. } if *id == question => {
                    choices.get(number.checked_sub(1)?).cloned()
                }
                _ => None,
            })
    }

    pub fn app_reply(&self, id: u64, reply: &Result<Value, String>) {
        let reply = match reply {
            Ok(result) => json!({"result": result}),
            Err(error) => json!({"error": error}),
        };
        self.call("appReply", &[&id, &reply]);
    }

    pub fn block(&self, at: BlockRef) -> Option<Block> {
        frames::block(&self.lock().events, at.seq, at.index).cloned()
    }

    pub fn event_at(&self, seq: u64) -> Option<Event> {
        self.lock()
            .events
            .iter()
            .find(|event| event.seq == seq)
            .cloned()
    }
}

/// JSON to put in a script. JSON is JavaScript, so nothing else has to be escaped.
mod erased {
    pub trait Json {
        fn json(&self) -> String;
    }

    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> String {
            serde_json::to_string(self).unwrap_or_else(|_| "null".into())
        }
    }

    /// Already JSON.
    pub struct Ready(pub String);

    impl serde::Serialize for Ready {
        fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
            let value: &serde_json::value::RawValue =
                serde_json::from_str(&self.0).map_err(serde::ser::Error::custom)?;
            value.serialize(to)
        }
    }
}

async fn follow(mut following: Following<ThreadNews>, page: WeakEntity<Page>, cx: &mut AsyncApp) {
    while let Some(first) = following.news.recv().await {
        // All that's here already, in one go: opening a long thread is thousands.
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

/// How wry names a scheme's origin. Windows and Android can't have schemes of their own.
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

/// On WebKit an app's frame can post here too. The token is what it can't know.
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
                tracing::error!("exception.message" = %error, "the conversation page said something odd")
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

fn serve_page(served: Arc<Mutex<Served>>) -> Serve {
    Box::new(move |_, request, responder| {
        let path = request.uri().path();
        if path == "/" {
            return responder.respond(answer(
                200,
                "text/html; charset=utf-8",
                None,
                Cow::Borrowed(PAGE.as_bytes()),
            ));
        }
        let blob = path
            .strip_prefix("/blob/")
            .and_then(|id| id.parse::<BlobId>().ok());
        let open = served
            .lock()
            .ok()
            .and_then(|served| served.link.clone().zip(served.thread));
        let (Some(blob), Some((link, thread))) = (blob, open) else {
            return responder.respond(missing());
        };
        let asked = link.blob(thread, blob);
        link.spawn(async move {
            responder.respond(match asked.await {
                // Never as a page: a blob may be anything an agent made.
                Ok((mime, bytes)) => answer(
                    200,
                    &mime,
                    Some("default-src 'none'; sandbox".into()),
                    bytes.into(),
                ),
                Err(_) => missing(),
            });
        });
    })
}

/// `/<thread>/<seq>/<index>`: the HTML of that block, walled off (IA5).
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
            let (html, domains) = frames::html(frames::block(&served.events, seq, index)?)?;
            Some((link, thread, html.clone(), frames::policy(domains)))
        })();
        let Some((link, thread, html, policy)) = found else {
            return responder.respond(missing());
        };
        let page =
            |bytes: Vec<u8>| answer(200, "text/html; charset=utf-8", Some(policy), bytes.into());
        match html {
            Data::Text(text) => responder.respond(page(text.into_bytes())),
            Data::Base64(text) => responder.respond(match crate::decode(&text) {
                Some(bytes) => page(bytes),
                None => missing(),
            }),
            Data::Blob { id, .. } => {
                let asked = link.blob(thread, id);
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
    // GPUI has one of its own.
    use std::prelude::v1::test;

    fn heard(messages: &[Value]) -> Vec<Posted> {
        let thread = ThreadId::new(1);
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
