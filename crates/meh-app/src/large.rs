use crate::{
    page::{BlockRef, Page, PageEvent},
    panel::Region,
    shell::Shell,
    web::Web,
};
use gpui_kit::*;
use std::rc::Rc;

pub struct Large {
    pub page: Entity<Page>,
    pub bounds: Region,
    _said: Subscription,
}

impl Large {
    pub fn new(
        at: BlockRef,
        shell: &Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> anyhow::Result<Option<Self>> {
        let (Some(link), Some(page)) = (shell.link(cx), &shell.page) else {
            return Ok(None);
        };
        let page = page.read(cx);
        let (Some(thread), Some(event), Some(block)) =
            (page.thread(), page.event_at(at.seq), page.block(at))
        else {
            return Ok(None);
        };
        let page = Page::new(window, cx)?;
        page.update(cx, |page, _| {
            page.open_only(&link, thread, event, at, block)
        });
        let said = cx.subscribe_in(&page, window, |shell, page, event, window, cx| {
            if let PageEvent::Said(thread, said) = event {
                shell.page_said(page, *thread, said, window, cx);
            }
        });
        Ok(Some(Self {
            page,
            bounds: Rc::default(),
            _said: said,
        }))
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
