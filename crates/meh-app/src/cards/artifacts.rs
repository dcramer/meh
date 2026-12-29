use super::{CardEvent, OpenCard, OpenCardArgs, RenderCardCtx, watch};
use crate::{
    app_state::AppState,
    panel::{AROUND, overview},
    shell::Shell,
    theme::look,
    ui, ui_inspector,
};
use gpui_kit::component::{
    input::{InputEvent, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::*;
use meh_client::{
    formatting,
    overview::{ASKS_BEFORE_THE_END, Row, SEARCH, searches},
    query::{Fresh, LiveQuery, Shows},
    thread_artifacts::ThreadArtifacts,
};
use meh_link::api::threads::ThingPage;
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{ops::Range, sync::Arc};

#[derive(Default, Serialize, Deserialize)]
struct SavedThings {
    words: String,
    at_least: usize,
}

struct ThingsView {
    thread: ThreadId,
    hub: Entity<AppState>,
    field: Entity<InputState>,
    shown: Option<LiveQuery<ThreadArtifacts>>,
    words: String,
    at_least: usize,
    total: usize,
    last_page: Option<Arc<ThingPage>>,
    scroll: UniformListScrollHandle,
    is_shown: bool,
}

impl EventEmitter<CardEvent> for ThingsView {}

impl ThingsView {
    fn new(
        thread: ThreadId,
        hub: Entity<AppState>,
        total: usize,
        saved: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let saved: SavedThings = saved
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
        let words = saved.words;
        let at_least = saved.at_least.max(1);
        let initial_words = words.clone();
        let field = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(searches(total));
            if !initial_words.is_empty() {
                input = input.default_value(initial_words);
            }
            input
        });
        cx.subscribe_in(&field, window, |this, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_words_changed(field.read(cx).value().trim().to_owned(), cx);
            }
        })
        .detach();
        Self {
            thread,
            hub,
            field,
            shown: None,
            words,
            at_least,
            total,
            last_page: None,
            scroll: UniformListScrollHandle::new(),
            is_shown: false,
        }
    }

    fn query(&self) -> ThreadArtifacts {
        ThreadArtifacts {
            words: self.words.clone(),
            at_least: self.at_least.max(1),
            ..ThreadArtifacts::newest(self.thread)
        }
    }

    fn on_words_changed(&mut self, words: String, cx: &mut Context<Self>) {
        if words == self.words {
            return;
        }
        self.words = words;
        self.at_least = 1;
        let next = self.query();
        if let Some(shown) = &mut self.shown {
            shown.turns_to(next);
        }
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn shown(&mut self, cx: &mut Context<Self>) {
        self.is_shown = true;
        if self.shown.is_none() {
            self.shown = Some(self.hub.read(cx).board.shows(self.query()));
        }
        self.capture_latest();
        cx.notify();
    }

    fn hidden(&mut self) {
        self.capture_latest();
        self.is_shown = false;
        self.shown = None;
    }

    fn capture_latest(&mut self) {
        if let Some(page) = self
            .shown
            .as_ref()
            .and_then(|shown| shown.without_drawing().answer().cloned())
        {
            self.last_page = Some(page);
        }
    }

    fn sync_total(&mut self, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.total != total {
            self.total = total;
            self.field.update(cx, |field, cx| {
                field.set_placeholder(searches(total), window, cx);
            });
        }
        self.capture_latest();
    }

    fn listed(&mut self) -> Shows<ThingPage> {
        let Some(all) = &self.shown else {
            return match &self.last_page {
                Some(answer) => Shows::Here {
                    answer: answer.clone(),
                    is: Fresh::Coming,
                },
                None => Shows::NotYet { is_slow: false },
            };
        };
        let now = all.now();
        if let Some(page) = now.answer() {
            self.last_page = Some(page.clone());
            return now;
        }
        if matches!(now, Shows::NotYet { .. })
            && let Some(answer) = &self.last_page
        {
            return Shows::Here {
                answer: answer.clone(),
                is: Fresh::Coming,
            };
        }
        now
    }

    fn reaches_older(&mut self) {
        let Some(shown) = &mut self.shown else {
            return;
        };
        let Shows::Here { answer, is } = shown.now() else {
            return;
        };
        if is == Fresh::Now && answer.next.is_some() {
            let next_at_least = answer.items.len() + 1;
            self.at_least = self.at_least.max(next_at_least);
            shown.turns_to(ThreadArtifacts {
                at_least: self.at_least,
                ..shown.of().clone()
            });
        }
    }

    fn render_body(&mut self, ctx: &RenderCardCtx<'_>, cx: &mut Context<Self>) -> AnyElement {
        let listed = self.listed();
        let page = listed.answer().cloned();
        let count = page.as_ref().map_or(0, |page| page.items.len());
        let field = {
            let field = ui::input(&self.field).cleanable().aria_label(SEARCH);
            let field = ui_inspector::field(SEARCH, field);
            div().flex_none().px(px(AROUND)).pb(px(8.)).child(field)
        };
        let icon_of_screens = ctx.icon_of_screens;
        let rows_data: Vec<(Row, bool)> = page
            .as_ref()
            .map(|page| {
                page.items
                    .iter()
                    .map(|thing| {
                        let row = Row::thing(thing, |by| icon_of_screens(by, cx));
                        let is_new = overview::has_new_key(ctx.news, &row.tab.key);
                        (row, is_new)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let rows_data = Arc::new(rows_data);
        let rows_for_list = rows_data.clone();
        let holes = ctx.holes.clone();
        let rows = cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
            if range.end + ASKS_BEFORE_THE_END >= rows_for_list.len() {
                this.reaches_older();
            }
            let shown = rows_for_list.get(range.clone()).unwrap_or_default();
            range
                .zip(shown)
                .map(|(at, (row, is_new))| {
                    let when = row.when(formatting::ago);
                    let tab = row.tab.clone();
                    let tab_in_new = tab.clone();
                    let look = look(cx);
                    let group = SharedString::from(format!("any-thing-{at}"));
                    let to_tab = overview::open_in_tab_button(
                        ("any-thing-tab", at),
                        group.clone(),
                        &holes,
                        cx,
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(CardEvent::OpenTab {
                            tab: tab_in_new.clone(),
                            in_tab: true,
                        });
                    }));
                    let meta = div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(12.))
                        .children((*is_new).then(|| ui::dot(look.news).size(px(7.))))
                        .child(overview::note(when, &look))
                        .group_hover(group.clone(), |style| style.invisible());
                    let item = overview::line(("any-thing", at), tab.name.clone(), cx)
                        .relative()
                        .group(group)
                        .items_center()
                        .h(px(32.))
                        .child(ui::icon(&tab.icon).text_color(look.quiet))
                        .child(overview::name(tab.name.clone()))
                        .child(overview::quietly(row.about.clone(), &look))
                        .child(meta)
                        .child(
                            div()
                                .absolute()
                                .right(px(4.))
                                .top_0()
                                .bottom_0()
                                .flex()
                                .items_center()
                                .child(to_tab),
                        )
                        .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                            cx.emit(CardEvent::OpenTab {
                                tab: tab.clone(),
                                in_tab: event.modifiers().secondary(cx),
                            });
                        }));
                    div().w_full().child(item)
                })
                .collect()
        });
        let is_nothing = count == 0 && matches!(listed.is(), Fresh::Now | Fresh::AsOf(_));
        let nothing = is_nothing.then(|| ui::nothing_found(cx));
        let failed = listed.why_not().map(|why| ui::quiet(why, cx));
        let below = nothing
            .into_iter()
            .chain(failed.map(IntoElement::into_any_element))
            .map(|words| div().flex_none().px(px(AROUND)).py(px(8.)).child(words));
        let list = uniform_list("all-things", count, rows)
            .size_full()
            .px(px(AROUND - overview::BESIDE_A_ROW))
            .track_scroll(&self.scroll);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(field)
            .children((count > 0).then(|| {
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .vertical_scrollbar(&self.scroll)
            }))
            .children(below)
            .into_any_element()
    }

    fn saved_state(&self) -> Value {
        if self.words.is_empty() && self.at_least <= 1 {
            return Value::Null;
        }
        serde_json::to_value(SavedThings {
            words: self.words.clone(),
            at_least: self.at_least,
        })
        .unwrap_or(Value::Null)
    }
}

pub(crate) struct ThingsCard {
    entity: Entity<ThingsView>,
    _watching: [Subscription; 2],
}

impl ThingsCard {
    pub(crate) fn open(
        thread: ThreadId,
        args: OpenCardArgs<'_>,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) -> Self {
        let entity = cx
            .new(|cx| ThingsView::new(thread, args.hub, args.total_things, args.saved, window, cx));
        let _watching = watch(&entity, window, cx);
        Self { entity, _watching }
    }
}

impl OpenCard for ThingsCard {
    fn state(&self, cx: &App) -> Value {
        self.entity.read(cx).saved_state()
    }

    fn shown(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, cx| view.shown(cx));
    }

    fn hidden(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, _| view.hidden());
    }

    fn render(&mut self, ctx: &RenderCardCtx<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
        self.entity.update(cx, |view, cx| {
            view.sync_total(ctx.total_things, window, cx);
            view.render_body(ctx, cx)
        })
    }

    fn reconnected(&mut self, _window: &mut Window, cx: &mut App) {
        self.entity.update(cx, |view, _| {
            if let Some(shown) = &view.shown {
                shown.asks_again();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn saved_things_roundtrips_words_and_pagination_depth() {
        let saved = SavedThings {
            words: "invoice".into(),
            at_least: 45,
        };
        let value = serde_json::to_value(&saved).unwrap();
        let restored: SavedThings = serde_json::from_value(value).unwrap();
        assert_eq!(restored.words, "invoice");
        assert_eq!(restored.at_least, 45);
    }
}
