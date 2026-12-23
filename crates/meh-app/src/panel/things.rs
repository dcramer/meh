use super::{AROUND, overview};
use crate::{names, shell::Shell, ui};
use gpui_kit::component::{
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::*;
use meh_client::{
    now_ms,
    overview::{ASKS_BEFORE_THE_END, Row, SEARCH, searches},
    query::{Fresh, LiveQuery, Shows},
    tabs::{Key, Tab},
    things::ThingsIn,
};
use meh_link::api::threads::ThingPage;
use std::{ops::Range, sync::Arc};

#[derive(Default)]
pub struct AllThings {
    field: Option<Entity<InputState>>,
    shown: Option<LiveQuery<ThingsIn>>,
    scroll: UniformListScrollHandle,
}

impl Shell {
    pub(super) fn things_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            return;
        };
        let newest = ThingsIn::newest(thread);
        let board = &self.hub.read(cx).board;
        let has_started = self.has_started(cx);
        let its = has_started.then(|| newest.clone());
        self.side.newest.are(board, its);
        let is_new = |page: &&Arc<ThingPage>| !Arc::ptr_eq(page, &self.side.things);
        let seen = self.side.newest.without_drawing(&newest);
        let Some(things) = seen.here().filter(is_new).cloned() else {
            return;
        };
        self.side.things = things;
        let is_seen = self.kept.panel_open;
        for shown_again in self.side.tabs.arrive(&self.side.things.items, is_seen) {
            self.side.larges.remove(&shown_again);
            self.side.pictures.remove(&shown_again);
            if let Some(page) = self.side.pages.get(&shown_again) {
                page.web().reload();
            }
        }
        self.newest_things_changed(window, cx);
        self.keep_tabs(cx);
        self.fill_tab(window, cx);
        cx.notify();
    }

    pub(super) fn newest_things(&self) -> Shows<ThingPage> {
        let mut all = self.side.newest.all();
        all.next()
            .map_or(Shows::NotYet { is_slow: false }, LiveQuery::now)
    }

    pub(super) fn open_all_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = Tab::new(Key::Things, self.shown_by(cx), "list");
        self.open_tab(tab, window, cx);
    }

    pub(super) fn fill_all_things(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.all.field.is_some() {
            return;
        }
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, |shell, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                shell.finds_things(cx);
            }
        })
        .detach();
        let thread = self.side.thread;
        self.side.all.shown = thread.map(|thread| {
            self.hub.read(cx).board.shows(ThingsIn {
                at_least: 1,
                ..ThingsIn::newest(thread)
            })
        });
        self.side.all.field = Some(field);
        self.newest_things_changed(window, cx);
    }

    fn finds_things(&mut self, cx: &mut Context<Self>) {
        let (Some(field), Some(shown)) = (&self.side.all.field, &mut self.side.all.shown) else {
            return;
        };
        let words = field.read(cx).value().trim().to_owned();
        if words != shown.of().words {
            shown.turns_to(ThingsIn {
                words,
                at_least: 1,
                ..*shown.of()
            });
            self.side.all.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn newest_things_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.side.all.field.clone() else {
            return;
        };
        let total = self.side.things.total;
        field.update(cx, |field, cx| {
            field.set_placeholder(searches(total), window, cx);
        });
    }

    fn things_listed(&self) -> Shows<ThingPage> {
        let Some(all) = &self.side.all.shown else {
            return Shows::NotYet { is_slow: false };
        };
        match all.now() {
            Shows::NotYet { .. } if all.of().words.is_empty() => self.newest_things(),
            listed => listed,
        }
    }

    fn reaches_older_things(&mut self) {
        let Some(shown) = &mut self.side.all.shown else {
            return;
        };
        let Shows::Here { answer, is } = shown.now() else {
            return;
        };
        if is == Fresh::Now && answer.next.is_some() {
            shown.turns_to(ThingsIn {
                at_least: answer.items.len() + 1,
                ..shown.of().clone()
            });
        }
    }

    pub(super) fn render_all_things(&self, cx: &mut Context<Self>) -> AnyElement {
        let all = &self.side.all;
        let listed = self.things_listed();
        let count = listed.answer().map_or(0, |page| page.items.len());
        let field = all.field.as_ref().map(|field| {
            let field = ui::input(field).cleanable().aria_label(SEARCH);
            let field = names::field(SEARCH, field);
            div().flex_none().px(px(AROUND)).pb(px(8.)).child(field)
        });
        let rows = cx.processor(|shell: &mut Self, range: Range<usize>, _, cx| {
            let Some(page) = shell.things_listed().answer().cloned() else {
                return vec![];
            };
            if range.end + ASKS_BEFORE_THE_END >= page.items.len() {
                shell.reaches_older_things();
            }
            let now = now_ms();
            let shown = page.items.get(range.clone()).unwrap_or_default();
            let rows = range.zip(shown);
            rows.map(|(at, thing)| {
                let row = Row::thing(thing, now, |by| shell.icon_of_screens(by, cx));
                let row = shell.render_shown(("any-thing", at), row, cx);
                div().w_full().child(row)
            })
            .collect()
        });
        let is_nothing = count == 0 && matches!(listed.is(), Fresh::Now | Fresh::AsOf(_));
        let nothing = is_nothing.then(|| ui::nothing_found(cx));
        let failed = listed.why_not().map(|why| ui::quiet(why, cx));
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
