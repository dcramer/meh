use crate::{fence, hub::Hub, names::InPage, web::Web};
use gpui_kit::*;
use meh_client::{
    board::Board,
    conversation::{Around, Conversation, Own, Serves, View, Wants},
    copies::Copies,
    said::Place,
    tells::{Host, Platform},
};
use meh_proto::id::ThreadId;
use rand::RngExt as _;
use serde_json::Value;
use std::{
    borrow::Cow,
    ops::{Deref, DerefMut},
    rc::Rc,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use wry::{RequestAsyncResponder, http::Response};

pub struct InWindow {
    web: Rc<Web>,
    address: String,
}

impl View for InWindow {
    fn run(&self, script: &str) {
        self.web.run(script);
    }

    fn reload(&self) {
        self.web.go(&self.address);
    }
}

pub struct Page {
    hub: Entity<Hub>,
    conversation: Conversation<InWindow>,
    names: InPage,
}

impl Deref for Page {
    type Target = Conversation<InWindow>;

    fn deref(&self) -> &Self::Target {
        &self.conversation
    }
}

impl DerefMut for Page {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.conversation
    }
}

pub enum PageEvent {
    Wants(ThreadId, Wants),
    Failed(String),
}
impl EventEmitter<PageEvent> for Page {}

impl Page {
    pub fn new(hub: Entity<Hub>, copies: Copies, window: &Window, cx: &mut App) -> Entity<Self> {
        let [_, red, green, blue] = crate::look::look(cx).its.colours.ink.0.to_be_bytes();
        let background = (red, green, blue, 0xff);
        let own = Own {
            host: Host {
                platform: Platform::Desktop,
                has_panel: true,
                has_settings: true,
                is_rounded: true,
                runs_pages: true,
            },
            frames: format!("{}/", origin("meh-app", "frame")),
            gates: fence::gates(),
            this_device: "this device",
            before_a_shown_page: meh_pages::BEFORE_A_SHOWN_PAGE,
            model_viewer: meh_pages::MODEL_VIEWER,
            traces: true,
        };
        let key = format!("{:032x}", rand::rng().random::<u128>());
        let address = format!("{}/#{key}", origin("meh", "page"));
        let shows = InWindow {
            web: Rc::default(),
            address: address.clone(),
        };
        let (conversation, mut came) = Conversation::new(shows, own, copies);
        let web = Rc::downgrade(&conversation.view().web);
        let serves = conversation.serves().clone();
        let names = InPage::default();
        let hears_names = names.clone();
        let page = cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |page, cx| {
                while let Some(first) = came.recv().await {
                    let mut all = vec![first];
                    while let Ok(more) = came.try_recv() {
                        all.push(more);
                    }
                    let shown = page.update(cx, |page, cx| {
                        let board = &page.hub.read(cx).board;
                        for came in all {
                            page.conversation.came(came, board);
                        }
                        cx.notify();
                    });
                    if shown.is_err() {
                        return;
                    }
                }
            })
            .detach();
            Self {
                hub,
                conversation,
                names,
            }
        });
        let (post, mut posts) = unbounded_channel();
        let crashes = post.clone();
        let crashed = move || drop(crashes.send(WebMessage::Crashed));
        let hears = page.downgrade();
        window
            .spawn(cx, async move |cx| {
                let mut context = None;
                let fence::Inside { builder, is_closed } = fence::inside(&mut context).await;
                if !is_closed {
                    let _ = hears.update(cx, |page, _| page.conversation.cannot_run_pages());
                }
                let builder = builder
                    .with_background_color(background)
                    .with_incognito(true)
                    .with_devtools(cfg!(debug_assertions))
                    .with_asynchronous_custom_protocol("meh".into(), serve_page(serves.clone()))
                    .with_asynchronous_custom_protocol("meh-app".into(), serve_frame(serves))
                    .with_ipc_handler(listen(post, hears_names, key))
                    .with_navigation_handler(leads_nowhere_else(&address))
                    .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                    .with_download_started_handler(|_, _| false)
                    .with_url(address);
                let builder = if crate::names::wanted() {
                    builder.with_initialization_script(crate::names::PAGE)
                } else {
                    builder
                };
                match Web::make(&web, cx, builder, crashed) {
                    Ok(()) => {
                        #[cfg(target_os = "linux")]
                        if let Some(web) = web.upgrade()
                            && let Some(Err(error)) = web.view().map(fence::close_ways_out)
                        {
                            meh_telemetry::report!(error, "pages in a conversation can't be shown");
                            let _ =
                                hears.update(cx, |page, _| page.conversation.cannot_run_pages());
                        }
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

    pub fn names(&self) -> InPage {
        self.names.clone()
    }

    pub fn web(&self) -> &Rc<Web> {
        &self.conversation.view().web
    }

    pub fn with_board<T>(
        &mut self,
        cx: &mut Context<Self>,
        does: impl FnOnce(&mut Conversation<InWindow>, &mut Board) -> T,
    ) -> T {
        let conversation = &mut self.conversation;
        self.hub.update(cx, |hub, cx| {
            let done = does(conversation, &mut hub.board);
            if hub.board.has_changed() {
                cx.notify();
            }
            done
        })
    }

    pub fn set_up(&mut self, around: Around, cx: &App) {
        self.conversation.set_up(&self.hub.read(cx).board, around);
    }

    pub fn shows(&mut self, cx: &App) {
        let hub = self.hub.read(cx);
        self.conversation.stands_still(hub.cut_off());
        self.conversation.shows(&hub.board);
    }

    pub fn open(&mut self, thread: ThreadId, place: Option<Place>, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        self.conversation.stands_still(hub.cut_off());
        self.conversation.open(&hub.board, thread, place);
        cx.notify();
    }

    fn post(&mut self, message: Value, cx: &mut Context<Self>) {
        let (from, was_shown) = (self.thread(), self.is_shown());
        let wants = self.with_board(cx, |conversation, board| conversation.heard(message, board));
        if let Some((thread, wants)) = from.zip(wants) {
            cx.emit(PageEvent::Wants(thread, wants));
        }
        if self.is_shown() != was_shown {
            cx.notify();
        }
    }

    fn crashed(&mut self, cx: &mut Context<Self>) {
        tracing::error!("the conversation page crashed");
        self.conversation.crashed();
        cx.notify();
    }
}

#[derive(Debug, PartialEq)]
enum WebMessage {
    Posted(Value),
    Crashed,
}

async fn hear(
    posts: &mut UnboundedReceiver<WebMessage>,
    page: &WeakEntity<Page>,
    cx: &mut AsyncApp,
) {
    while let Some(heard) = posts.recv().await {
        let done = page.update(cx, |page, cx| match heard {
            WebMessage::Posted(message) => page.post(message, cx),
            WebMessage::Crashed => page.crashed(cx),
        });
        if done.is_err() {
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

fn leads_nowhere_else(page: &str) -> impl Fn(String) -> bool + use<> {
    let page = page.to_owned();
    let frames = format!("{}/", origin("meh-app", "frame"));
    move |url| url == page || url.starts_with(&frames) || url == "about:srcdoc"
}

fn is_the_page(uri: &str) -> bool {
    uri == format!("{}/", origin("meh", "page"))
}

fn listen(
    post: UnboundedSender<WebMessage>,
    names: InPage,
    key: String,
) -> impl Fn(wry::http::Request<String>) {
    move |request| {
        if is_the_page(&request.uri().to_string())
            && let Ok(message) = serde_json::from_str::<Value>(request.body())
            && (message["call"] != "ready" || message["key"] == *key)
            && !names.heard(&message)
        {
            let _ = post.send(WebMessage::Posted(message));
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

fn missing(status: u16) -> Response<Cow<'static, [u8]>> {
    answer(status, "text/plain", None, Cow::Borrowed(b"Not here."))
}

fn blob_answer(mime: &str, bytes: Vec<u8>) -> Response<Cow<'static, [u8]>> {
    let policy = Some("default-src 'none'; sandbox".into());
    answer(200, mime, policy, bytes.into())
}

fn serve_page(serves: Serves) -> Serve {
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
        serves.media(path, |found| {
            responder.respond(match found {
                Ok((mime, bytes)) => blob_answer(&mime, bytes),
                Err(not_shown) => missing(not_shown.status()),
            });
        });
    })
}

fn serve_frame(serves: Serves) -> Serve {
    Box::new(move |_, request, responder| {
        serves.frame(request.uri().path(), |found| {
            responder.respond(match found {
                Ok(page) => {
                    let (policy, html) = (Some(page.policy), page.html.into());
                    answer(200, "text/html; charset=utf-8", policy, html)
                }
                Err(_) => missing(404),
            });
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::prelude::v1::test;

    #[test]
    fn only_the_page_itself_can_say_it_is_ready() {
        let (post, mut posts) = unbounded_channel();
        let hears = listen(post, InPage::default(), "the-key".into());
        let says = |said: Value| {
            let from = format!("{}/#the-key", origin("meh", "page"));
            let request = wry::http::Request::builder().uri(from);
            hears(request.body(said.to_string()).unwrap());
        };
        says(json!({"call": "ready"}));
        says(json!({"call": "ready", "key": ""}));
        says(json!({"call": "ready", "key": "a guess"}));
        assert!(posts.try_recv().is_err());
        let ready = json!({"call": "ready", "key": "the-key"});
        says(ready.clone());
        assert_eq!(posts.try_recv().unwrap(), WebMessage::Posted(ready));
    }

    #[test]
    fn it_never_leaves_its_own_page() {
        let page = format!("{}/", origin("meh", "page"));
        let its = format!("{page}#the-key");
        let leads = leads_nowhere_else(&its);
        let frame = format!("{}/0f", origin("meh-app", "frame"));
        for url in [&*its, &frame, "about:srcdoc"] {
            assert!(leads(url.into()), "{url}");
        }
        for url in [
            &*page,
            &format!("{page}#a-guess"),
            &format!("{page}blob/x"),
            "about:blank",
            "about:srcdoc/x",
            "https://example.com/",
            "file:///etc/passwd",
            "meh://pages/",
            "data:text/html,x",
        ] {
            assert!(!leads(url.into()), "{url}");
        }
    }

    #[test]
    fn it_only_listens_to_the_conversation_page() {
        let page = origin("meh", "page");
        assert!(is_the_page(&format!("{page}/")));
        for uri in [
            &*format!("{}/", origin("meh-app", "frame")),
            "about:srcdoc",
            &format!("{page}s/"),
        ] {
            assert!(!is_the_page(uri), "{uri}");
        }
    }
}
