use crate::{
    app_state::AppState,
    page::{Page, PageEvent},
    panel::Region,
    ui,
};
use gpui_kit::*;
use meh_app_web::web::Web;
use meh_client::{
    conversation::{Waiting, Wants},
    link::Link,
    query::SAYS_LOADING_AFTER,
    webview_inbound::{BlockRef, GalleryItem},
};
use meh_link::copy::sentence;
use meh_proto::id::ThreadId;
use std::rc::Rc;

pub enum BlockViewerEvent {
    Wants {
        page: Entity<Page>,
        thread: ThreadId,
        wants: Wants,
    },
    Failed(String),
}

impl EventEmitter<BlockViewerEvent> for BlockViewer {}

pub struct BlockViewerHost<'a> {
    pub link: &'a Link,
    pub thread: ThreadId,
    pub hub: &'a Entity<AppState>,
    pub on_panel: bool,
}

pub struct BlockViewer {
    pub page: Entity<Page>,
    pub bounds: Region,
    has_waited: bool,
    _watching: [Subscription; 2],
}

impl BlockViewer {
    pub fn new(
        at: BlockRef,
        host: BlockViewerHost<'_>,
        main_page: &Entity<Page>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let copies = host.hub.read(cx).copies.clone();
        let page = Page::new(host.hub.clone(), copies, host.on_panel, window, cx);
        let known = main_page.read(cx);
        let known = known
            .event_at(at.seq)
            .filter(|_| known.thread() == Some(host.thread));
        page.update(cx, |page, _| {
            page.open_only(host.link, host.thread, at, known)
        });
        Self::setup(page, host.on_panel, window, cx)
    }

    pub fn new_file(
        path: String,
        mime: String,
        size: u64,
        host: BlockViewerHost<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let copies = host.hub.read(cx).copies.clone();
        let page = Page::new(host.hub.clone(), copies, host.on_panel, window, cx);
        page.update(cx, |page, _| {
            page.open_file(host.link, host.thread, path, mime, size)
        });
        Self::setup(page, host.on_panel, window, cx)
    }

    pub fn new_gallery(
        items: Vec<GalleryItem>,
        at: usize,
        host: BlockViewerHost<'_>,
        main_page: &Entity<Page>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let copies = host.hub.read(cx).copies.clone();
        let page = Page::new(host.hub.clone(), copies, host.on_panel, window, cx);
        let known = main_page.read(cx);
        let events = if known.thread() == Some(host.thread) {
            known.events_for_gallery(&items)
        } else {
            vec![]
        };
        page.update(cx, |page, _| {
            page.open_gallery(host.link, host.thread, items, at, events)
        });
        Self::setup(page, host.on_panel, window, cx)
    }

    fn setup(
        page: Entity<Page>,
        on_panel: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        page.update(cx, |page, cx| {
            page.set_bottom_corners(false, false);
            page.set_on_panel(on_panel, cx);
        });
        cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |large, cx| {
                cx.background_executor().timer(SAYS_LOADING_AFTER).await;
                let _ = large.update(cx, |large, cx| {
                    large.has_waited = true;
                    cx.notify();
                });
            })
            .detach();
            let said = cx.subscribe_in(&page, window, |_, page, event, _, cx| match event {
                PageEvent::Wants(thread, wants) => cx.emit(BlockViewerEvent::Wants {
                    page: page.clone(),
                    thread: *thread,
                    wants: wants.clone(),
                }),
                PageEvent::OpenArtifact(_, _) => {}
                PageEvent::Failed(why) => cx.emit(BlockViewerEvent::Failed(why.clone())),
            });
            let changed = cx.observe(&page, |_, _, cx| cx.notify());
            Self {
                page,
                bounds: Rc::default(),
                has_waited: false,
                _watching: [said, changed],
            }
        })
    }

    pub fn show_at(&self, at: usize, cx: &mut Context<Self>) {
        self.page.update(cx, |page, _| page.show_at(at));
    }

    pub fn refresh_file(&self, cx: &mut Context<Self>) {
        self.page.update(cx, |page, _| page.refresh_file());
    }

    pub fn set_on_panel(&self, on_panel: bool, cx: &mut Context<Self>) {
        self.page
            .update(cx, |page, cx| page.set_on_panel(on_panel, cx));
    }

    pub fn web(&self, cx: &App) -> Rc<Web> {
        self.page.read(cx).web().clone()
    }

    pub fn is_retryable(&self, cx: &App) -> bool {
        let page = self.page.read(cx);
        page.cant_show().is_some() && page.waiting() != Waiting::Crashed
    }

    pub fn render(&self, cx: &App) -> AnyElement {
        let page = self.page.read(cx);
        let is_late = self.has_waited && !page.shows_only_one();
        let says = page.cant_show().map(sentence);
        if let Some(says) = says.or_else(|| is_late.then(|| "Loading.".to_owned())) {
            return ui::quiet(says, cx).px(px(16.)).into_any_element();
        }
        let bounds = self.bounds.clone();
        canvas(move |at, _, _| bounds.set(Some(at)), |_, (), _, _| {})
            .size_full()
            .into_any_element()
    }
}
