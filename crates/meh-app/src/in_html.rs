use crate::{
    fence::Reaches,
    names::InPage,
    page::{Closed, InWindow, Serve, WebMessage, its_frame, its_page, missing, origin},
    panel::Region,
    shell::Shell,
    web::Web,
};
use gpui_kit::*;
use meh_client::in_html::{Html, Key, On, Page, ServesPages, Wants};
use meh_link::api::views::Looked;
use serde_json::Value;
use std::{
    ops::{Deref, DerefMut},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc::unbounded_channel;

const STAYS_UNSEEN_FOR: Duration = Duration::from_secs(60);
const NOT_CLOSED: &str = "This system can't close it off from the network";

pub struct Frame {
    html: Html<InWindow>,
    names: InPage,
}

pub enum FrameEvent {
    Wants(Wants),
    Failed(String),
}

impl EventEmitter<FrameEvent> for Frame {}

impl Deref for Frame {
    type Target = Html<InWindow>;

    fn deref(&self) -> &Self::Target {
        &self.html
    }
}

impl DerefMut for Frame {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.html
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

fn serve_pages(serves: ServesPages) -> Serve {
    Box::new(move |_, request, responder| {
        responder.respond(its_frame(serves.frame(request.uri().path())));
    })
}

impl Frame {
    fn new(window: &Window, cx: &mut App) -> Entity<Self> {
        let frames = format!("{}/", origin("meh-app", "frame"));
        let html = Html::new(InWindow::default(), frames, meh_pages::BEFORE_A_VIEW);
        let web = Rc::downgrade(&html.view().web);
        let names = InPage::default();
        let (post, mut posts) = unbounded_channel();
        let closed = Closed {
            reaches: Reaches::Nothing,
            page: serve_host(),
            frame: serve_pages(html.serves().clone()),
            names: names.clone(),
            key: html.view().key.clone(),
            post,
        };
        let frame = cx.new(|_| Self { html, names });
        let hears = frame.downgrade();
        window
            .spawn(cx, async move |cx| {
                let made = closed.make(&web, cx).await;
                let why = match made {
                    Ok(true) => None,
                    Ok(false) => Some(NOT_CLOSED.to_owned()),
                    Err(error) => Some(error.to_string()),
                };
                if let Some(why) = why {
                    let _ = hears.update(cx, |_, cx| cx.emit(FrameEvent::Failed(why)));
                    return;
                }
                while let Some(message) = posts.recv().await {
                    let WebMessage::Posted(message) = message else {
                        continue;
                    };
                    let heard = hears.update(cx, |frame, cx| frame.hears(&message, cx));
                    if heard.is_err() {
                        return;
                    }
                }
            })
            .detach();
        frame
    }

    fn hears(&mut self, message: &Value, cx: &mut Context<Self>) {
        if let Some(wants) = self.html.heard(message) {
            cx.emit(FrameEvent::Wants(wants));
        }
        cx.notify();
    }

    fn web(&self) -> Rc<Web> {
        self.html.view().web.clone()
    }
}

type Of = (Arc<Looked>, On, Value);

struct There {
    frame: Entity<Frame>,
    _watching: [Subscription; 2],
}

#[derive(Default)]
pub struct InHtml {
    there: Option<There>,
    region: Region,
    failed: Option<String>,
    of: Option<Of>,
    goes: Option<Task<()>>,
}

impl InHtml {
    pub fn webs(&self, cx: &App) -> Option<(Rc<Web>, Region)> {
        let there = self.there.as_ref()?;
        Some((there.frame.read(cx).web(), self.region.clone()))
    }

    pub fn names(&self, cx: &App) -> Option<(InPage, Region, Option<String>)> {
        let frame = self.there.as_ref()?.frame.read(cx);
        frame
            .is_shown()
            .then(|| (frame.names.clone(), self.region.clone(), None))
    }

    fn frame(&self) -> Option<&Entity<Frame>> {
        self.there.as_ref().map(|its| &its.frame)
    }

    pub fn with<T>(
        &self,
        cx: &mut Context<Shell>,
        does: impl FnOnce(&mut Html<InWindow>) -> T,
    ) -> Option<T> {
        let frame = self.frame()?;
        Some(frame.update(cx, |frame, _| does(&mut frame.html)))
    }

    pub fn is_shown(&self, cx: &App) -> bool {
        self.key(cx).is_some()
    }

    pub fn is_the_same(&self, looked: &Arc<Looked>, on: On, at: &Value) -> bool {
        let its = self.of.as_ref();
        its.is_some_and(|its| Arc::ptr_eq(&its.0, looked) && its.1 == on && its.2 == *at)
    }

    pub fn at(&self) -> Option<&Value> {
        self.of.as_ref().map(|(_, _, at)| at)
    }

    pub fn why_not(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    pub fn key(&self, cx: &App) -> Option<Key> {
        self.frame()?.read(cx).shows_in().cloned()
    }

    pub fn looks(&self, cx: &mut Context<Shell>) {
        let look = crate::look::look(cx).its;
        self.with(cx, |html| html.looks(&look));
    }

    pub fn leaves(&mut self, cx: &mut Context<Shell>) {
        (self.of, self.failed) = (None, None);
        let Some(frame) = self.frame().cloned() else {
            return;
        };
        if frame.read(cx).shows_in().is_none() {
            return;
        }
        frame.update(cx, |frame, _| frame.leaves());
        self.goes = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(STAYS_UNSEEN_FOR).await;
            let _ = shell.update(cx, |shell, _| shell.html.there = None);
        }));
    }

    pub fn shows(&mut self, page: Page, of: Of, window: &mut Window, cx: &mut Context<Shell>) {
        self.goes = None;
        self.of = Some(of);
        if self.failed.is_some() {
            return;
        }
        let there = self.there.get_or_insert_with(|| {
            let frame = Frame::new(window, cx);
            let hears =
                cx.subscribe_in(&frame, window, |shell, _, event, window, cx| match event {
                    FrameEvent::Wants(wants) => shell.html_wants(wants, window, cx),
                    FrameEvent::Failed(why) => {
                        shell.html.there = None;
                        shell.html.failed = Some(why.clone());
                        cx.notify();
                    }
                });
            let changed = cx.observe(&frame, |_, _, cx| cx.notify());
            There {
                frame,
                _watching: [hears, changed],
            }
        });
        let look = crate::look::look(cx).its;
        there.frame.update(cx, |frame, _| {
            frame.looks(&look);
            frame.shows(page);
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
