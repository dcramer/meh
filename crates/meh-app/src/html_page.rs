use crate::{
    fence::Reaches,
    names::InPage,
    page::{Closed, InWindow, Serve, WebMessage, its_frame, its_page, missing, origin},
    panel::Region,
    shell::Shell,
    web::Web,
};
use gpui_kit::*;
use meh_client::html_page::{Page, PageAction, PageHost, PageKey, PageLocation, PageServer};
use meh_link::api::views::Looked;
use serde_json::Value;
use std::{
    ops::{Deref, DerefMut},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc::unbounded_channel;

const KEEPS_HOST_FOR: Duration = Duration::from_secs(60);
const MAX_HISTORY: usize = 50;
const NOT_CLOSED: &str = "This system can't close it off from the network";

pub struct Frame {
    host: PageHost<InWindow>,
    names: InPage,
}

pub enum HostEvent {
    Action(PageAction),
    Failed(String),
}

impl EventEmitter<HostEvent> for Frame {}

impl Deref for Frame {
    type Target = PageHost<InWindow>;

    fn deref(&self) -> &Self::Target {
        &self.host
    }
}

impl DerefMut for Frame {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.host
    }
}

fn serve_host() -> Serve {
    Box::new(|_, request, responder| {
        responder.respond(match request.uri().path() {
            "/" => its_page(meh_pages::FRAME),
            _ => missing(404),
        });
    })
}

fn serve_pages(server: PageServer) -> Serve {
    Box::new(move |_, request, responder| {
        responder.respond(its_frame(server.frame(request.uri().path())));
    })
}

impl Frame {
    fn new(window: &Window, cx: &mut App) -> Entity<Self> {
        let frames = format!("{}/", origin("meh-app", "frame"));
        let host = PageHost::new(InWindow::default(), frames, meh_pages::VIEW_HEAD);
        let web = Rc::downgrade(&host.view().web);
        let names = InPage::default();
        let (post, mut posts) = unbounded_channel();
        let closed = Closed {
            reaches: Reaches::Nothing,
            page: serve_host(),
            frame: serve_pages(host.server().clone()),
            names: names.clone(),
            key: host.view().key.clone(),
            post,
        };
        let frame = cx.new(|_| Self { host, names });
        let receiver = frame.downgrade();
        window
            .spawn(cx, async move |cx| {
                let made = closed.make(&web, cx).await;
                let why = match made {
                    Ok(true) => None,
                    Ok(false) => Some(NOT_CLOSED.to_owned()),
                    Err(error) => Some(error.to_string()),
                };
                if let Some(why) = why {
                    let _ = receiver.update(cx, |_, cx| cx.emit(HostEvent::Failed(why)));
                    return;
                }
                while let Some(message) = posts.recv().await {
                    let heard = receiver.update(cx, |frame, cx| frame.receive(&message, cx));
                    if heard.is_err() {
                        return;
                    }
                }
            })
            .detach();
        frame
    }

    fn receive(&mut self, message: &WebMessage, cx: &mut Context<Self>) {
        match message {
            WebMessage::Posted(message) => {
                if let Some(action) = self.host.handle_message(message) {
                    cx.emit(HostEvent::Action(action));
                }
            }
            WebMessage::Crashed => {
                tracing::error!("an extension's page crashed");
                self.host.crashed();
            }
        }
        cx.notify();
    }

    fn web(&self) -> Rc<Web> {
        self.host.view().web.clone()
    }
}

type Source = (Arc<Looked>, PageLocation, Value);

#[derive(Clone)]
pub struct History {
    extension: String,
    location: PageLocation,
    steps: Vec<Value>,
}

struct There {
    frame: Entity<Frame>,
    _watching: [Subscription; 2],
}

#[derive(Default)]
pub struct HtmlView {
    there: Option<There>,
    region: Region,
    failed: Option<String>,
    source: Option<Source>,
    pub history: Option<History>,
    pub previous: Option<History>,
    takes_focus: bool,
    unloading: Option<Task<()>>,
}

impl HtmlView {
    pub fn webs(&self, cx: &App) -> Option<(Rc<Web>, Region)> {
        let there = self.there.as_ref()?;
        Some((there.frame.read(cx).web(), self.region.clone()))
    }

    pub fn names(&self, cx: &App) -> Option<(InPage, Region, Option<String>)> {
        let frame = self.there.as_ref()?.frame.read(cx);
        frame
            .is_visible()
            .then(|| (frame.names.clone(), self.region.clone(), None))
    }

    fn frame(&self) -> Option<&Entity<Frame>> {
        self.there.as_ref().map(|its| &its.frame)
    }

    pub fn with_host<T>(
        &self,
        cx: &mut Context<Shell>,
        run: impl FnOnce(&mut PageHost<InWindow>) -> T,
    ) -> Option<T> {
        let frame = self.frame()?;
        Some(frame.update(cx, |frame, _| run(&mut frame.host)))
    }

    pub fn is_visible(&self, cx: &App) -> bool {
        self.key(cx).is_some()
    }

    pub fn is_the_same(&self, looked: &Arc<Looked>, location: PageLocation, at: &Value) -> bool {
        let its = self.source.as_ref();
        its.is_some_and(|its| Arc::ptr_eq(&its.0, looked) && its.1 == location && its.2 == *at)
    }

    fn steps(&self, key: &PageKey) -> Option<&Vec<Value>> {
        let its = self.history.as_ref();
        let its =
            its.filter(|its| (&its.extension, its.location) == (&key.extension, key.location));
        its.map(|its| &its.steps)
    }

    pub fn history_after(
        &self,
        (from, to): (&Value, &Value),
        replace: bool,
        cx: &App,
    ) -> Option<History> {
        let key = self.key(cx)?;
        let from_the_start = || match from.is_null() {
            true => vec![],
            false => vec![Value::Null],
        };
        let mut steps = self.steps(&key).cloned().unwrap_or_else(from_the_start);
        if !replace {
            steps.push(from.clone());
        }
        if to.is_null() {
            steps.clear();
        }
        let extra = steps.len().saturating_sub(MAX_HISTORY);
        steps.drain(..extra);
        Some(History {
            extension: key.extension,
            location: key.location,
            steps,
        })
    }

    pub fn back(&self, up: Option<&Value>, cx: &App) -> Option<(Option<Value>, Option<History>)> {
        self.steps(&self.key(cx)?)?;
        let mut history = self.history.clone();
        let last = history.as_mut().and_then(|its| its.steps.pop());
        let is_last = up.is_none() || last.as_ref() == up;
        Some((up.cloned().or(last), history.filter(|_| is_last)))
    }

    pub fn focus_once_loaded(&mut self, cx: &mut Context<Shell>) {
        if std::mem::take(&mut self.takes_focus)
            && let Some(frame) = self.frame()
        {
            frame.read(cx).web().focus();
            frame.read(cx).focus();
        }
    }

    pub fn at(&self) -> Option<&Value> {
        self.source.as_ref().map(|(_, _, at)| at)
    }

    pub fn problem<'a>(&'a self, cx: &'a App) -> Option<&'a str> {
        let host = self.frame().and_then(|frame| frame.read(cx).problem());
        self.failed.as_deref().or(host)
    }

    pub fn key(&self, cx: &App) -> Option<PageKey> {
        self.frame()?.read(cx).key().cloned()
    }

    pub fn update_look(&self, cx: &mut Context<Shell>) {
        let look = crate::look::look(cx).its;
        self.with_host(cx, |host| host.set_look(&look));
    }

    pub fn unload(&mut self, cx: &mut Context<Shell>) {
        (self.source, self.failed, self.takes_focus) = (None, None, false);
        let Some(frame) = self.frame().cloned() else {
            return;
        };
        if frame.read(cx).key().is_none() {
            return;
        }
        frame.update(cx, |frame, _| frame.unload());
        self.unloading = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(KEEPS_HOST_FOR).await;
            let _ = shell.update(cx, |shell, _| shell.html.there = None);
        }));
    }

    pub fn show(
        &mut self,
        page: Page,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        self.unloading = None;
        let is_full = !matches!(source.1, PageLocation::Thread(_));
        self.takes_focus |= is_full && self.source.is_none();
        self.source = Some(source);
        if self.failed.is_some() {
            return;
        }
        let there = self.there.get_or_insert_with(|| {
            let frame = Frame::new(window, cx);
            let receiver =
                cx.subscribe_in(&frame, window, |shell, _, event, window, cx| match event {
                    HostEvent::Action(action) => shell.handle_page_action(action, window, cx),
                    HostEvent::Failed(why) => {
                        shell.html.there = None;
                        shell.html.failed = Some(why.clone());
                        cx.notify();
                    }
                });
            let changed = cx.observe(&frame, |_, _, cx| cx.notify());
            There {
                frame,
                _watching: [receiver, changed],
            }
        });
        let look = crate::look::look(cx).its;
        there.frame.update(cx, |frame, _| {
            frame.set_look(&look);
            frame.show(page);
        });
    }

    pub fn render(&self) -> AnyElement {
        let region = self.region.clone();
        let its = canvas(move |at, _, _| region.set(Some(at)), |_, (), _, _| {});
        let above_the_round_corners = div().size_full().pb(px(8.));
        above_the_round_corners
            .child(its.size_full())
            .into_any_element()
    }
}
