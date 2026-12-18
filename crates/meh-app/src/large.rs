use crate::{
    page::{Page, PageEvent},
    panel::Region,
    shell::Shell,
    web::Web,
};
use gpui_kit::*;
use meh_client::{copies::Copies, said::BlockRef};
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
        let page = Page::new(shell.hub.clone(), Copies::default(), window, cx);
        let is_there = page.update(cx, |page, cx| page.open_only(shell.page.read(cx), at));
        if !is_there {
            return None;
        }
        let said = cx.subscribe_in(
            &page,
            window,
            |shell, page, event, window, cx| match event {
                PageEvent::Wants(thread, wants) => {
                    shell.page_wants(*thread, wants, window, cx);
                }
                PageEvent::Failed(why) => {
                    let web = Rc::downgrade(page.read(cx).web());
                    shell.web_failed(&web, why, cx);
                }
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
