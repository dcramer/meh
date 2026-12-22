use super::{AROUND, overview};
use crate::{names, shell::Shell, ui};
use gpui_kit::component::{
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::*;
use meh_client::{
    now_ms,
    tabs::{Key, Tab},
    things::list,
};
use meh_link::{
    api::threads::{ListThings, ThingPage},
    words::sentence,
};
use std::{ops::Range, sync::Arc, time::Duration};

const SEARCH: &str = "Search what it showed";
const WHILE_TYPING: Duration = Duration::from_millis(120);
const ASKS_BEFORE_THE_END: usize = 20;

#[derive(Default)]
pub struct AllThings {
    field: Option<Entity<InputState>>,
    words: String,
    page: Arc<ThingPage>,
    going: Option<Task<()>>,
    failed: Option<(u64, String)>,
    scroll: UniformListScrollHandle,
}

impl AllThings {
    fn takes(&mut self, words: String, page: Arc<ThingPage>) {
        (self.words, self.page) = (words, page);
        (self.going, self.failed) = (None, None);
    }
}

impl Shell {
    pub(super) fn open_all_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = Tab::new(Key::Things, self.shown_by(cx), "list");
        self.open_tab(tab, window, cx);
    }

    pub(super) fn fill_all_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.all.field.is_some() {
            return;
        }
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, |shell, _, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                shell.finds_things(window, cx);
            }
        })
        .detach();
        self.side.all.field = Some(field);
        self.newest_things_changed(window, cx);
    }

    fn typed_for_things(&self, cx: &App) -> String {
        let field = self.side.all.field.as_ref();
        field.map_or_else(String::new, |field| {
            field.read(cx).value().trim().to_owned()
        })
    }

    fn finds_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.typed_for_things(cx);
        self.side.all.scroll.scroll_to_item(0, ScrollStrategy::Top);
        match words.is_empty() {
            true => self.side.all.takes(words, self.side.things.clone()),
            false => self.asks_for_things(words, 0, WHILE_TYPING, window, cx),
        }
        cx.notify();
    }

    pub(super) fn looks_for_things_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.hub.read(cx).board.connection();
        let failed = self.side.all.failed.take_if(|(on, _)| *on != now);
        if failed.is_some() {
            let had = self.side.all.page.items.len();
            self.asks_for_things(self.typed_for_things(cx), had, Duration::ZERO, window, cx);
        }
    }

    pub(super) fn newest_things_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.side.all.field.clone() else {
            return;
        };
        let total = self.side.things.total;
        field.update(cx, |field, cx| {
            field.set_placeholder(format!("Search {total}"), window, cx);
        });
        let words = self.typed_for_things(cx);
        let had = self.side.all.page.items.len();
        match words.is_empty() && had <= ListThings::MOST {
            true => self.side.all.takes(words, self.side.things.clone()),
            false => self.asks_for_things(words, had, Duration::ZERO, window, cx),
        }
    }

    fn asks_for_things(
        &mut self,
        words: String,
        at_least: usize,
        after: Duration,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(link), Some(thread)) = (self.link(cx), self.side.thread) else {
            return;
        };
        let asked = ListThings {
            words: words.clone(),
            ..ListThings::newest(thread)
        };
        self.side.all.going = Some(cx.spawn_in(window, async move |shell, cx| {
            cx.background_executor().timer(after).await;
            let page = list(link, asked, at_least).await;
            let _ = shell.update(cx, |shell, cx| {
                match page {
                    Ok(page) => shell.side.all.takes(words, page.into()),
                    Err(error) => shell.things_didnt_come(&error, cx),
                }
                cx.notify();
            });
        }));
    }

    fn things_didnt_come(&mut self, error: &meh_link::client::ClientError, cx: &App) {
        let hub = self.hub.read(cx);
        let failed = (hub.board.connection(), sentence(&hub.why(error)));
        self.side.all.going = None;
        self.side.all.failed = Some(failed);
    }

    fn asks_for_older_things(&mut self, window: &Window, cx: &mut Context<Self>) {
        let all = &self.side.all;
        let now = self.hub.read(cx).board.connection();
        let has_failed = all.failed.as_ref().is_some_and(|(on, _)| *on == now);
        let (Some(link), Some(thread), Some(before)) =
            (self.link(cx), self.side.thread, all.page.next)
        else {
            return;
        };
        if all.going.is_some() || has_failed {
            return;
        }
        let asked = ListThings {
            words: all.words.clone(),
            before: Some(before),
            ..ListThings::newest(thread)
        };
        self.side.all.going = Some(cx.spawn_in(window, async move |shell, cx| {
            let older = list(link, asked, 0).await;
            let _ = shell.update(cx, |shell, cx| {
                match older {
                    Ok(older) => {
                        let all = &mut shell.side.all;
                        let mut page = ThingPage::clone(&all.page);
                        page.items.extend(older.items);
                        page.next = older.next;
                        all.takes(all.words.clone(), page.into());
                    }
                    Err(error) => shell.things_didnt_come(&error, cx),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn render_all_things(&self, cx: &mut Context<Self>) -> AnyElement {
        let all = &self.side.all;
        let is_of_other_words = all.failed.is_some() && all.words != self.typed_for_things(cx);
        let count = match is_of_other_words {
            true => 0,
            false => all.page.items.len(),
        };
        let field = all.field.as_ref().map(|field| {
            let field = ui::input(field).cleanable().aria_label(SEARCH);
            let field = names::field(SEARCH, field);
            div().flex_none().px(px(AROUND)).pb(px(8.)).child(field)
        });
        let rows = cx.processor(|shell: &mut Self, range: Range<usize>, window, cx| {
            let page = shell.side.all.page.clone();
            if range.end + ASKS_BEFORE_THE_END >= page.items.len() {
                shell.asks_for_older_things(window, cx);
            }
            let now = now_ms();
            let shown = page.items.get(range.clone()).unwrap_or_default();
            let rows = range.zip(shown);
            rows.map(|(at, thing)| {
                let row = shell.render_thing(("any-thing", at), thing, now, cx);
                div().w_full().child(row)
            })
            .collect()
        });
        let is_done = all.going.is_none() && all.failed.is_none();
        let nothing = (count == 0 && is_done).then(|| ui::nothing_found(cx));
        let failed = all
            .failed
            .as_ref()
            .map(|(_, why)| ui::quiet(why.clone(), cx));
        let below = nothing
            .into_iter()
            .chain(failed.map(IntoElement::into_any_element));
        let below = below.map(|words| div().flex_none().px(px(AROUND)).py(px(8.)).child(words));
        let list = uniform_list("all-things", count, rows)
            .size_full()
            .px(px(AROUND - overview::BESIDE_A_ROW))
            .track_scroll(&all.scroll);
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(field)
            .children((count > 0).then(|| {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&all.scroll)
            }))
            .children(below)
            .into_any_element()
    }
}
