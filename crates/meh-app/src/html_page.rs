use crate::{
    page::{Closed, InWindow, Serve, WebMessage, its_frame, its_page, missing, origin},
    panel::Region,
    ui_inspector::InPage,
};
use gpui_kit::*;
use meh_app_web::{web::Web, webview_sandbox::Reaches};
use meh_client::html_page::{Page, PageAction, PageHost, PageKey, PageLocation, PageServer};
use meh_link::api::views::Looked;
use meh_proto::extension::PageId;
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
    fn new(on_panel: bool, window: &Window, cx: &mut App) -> Entity<Self> {
        let frames = format!("{}/", origin("meh-app", "frame"));
        let host = PageHost::new(
            InWindow::default(),
            frames,
            meh_pages::VIEW_HEAD,
            meh_proto::ui::html_page::Platform::Desktop,
        );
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
            on_panel,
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
                let before = (self.host.is_visible(), self.host.problem());
                let action = self.host.handle_message(message);
                let is_the_same = before == (self.host.is_visible(), self.host.problem());
                if action.is_none() && is_the_same {
                    return;
                }
                if let Some(action) = action {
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

pub enum HtmlViewEvent {
    Action {
        frame: WeakEntity<Frame>,
        action: PageAction,
    },
}

impl EventEmitter<HtmlViewEvent> for HtmlView {}

type Source = (Arc<Looked>, Option<PageId>, PageLocation, Value);

#[derive(Clone)]
pub struct History {
    extension: String,
    page: Option<PageId>,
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
    paused: bool,
    on_panel: bool,
    unloading: Option<Task<()>>,
}

impl HtmlView {
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|_| Self::default())
    }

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

    pub fn has_host(&self) -> bool {
        self.there.is_some()
    }

    fn frame(&self) -> Option<&Entity<Frame>> {
        self.there.as_ref().map(|its| &its.frame)
    }

    pub fn with_host<T>(
        &self,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut PageHost<InWindow>) -> T,
    ) -> Option<T> {
        let frame = self.frame()?;
        Some(frame.update(cx, |frame, _| run(&mut frame.host)))
    }

    pub fn is_visible(&self, cx: &App) -> bool {
        self.key(cx).is_some()
    }

    pub fn is_the_same(
        &self,
        looked: &Arc<Looked>,
        page: Option<PageId>,
        location: PageLocation,
        at: &Value,
    ) -> bool {
        let its = self.source.as_ref();
        its.is_some_and(|its| {
            Arc::ptr_eq(&its.0, looked) && its.1 == page && its.2 == location && its.3 == *at
        })
    }

    fn steps(&self, key: &PageKey) -> Option<&Vec<Value>> {
        let its = self.history.as_ref();
        let its = its.filter(|its| {
            (&its.extension, its.page, its.location) == (&key.extension, key.page, key.location)
        });
        its.map(|its| &its.steps)
    }

    fn history_after_for(
        &self,
        key: PageKey,
        (from, to): (&Value, &Value),
        replace: bool,
    ) -> History {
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
        History {
            extension: key.extension,
            page: key.page,
            location: key.location,
            steps,
        }
    }

    pub fn history_after(
        &self,
        (from, to): (&Value, &Value),
        replace: bool,
        cx: &App,
    ) -> Option<History> {
        let key = self.key(cx)?;
        Some(self.history_after_for(key, (from, to), replace))
    }

    fn back_for(
        &self,
        key: &PageKey,
        up: Option<&Value>,
    ) -> Option<(Option<Value>, Option<History>)> {
        self.steps(key)?;
        let mut history = self.history.clone();
        let last = history.as_mut().and_then(|its| its.steps.pop());
        let is_last = up.is_none() || last.as_ref() == up;
        Some((up.cloned().or(last), history.filter(|_| is_last)))
    }

    pub fn back(&self, up: Option<&Value>, cx: &App) -> Option<(Option<Value>, Option<History>)> {
        self.back_for(&self.key(cx)?, up)
    }

    pub fn focus_once_loaded(&mut self, cx: &mut App) {
        if std::mem::take(&mut self.takes_focus)
            && let Some(frame) = self.frame()
        {
            frame.read(cx).web().focus();
            frame.read(cx).focus();
        }
    }

    pub fn at(&self) -> Option<&Value> {
        self.source.as_ref().map(|(_, _, _, at)| at)
    }

    pub fn problem<'a>(&'a self, cx: &'a App) -> Option<&'a str> {
        let host = self.frame().and_then(|frame| frame.read(cx).problem());
        self.failed.as_deref().or(host)
    }

    pub fn key(&self, cx: &App) -> Option<PageKey> {
        self.frame()?.read(cx).key().cloned()
    }

    fn page_look(&self, cx: &App) -> meh_client::theme::ThemePalette {
        let look = crate::theme::look(cx).its;
        if self.on_panel {
            look.for_panel_page()
        } else {
            look
        }
    }

    pub fn set_on_panel(&mut self, on_panel: bool, cx: &mut Context<Self>) {
        if self.on_panel != on_panel {
            self.on_panel = on_panel;
            self.update_look(cx);
        }
    }

    pub fn update_look(&self, cx: &mut Context<Self>) {
        let look = self.page_look(cx);
        let background = crate::page::colour_rgba(look.colours.ink);
        self.with_host(cx, |host| {
            host.view().web.set_background(background);
            host.set_look(&look);
        });
    }

    pub fn set_covered(&self, is_covered: bool, cx: &mut Context<Self>) {
        self.with_host(cx, |host| host.set_covered(is_covered));
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.paused = true;
        if let Some(frame) = self.frame().cloned() {
            frame.update(cx, |frame, _| frame.pause());
        }
    }

    pub fn resume(&mut self, cx: &mut Context<Self>) {
        self.paused = false;
        if let Some(frame) = self.frame().cloned() {
            frame.update(cx, |frame, _| frame.resume());
        }
    }

    pub fn unload(&mut self, cx: &mut Context<Self>) {
        (self.source, self.failed, self.takes_focus) = (None, None, false);
        let Some(frame) = self.frame().cloned() else {
            return;
        };
        if frame.read(cx).key().is_none() {
            return;
        }
        frame.update(cx, |frame, _| frame.unload());
        self.unloading = Some(cx.spawn(async move |html, cx| {
            cx.background_executor().timer(KEEPS_HOST_FOR).await;
            let _ = html.update(cx, |html, _| html.there = None);
        }));
    }

    pub fn show(
        &mut self,
        page: Page,
        source: Source,
        is_fresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.unloading = None;
        let is_full = !matches!(source.2, PageLocation::Thread(_));
        self.takes_focus |= is_full && self.source.is_none();
        self.source = Some(source);
        if self.failed.is_some() {
            return;
        }
        let paused = self.paused;
        let on_panel = self.on_panel;
        let look = self.page_look(cx);
        let there = self.there.get_or_insert_with(|| {
            let frame = Frame::new(on_panel, window, cx);
            let receiver =
                cx.subscribe_in(&frame, window, |html, frame, event, _, cx| match event {
                    HostEvent::Action(action) => cx.emit(HtmlViewEvent::Action {
                        frame: frame.downgrade(),
                        action: action.clone(),
                    }),
                    HostEvent::Failed(why) => {
                        html.there = None;
                        html.failed = Some(why.clone());
                        cx.notify();
                    }
                });
            let changed = cx.observe(&frame, |_, _, cx| cx.notify());
            There {
                frame,
                _watching: [receiver, changed],
            }
        });
        let background = crate::page::colour_rgba(look.colours.ink);
        there.frame.update(cx, |frame, _| {
            if paused {
                frame.pause();
            }
            frame.web().set_background(background);
            frame.set_look(&look);
            frame.show_fresh(page, is_fresh);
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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::views::Saw;
    use meh_proto::{
        id::DeviceId,
        ui::{Around, View},
    };
    use serde_json::json;
    use std::prelude::v1::test;

    fn key(page: Option<&str>) -> PageKey {
        PageKey {
            gateway: DeviceId::made_at(1),
            extension: "sentry".into(),
            page: page.map(|id| id.parse().unwrap()),
            from: "a".into(),
            location: PageLocation::Account,
            hash: String::new(),
        }
    }

    #[test]
    fn history_and_source_do_not_cross_pages_of_the_same_extension() {
        let default_key = key(None);
        let traces_key = key(Some("traces"));
        let mut view = HtmlView::default();

        view.history = Some(view.history_after_for(
            default_key.clone(),
            (&Value::Null, &json!({"issue": 1})),
            false,
        ));
        assert_eq!(
            view.back_for(&default_key, None).map(|(to, _)| to),
            Some(Some(Value::Null))
        );
        assert!(
            view.back_for(&traces_key, None).is_none(),
            "named page must not use default page history"
        );

        let traces_history = view.history_after_for(
            traces_key.clone(),
            (&json!({"trace": "a"}), &json!({"trace": "b"})),
            false,
        );
        assert_eq!(traces_history.page, traces_key.page);
        assert_eq!(
            traces_history.steps,
            vec![Value::Null, json!({"trace": "a"})]
        );

        let looked = Arc::new(Looked {
            is: Saw::View(Box::new(View::nothing(""))),
            around: Around::default(),
            from: "a".into(),
            as_of: String::new(),
            page: None,
        });
        view.source = Some((looked.clone(), None, PageLocation::Account, Value::Null));
        assert!(view.is_the_same(&looked, None, PageLocation::Account, &Value::Null));
        assert!(!view.is_the_same(
            &looked,
            traces_key.page,
            PageLocation::Account,
            &Value::Null
        ));
    }
}
