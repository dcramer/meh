use crate::{
    page::{Page, PageEvent},
    panel::Region,
    shell::Shell,
    ui,
    web::Web,
};
use gpui_kit::*;
use meh_client::{
    conversation::Waiting,
    link::Link,
    query::SAYS_LOADING_AFTER,
    said::{BlockRef, GalleryItem},
};
use meh_link::words::sentence;
use meh_proto::id::ThreadId;
use std::rc::Rc;

pub struct Large {
    pub page: Entity<Page>,
    pub bounds: Region,
    has_waited: bool,
    _watching: [Subscription; 2],
}

impl Large {
    pub fn new(
        at: BlockRef,
        (link, thread): (&Link, ThreadId),
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let copies = shell.hub.read(cx).copies.clone();
        let page = Page::new(shell.hub.clone(), copies, window, cx);
        let known = shell.page.read(cx);
        let known = known
            .event_at(at.seq)
            .filter(|_| known.thread() == Some(thread));
        page.update(cx, |page, _| page.open_only(link, thread, at, known));
        Self::setup(page, window, cx)
    }

    pub fn new_file(
        path: String,
        mime: String,
        size: u64,
        (link, thread): (&Link, ThreadId),
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let copies = shell.hub.read(cx).copies.clone();
        let page = Page::new(shell.hub.clone(), copies, window, cx);
        page.update(cx, |page, _| page.open_file(link, thread, path, mime, size));
        Self::setup(page, window, cx)
    }

    pub fn new_gallery(
        items: Vec<GalleryItem>,
        at: usize,
        (link, thread): (&Link, ThreadId),
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let copies = shell.hub.read(cx).copies.clone();
        let page = Page::new(shell.hub.clone(), copies, window, cx);
        let known = shell.page.read(cx);
        let events = if known.thread() == Some(thread) {
            known.events_for_gallery(&items)
        } else {
            vec![]
        };
        page.update(cx, |page, _| {
            page.open_gallery(link, thread, items, at, events)
        });
        Self::setup(page, window, cx)
    }

    fn setup(page: Entity<Page>, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let waits = page.downgrade();
        cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(SAYS_LOADING_AFTER).await;
            let _ = shell.update(cx, |shell, cx| {
                if let Some(page) = waits.upgrade() {
                    shell.has_waited_for(&page);
                    cx.notify();
                }
            });
        })
        .detach();
        let said = cx.subscribe_in(
            &page,
            window,
            |shell, page, event, window, cx| match event {
                PageEvent::Wants(thread, wants) => {
                    shell.page_wants(page, *thread, wants, window, cx);
                }
                PageEvent::Failed(why) => {
                    let web = Rc::downgrade(page.read(cx).web());
                    shell.web_failed(&web, why, cx);
                }
            },
        );
        let changed = cx.observe(&page, |_, _, cx| cx.notify());
        Self {
            page,
            bounds: Rc::default(),
            has_waited: false,
            _watching: [said, changed],
        }
    }

    pub fn show_at(&self, at: usize, cx: &mut App) {
        self.page.update(cx, |page, _| page.show_at(at));
    }

    pub fn web(&self, cx: &App) -> Rc<Web> {
        self.page.read(cx).web().clone()
    }

    pub fn has_waited(&mut self) {
        self.has_waited = true;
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
