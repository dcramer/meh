use crate::{
    page::{BlockRef, Page, PageEvent},
    panel::Region,
    shell::Shell,
    web::Web,
};
use gpui_kit::*;
use meh_client::copies::Copies;
use std::rc::Rc;

pub struct Large {
    pub page: Entity<Page>,
    pub bounds: Region,
    _watching: [Subscription; 2],
}

impl Large {
    pub fn new(
        at: BlockRef,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Option<Self> {
        let (Some(link), Some(page)) = (shell.link(cx), &shell.page) else {
            return None;
        };
        let page = page.read(cx);
        let (Some(thread), Some(event), Some(block)) =
            (page.thread(), page.event_at(at.seq), page.block(at))
        else {
            return None;
        };
        let page = Page::new(Copies::default(), window, cx);
        page.update(cx, |page, _| {
            page.open_only(&link, thread, event, at, block)
        });
        let said = cx.subscribe_in(
            &page,
            window,
            |shell, page, event, window, cx| match event {
                PageEvent::Said(thread, said) => shell.page_said(page, *thread, said, window, cx),
                PageEvent::Failed(why) => {
                    let web = Rc::downgrade(page.read(cx).web());
                    shell.web_failed(&web, why, cx);
                }
                PageEvent::Arrived(..) => {}
            },
        );
        let changed = cx.observe(&page, |_, _, cx| cx.notify());
        Some(Self {
            page,
            bounds: Rc::default(),
            _watching: [said, changed],
        })
    }

    pub fn web(&self, cx: &App) -> Rc<Web> {
        self.page.read(cx).web().clone()
    }

    pub fn render(&self) -> AnyElement {
        let bounds = self.bounds.clone();
        canvas(move |at, _, _| bounds.set(Some(at)), |_, (), _, _| {})
            .size_full()
            .into_any_element()
    }
}
