use crate::{app_state::AppState, ui_inspector::InPage};
use gpui_kit::*;
use meh_app_web::{
    web::Web,
    webview_sandbox::{self, Reaches},
};
use meh_client::{
    client_state::ClientState,
    conversation::{Around, Conversation, Framed, Own, ServedMedia, Serves, View, Wants},
    thread_cache::ThreadCache,
    webview_inbound::Place,
    webview_outbound::{ConversationView, Host, Platform},
};
use meh_proto::id::ThreadId;
use rand::RngExt as _;
use serde_json::Value;
use std::{
    borrow::Cow,
    ops::{Deref, DerefMut},
    rc::{Rc, Weak},
};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use wry::{RequestAsyncResponder, http::Response};

pub struct InWindow {
    pub web: Rc<Web>,
    pub key: String,
}

impl Default for InWindow {
    fn default() -> Self {
        Self {
            web: Rc::default(),
            key: format!("{:032x}", rand::rng().random::<u128>()),
        }
    }
}

fn address(key: &str) -> String {
    format!("{}/#{key}", origin("meh", "page"))
}

impl View for InWindow {
    fn run(&self, script: &str) {
        self.web.run(script);
    }

    fn reload(&self) {
        self.web.reload();
    }
}

pub struct Page {
    hub: Entity<AppState>,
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
    OpenArtifact(ThreadId, meh_proto::id::ArtifactId),
    Failed(String),
}
impl EventEmitter<PageEvent> for Page {}

impl Page {
    pub fn new(
        hub: Entity<AppState>,
        copies: ThreadCache,
        on_panel: bool,
        window: &Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let own = Own {
            host: Host {
                platform: Platform::Desktop,
                runs_pages: true,
            },
            frames: format!("{}/", origin("meh-app", "frame")),
            gates: webview_sandbox::gates(),
            this_device: "this device",
            traces: true,
        };
        let (conversation, mut came) = Conversation::new(InWindow::default(), own, copies);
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
                        if let Some((thread, artifact)) = page.conversation.take_opened_artifact() {
                            cx.emit(PageEvent::OpenArtifact(thread, artifact));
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
        let closed = Closed {
            reaches: Reaches::WhatACardNames,
            page: serve_page(serves.clone()),
            frame: serve_frame(serves),
            names: hears_names,
            key: page.read(cx).view().key.clone(),
            post,
            on_panel,
        };
        let hears = page.downgrade();
        window
            .spawn(cx, async move |cx| match closed.make(&web, cx).await {
                Ok(is_closed) => {
                    let _ = hears.update(cx, |page, cx| {
                        if !is_closed {
                            page.conversation.cannot_run_pages();
                        }
                        cx.notify();
                    });
                    while let Some(message) = posts.recv().await {
                        let heard = hears.update(cx, |page, cx| match message {
                            WebMessage::Posted(message) => page.post(message, cx),
                            WebMessage::Crashed => page.crashed(cx),
                        });
                        if heard.is_err() {
                            return;
                        }
                    }
                }
                Err(error) => {
                    let why = error.to_string();
                    let _ = hears.update(cx, |_, cx| cx.emit(PageEvent::Failed(why)));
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
        does: impl FnOnce(&mut Conversation<InWindow>, &mut ClientState) -> T,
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
        self.sync_background(cx);
    }

    pub fn set_on_panel(&mut self, on_panel: bool, cx: &App) {
        self.conversation.set_on_panel(on_panel);
        self.sync_background(cx);
    }

    fn sync_background(&self, cx: &App) {
        let colours = crate::theme::look(cx).its.colours;
        let background = if self.conversation.on_panel() {
            colours.panel
        } else {
            colours.ink
        };
        self.web().set_background(colour_rgba(background));
    }

    pub fn shows(&mut self, cx: &App) {
        let hub = self.hub.read(cx);
        self.conversation
            .set_conversation_view(ConversationView::of(hub.prefs.shows_transcript));
        self.conversation.stands_still(hub.cut_off());
        self.conversation.shows(&hub.board);
    }

    pub fn open(&mut self, thread: ThreadId, place: Option<Place>, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        self.conversation
            .set_conversation_view(ConversationView::of(hub.prefs.shows_transcript));
        self.conversation.open(&hub.board, thread, place);
        cx.notify();
    }

    fn post(&mut self, message: Value, cx: &mut Context<Self>) {
        let (from, was_shown, was_strip) = (self.thread(), self.is_shown(), self.strip_height());
        let wants = self.with_board(cx, |conversation, board| conversation.heard(message, board));
        if let Some((thread, wants)) = from.zip(wants) {
            cx.emit(PageEvent::Wants(thread, wants));
        }
        if self.is_shown() != was_shown || self.strip_height() != was_strip {
            cx.notify();
        }
    }

    fn crashed(&mut self, cx: &mut Context<Self>) {
        tracing::error!("the conversation page crashed");
        self.conversation.crashed();
        cx.notify();
    }
}

pub fn colour_rgba(colour: meh_client::theme::Colour) -> (u8, u8, u8, u8) {
    let [_, red, green, blue] = colour.0.to_be_bytes();
    (red, green, blue, 0xff)
}

#[derive(Debug, PartialEq)]
pub enum WebMessage {
    Posted(Value),
    Crashed,
}

pub struct Closed {
    pub reaches: Reaches,
    pub page: Serve,
    pub frame: Serve,
    pub names: InPage,
    pub key: String,
    pub post: UnboundedSender<WebMessage>,
    pub on_panel: bool,
}

impl Closed {
    pub async fn make(self, web: &Weak<Web>, cx: &mut AsyncWindowContext) -> anyhow::Result<bool> {
        let address = address(&self.key);
        let crashes = self.post.clone();
        let crashed = move || drop(crashes.send(WebMessage::Crashed));
        let background = cx.update(|_, cx| {
            let colours = crate::theme::look(cx).its.colours;
            if self.on_panel {
                colours.panel
            } else {
                colours.ink
            }
        })?;
        let mut context = None;
        let webview_sandbox::Inside {
            builder,
            is_closed,
            #[cfg(target_os = "linux")]
            rules,
        } = webview_sandbox::inside(self.reaches, &mut context).await;
        let builder = builder
            .with_background_color(colour_rgba(background))
            .with_incognito(true)
            .with_devtools(cfg!(debug_assertions))
            .with_asynchronous_custom_protocol("meh".into(), self.page)
            .with_asynchronous_custom_protocol("meh-app".into(), self.frame)
            .with_ipc_handler(listen(self.post, self.names, self.key))
            .with_navigation_handler(leads_nowhere_else(&address, self.reaches))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_url(address);
        let builder = if crate::ui_inspector::wanted() {
            builder.with_initialization_script_for_main_only(crate::ui_inspector::PAGE, true)
        } else {
            builder
        };
        Web::make(web, cx, builder, || {}, crashed)?;
        #[cfg(target_os = "linux")]
        if let (Some(web), Some(rules)) = (web.upgrade(), rules)
            && let Some(Err(error)) = web
                .view()
                .map(|view| webview_sandbox::close_ways_out(view, &rules))
        {
            meh_telemetry::report!(error, "pages in a conversation can't be shown");
            return Ok(false);
        }
        Ok(is_closed)
    }
}

pub const NOT_CLOSED: &str = "This system can't close it off from the network";

pub fn frame_origin() -> String {
    format!("{}/", origin("meh-app", "frame"))
}

pub fn serve_frame_host() -> Serve {
    Box::new(|_, request, responder| {
        responder.respond(match request.uri().path() {
            "/" => its_page(meh_pages::FRAME),
            _ => missing(404),
        });
    })
}

pub struct SandboxedFrame {
    pub web: Weak<Web>,
    pub key: String,
    pub names: InPage,
    pub frame: Serve,
    pub on_panel: bool,
}

impl SandboxedFrame {
    pub fn spawn<T: 'static>(
        self,
        entity: WeakEntity<T>,
        window: &Window,
        cx: &App,
        on_failed: impl FnOnce(&mut T, String, &mut Context<T>) + 'static,
        on_message: impl Fn(&mut T, &WebMessage, &mut Context<T>) + 'static,
    ) {
        let (post, mut posts) = unbounded_channel();
        let closed = Closed {
            reaches: Reaches::Nothing,
            page: serve_frame_host(),
            frame: self.frame,
            names: self.names,
            key: self.key,
            post,
            on_panel: self.on_panel,
        };
        let web = self.web;
        window
            .spawn(cx, async move |cx| {
                let made = closed.make(&web, cx).await;
                let why = match made {
                    Ok(true) => None,
                    Ok(false) => Some(NOT_CLOSED.to_owned()),
                    Err(error) => Some(error.to_string()),
                };
                if let Some(why) = why {
                    let _ = entity.update(cx, |this, cx| on_failed(this, why, cx));
                    return;
                }
                while let Some(message) = posts.recv().await {
                    let heard = entity.update(cx, |this, cx| on_message(this, &message, cx));
                    if heard.is_err() {
                        return;
                    }
                }
            })
            .detach();
    }
}

pub fn render_frame_region(region: &crate::panel::Region) -> AnyElement {
    let region = region.clone();
    let its = canvas(move |at, _, _| region.set(Some(at)), |_, (), _, _| {});
    let above_the_round_corners = div().size_full().pb(px(8.));
    above_the_round_corners
        .child(its.size_full())
        .into_any_element()
}

pub fn origin(scheme: &str, host: &str) -> String {
    if cfg!(windows) {
        format!("http://{scheme}.localhost")
    } else {
        format!("{scheme}://{host}")
    }
}

fn leads_nowhere_else(page: &str, reaches: Reaches) -> impl Fn(String) -> bool + use<> {
    let page = page.to_owned();
    let frames = format!("{}/", origin("meh-app", "frame"));
    let has_cards = reaches == Reaches::WhatACardNames;
    move |url| url == page || url.starts_with(&frames) || has_cards && url == "about:srcdoc"
}

fn is_the_page(uri: &str) -> bool {
    uri == format!("{}/", origin("meh", "page"))
}

fn needs_key(message: &Value) -> bool {
    let is_ready = message["call"] == "ready" || message["type"] == "ready";
    is_ready || message.get("look").is_some() || message.get("token").is_none()
}

fn listen(
    post: UnboundedSender<WebMessage>,
    names: InPage,
    key: String,
) -> impl Fn(wry::http::Request<String>) {
    move |request| {
        if is_the_page(&request.uri().to_string())
            && let Ok(message) = serde_json::from_str::<Value>(request.body())
            && (!needs_key(&message) || message["key"] == *key)
            && !names.heard(&message)
        {
            let _ = post.send(WebMessage::Posted(message));
        }
    }
}

pub type Serve =
    Box<dyn Fn(&str, wry::http::Request<Vec<u8>>, RequestAsyncResponder) + Send + Sync>;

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

pub fn missing(status: u16) -> Response<Cow<'static, [u8]>> {
    answer(status, "text/plain", None, Cow::Borrowed(b"Not here."))
}

fn media_answer(served: ServedMedia) -> Response<Cow<'static, [u8]>> {
    let mut response = Response::builder()
        .status(served.status)
        .header("Content-Type", served.mime)
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .header("Content-Security-Policy", "default-src 'none'; sandbox")
        .header("Content-Length", served.bytes.len().to_string());
    if served.accept_ranges {
        response = response.header("Accept-Ranges", "bytes");
    }
    if let Some(range) = served.content_range {
        response = response.header("Content-Range", range);
    }
    response.body(served.bytes.into()).unwrap_or_default()
}

const HTML: &str = "text/html; charset=utf-8";

pub fn its_page(html: &'static str) -> Response<Cow<'static, [u8]>> {
    answer(200, HTML, None, Cow::Borrowed(html.as_bytes()))
}

pub fn its_frame(page: Framed) -> Response<Cow<'static, [u8]>> {
    answer(200, HTML, Some(page.policy), page.html.into())
}

fn serve_page(serves: Serves) -> Serve {
    Box::new(move |_, request, responder| {
        let path = request.uri().path();
        if path == "/" {
            return responder.respond(its_page(meh_pages::CONVERSATION));
        }
        let range = request
            .headers()
            .get("range")
            .and_then(|value| value.to_str().ok());
        serves.media_range(path, range, |found| {
            responder.respond(match found {
                Ok(served) => media_answer(served),
                Err(not_shown) => missing(not_shown.status()),
            });
        });
    })
}

fn serve_frame(serves: Serves) -> Serve {
    Box::new(move |_, request, responder| {
        serves.frame(request.uri().path(), |found| {
            responder.respond(match found {
                Ok(page) => its_frame(page),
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
        says(json!({"type": "ready", "key": "a guess"}));
        assert!(posts.try_recv().is_err());
        for ready in ["call", "type"].map(|tag| json!({tag: "ready", "key": "the-key"})) {
            says(ready.clone());
            assert_eq!(posts.try_recv().unwrap(), WebMessage::Posted(ready));
        }
    }

    #[test]
    fn a_frame_that_passes_for_the_page_is_refused_without_the_key_or_the_token() {
        let (post, mut posts) = unbounded_channel();
        let hears = listen(post, InPage::default(), "the-key".into());
        let says = |said: &Value| {
            let page = format!("{}/", origin("meh", "page"));
            let request = wry::http::Request::builder().uri(page);
            hears(request.body(said.to_string()).unwrap());
        };
        let resumes = json!({"call": "resume"});
        let presses = json!({"type": "message", "document": 1, "message": "{}"});
        let looks = json!({"look": []});
        let looks_with_a_token = json!({"look": [], "token": "a guess"});
        let is_ready = json!({"call": "ready", "token": "a guess"});
        for said in [&resumes, &presses, &looks, &looks_with_a_token, &is_ready] {
            says(said);
            let mut guesses = said.clone();
            guesses["key"] = "a guess".into();
            says(&guesses);
            assert!(posts.try_recv().is_err(), "{said}");
        }
        let guesses = json!({"call": "resume", "token": "a guess"});
        says(&guesses);
        let WebMessage::Posted(passed) = posts.try_recv().unwrap() else {
            panic!("it's checked where the token is known");
        };
        let open = Some(ThreadId::made_at(1));
        assert_eq!(
            meh_client::webview_inbound::hear(passed, "the-token", open),
            None
        );
        let own = json!({"call": "resume", "token": "the-token"});
        assert!(meh_client::webview_inbound::hear(own, "the-token", open).is_some());
    }

    #[test]
    fn it_never_leaves_its_own_page() {
        let page = format!("{}/", origin("meh", "page"));
        let its = format!("{page}#the-key");
        let leads = leads_nowhere_else(&its, Reaches::WhatACardNames);
        let frame = format!("{}/0f", origin("meh-app", "frame"));
        for url in [&*its, &frame, "about:srcdoc"] {
            assert!(leads(url.into()), "{url}");
        }
        let of_an_extension = leads_nowhere_else(&its, Reaches::Nothing);
        assert!(of_an_extension(frame.clone()) && !of_an_extension("about:srcdoc".into()));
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
