//! One thing from the conversation with room to spare: a picture, a file, an app (IA8).
//! It's the conversation's own page showing only that, so an app has the same walls.

use crate::{
    page::{BlockRef, Page, PageEvent},
    shell::Shell,
    ui,
    web::Web,
};
use gpui_kit::*;
use meh_client::frames;
use std::{cell::Cell, rc::Rc};

pub struct Large {
    page: Entity<Page>,
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub name: String,
    /// It has the whole window, instead of the side panel.
    pub wide: bool,
    _said: Subscription,
}

impl Large {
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

impl Shell {
    pub fn open_large(&mut self, at: BlockRef, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(link), Some(page)) = (self.link(cx), &self.page) else {
            return;
        };
        let page = page.read(cx);
        let (Some(thread), Some(event), Some(block)) =
            (page.thread(), page.event_at(at.seq), page.block(at))
        else {
            return;
        };
        let large = match Page::new(window, cx) {
            Ok(page) => page,
            Err(error) => return self.toast(format!("Couldn't open it: {error}"), None, cx),
        };
        large.update(cx, |page, _| {
            page.open_only(&link, thread, event, at, block.clone())
        });
        let said = cx.subscribe_in(&large, window, |shell, page, event, window, cx| {
            let PageEvent::Said(thread, said) = event;
            shell.page_said(page, *thread, said, window, cx);
        });
        let wide = self.side.large.as_ref().is_some_and(|large| large.wide);
        self.side.large = Some(Large {
            page: large,
            bounds: Rc::default(),
            name: frames::name(&block),
            wide,
            _said: said,
        });
        self.tell_page_names(cx);
        cx.notify();
    }

    pub fn large_page(&self) -> Option<&Entity<Page>> {
        self.side.large.as_ref().map(|large| &large.page)
    }

    pub fn close_large(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.large = None;
        self.focus_main(window, cx);
        cx.notify();
    }

    pub fn large_buttons(&self, large: &Large, cx: &mut Context<Self>) -> AnyElement {
        let (icon, name) = if large.wide {
            ("minimize-2", "Back to the side")
        } else {
            ("maximize-2", "Fill the window")
        };
        ui::icon_button("large-wide", icon, name, &self.holes, cx)
            .on_click(cx.listener(|shell, _, _, cx| {
                if let Some(large) = &mut shell.side.large {
                    large.wide = !large.wide;
                }
                cx.notify();
            }))
            .into_any_element()
    }
}
