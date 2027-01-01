use super::{
    AROUND,
    layout::CardFrame,
    overview::{OverviewRow, OverviewSection, Tone, section_action, thread_dot},
};
use crate::{
    shell::Shell,
    tab_drag::DragFrom,
    theme::look,
    ui::{self, Ring as _, RingGroup},
    ui_inspector,
};
use gpui_kit::{
    component::{
        input::{InputEvent, InputState},
        scroll::ScrollableElement as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    now_ms,
    subthreads::{self, Group, Row},
};
use meh_proto::thread::State;
use std::rc::Rc;

const DRAWN_BEYOND_THE_EDGES: Pixels = px(400.);
const ALL_SUBTHREADS_LIST: &str = "all-subthreads-list";

#[derive(Clone, PartialEq)]
enum Entry {
    Heading {
        name: &'static str,
        count: usize,
        is_first: bool,
    },
    Row(Box<Row>),
}

pub struct AllSubthreads {
    pub open: bool,
    field: Option<Entity<InputState>>,
    typed: String,
    placeholder: String,
    reset_scroll: bool,
    list: ListState,
    entries: Rc<Vec<Entry>>,
}

impl Default for AllSubthreads {
    fn default() -> Self {
        Self {
            open: false,
            field: None,
            typed: String::new(),
            placeholder: String::new(),
            reset_scroll: false,
            list: ListState::new(0, ListAlignment::Top, DRAWN_BEYOND_THE_EDGES),
            entries: Rc::new(vec![]),
        }
    }
}

impl Shell {
    fn render_back_to_overview(&self, cx: &mut Context<Self>) -> Div {
        let back = ui::icon_button(
            "overview",
            "chevron-left",
            "Back to Overview",
            &self.holes,
            cx,
        )
        .on_click(cx.listener(|shell, _, _, cx| {
            shell.side.subthreads = AllSubthreads::default();
            cx.notify();
        }));
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .ml(px(-6.))
            .child(back)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(look(cx).text)
                    .child("Subthreads"),
            )
    }

    pub(super) fn open_all_subthreads(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side.clicked = None;
        self.side.subthreads = AllSubthreads {
            open: true,
            ..AllSubthreads::default()
        };
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, |shell, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let typed = field.read(cx).value().to_string();
                if shell.side.subthreads.typed != typed {
                    shell.side.subthreads.typed = typed;
                    shell.side.subthreads.reset_scroll = true;
                    cx.notify();
                }
            }
        })
        .detach();
        self.side.subthreads.field = Some(field);
        cx.notify();
    }

    pub(super) fn render_subthreads(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thread = self.side.thread?;
        let hub = self.hub.read(cx);
        let its = subthreads::section(&hub.index, thread, &hub.not_sent(), now_ms())?;
        let connected = !self.is_disconnected(cx);
        let shown: Vec<_> = its.groups.iter().flat_map(|group| &group.rows).collect();
        let is_turning = |row: &Row| row.state == State::Working && connected;
        let turning = shown.iter().filter(|row| is_turning(row)).count();
        let mut turns = 0..turning;
        let rows = shown.into_iter().map(|row| {
            let turn = is_turning(row).then(|| turns.next()).flatten();
            let turn = turn.map(|at| (at, turning));
            let id = SharedString::from(format!("subthread-{}", row.thread));
            self.render_subthread_row(id, row, turn, None, window, cx)
        });
        let rows = rows.collect();
        let all = its.all.map(|says| {
            section_action("all-subthreads", says, false, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.open_all_subthreads(window, cx)))
                .into_any_element()
        });
        let section = OverviewSection::new("Subthreads").count(its.total);
        Some(section.action(all).rows(rows).render(cx))
    }

    pub(super) fn render_all_subthreads(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(thread) = self.side.thread else {
            return div().into_any_element();
        };
        let connected = !self.is_disconnected(cx);
        let all = {
            let hub = self.hub.read(cx);
            let unsent = hub.not_sent();
            subthreads::all(
                &hub.index,
                thread,
                &unsent,
                &self.side.subthreads.typed,
                now_ms(),
            )
        };
        if self.side.subthreads.placeholder != all.search {
            self.side.subthreads.placeholder.clone_from(&all.search);
            if let Some(field) = self.side.subthreads.field.clone() {
                let search = all.search.clone();
                field.update(cx, |field, cx| {
                    field.set_placeholder(search, window, cx);
                });
            }
        }
        let mut working_ids: Vec<ElementId> = Vec::new();
        let mut entries = Vec::new();
        for (idx, group) in all.groups.into_iter().enumerate() {
            entries.push(Entry::Heading {
                name: group.name,
                count: group.rows.len(),
                is_first: idx == 0,
            });
            for row in group.rows {
                if connected && row.state == State::Working {
                    working_ids
                        .push(SharedString::from(format!("all-subthread-{}", row.thread)).into());
                }
                entries.push(Entry::Row(Box::new(row)));
            }
        }
        let reset_scroll = std::mem::take(&mut self.side.subthreads.reset_scroll);
        let prev_len = self.side.subthreads.entries.len();
        if *self.side.subthreads.entries != entries {
            let new_len = entries.len();
            self.side.subthreads.entries = Rc::new(entries);
            if reset_scroll {
                self.side.subthreads.list.reset(new_len);
            } else if new_len != prev_len {
                let mut before = self.side.subthreads.list.logical_scroll_top();
                self.side.subthreads.list.reset(new_len);
                if new_len > 0 {
                    before.item_ix = before.item_ix.min(new_len - 1);
                    self.side.subthreads.list.scroll_to(before);
                }
            } else {
                self.side.subthreads.list.remeasure_items(0..new_len);
            }
        } else if reset_scroll {
            self.side.subthreads.list.scroll_to_reveal_item(0);
        }

        let rings = RingGroup {
            items: Rc::new(working_ids),
            spots: self.spots.clone(),
            container: ALL_SUBTHREADS_LIST,
        };
        let field = self.side.subthreads.field.as_ref().map(|field| {
            let input = ui::input(field).cleanable().aria_label(all.search.clone());
            ui_inspector::field(all.search.clone(), input)
        });
        let entries_rc = self.side.subthreads.entries.clone();
        let count = entries_rc.len();
        let rows = list(
            self.side.subthreads.list.clone(),
            cx.processor(move |shell: &mut Self, at, window, cx| {
                let Some(entry) = entries_rc.get(at) else {
                    return div().into_any_element();
                };
                let look = crate::theme::look(cx);
                match entry {
                    Entry::Heading {
                        name,
                        count,
                        is_first,
                    } => div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pt(if *is_first { px(8.) } else { px(16.) })
                        .pb(px(3.))
                        .px(px(AROUND))
                        .child(ui::label(*name, cx))
                        .child(
                            ui::row_note(count.to_string(), &look).font_features(ui::even_digits()),
                        )
                        .into_any_element(),
                    Entry::Row(row) => {
                        let id = SharedString::from(format!("all-subthread-{}", row.thread));
                        div()
                            .w_full()
                            .px(px(AROUND - ui::LIST_ROW_SIDES))
                            .child(shell.render_subthread_row(
                                id,
                                row,
                                None,
                                Some(&rings),
                                window,
                                cx,
                            ))
                            .into_any_element()
                    }
                }
            }),
        );
        let empty = all.says.map(|says| {
            div()
                .flex_none()
                .px(px(AROUND))
                .py(px(22.))
                .flex()
                .justify_center()
                .child(ui::quiet(says, cx))
        });
        let back = self.render_back_to_overview(cx);
        CardFrame::default()
            .control(back)
            .control_some(field)
            .finish(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .children((count > 0).then(|| {
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .pb(px(14.))
                            .child(self.spots.record(ALL_SUBTHREADS_LIST.into()))
                            .child(rows.size_full())
                            .vertical_scrollbar(&self.side.subthreads.list)
                    }))
                    .children(empty),
            )
    }

    fn render_subthread_row(
        &self,
        id: impl Into<ElementId>,
        row: &Row,
        turn: Option<(usize, usize)>,
        rings: Option<&RingGroup>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (look, connected) = (look(cx), !self.is_disconnected(cx));
        let thread = row.thread;
        let id = id.into();
        let mark = match (thread_dot(row.state, cx), rings) {
            (Some(dot), _) => dot.into_any_element(),
            (None, Some(rings)) => {
                let is_turning = row.state == State::Working && connected;
                let wave = is_turning.then(|| (id.clone(), rings.clone()));
                ui::mark_in_group(row.state, connected, wave, &look, cx)
            }
            (None, None) => ui::mark_in_turn(row.state, connected, turn, &look, cx),
        };
        let asks = row.asks.clone().filter(|_| row.group == Group::NeedsYou);
        let asks = asks.filter(|asks| !asks.is_empty()).map(|asks| {
            div()
                .text_color(look.quiet)
                .overflow_hidden()
                .text_ellipsis()
                .line_clamp(2)
                .child(asks)
        });
        let label = match row.says {
            "" => row.title.clone(),
            says => format!("{}, {says}", row.title),
        };
        let group = SharedString::from(format!("subthread-row-{thread}"));
        let menu_spot = SharedString::from(format!("subthread-menu-spot-{thread}"));
        let more_spot = menu_spot.clone();
        let more = ui::icon_button(
            SharedString::from(format!("subthread-more-{thread}")),
            "ellipsis",
            "More",
            &self.holes,
            cx,
        )
        .hide_until_focused(look.focus)
        .group_hover(group.clone(), |s| s.opacity(1.))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            let at = shell.spots.menu(more_spot.clone());
            shell.show_thread_menu(thread, at, window, cx);
        }));
        let spot = (rings.is_some() && row.state == State::Working && connected)
            .then(|| self.spots.record(id.clone()));
        let pr = row.pr.as_ref();
        let pr = pr.map(|pr| ui::pr(pr.icon, pr.tone, &look).size(px(12.)));
        let tone = match row.group {
            Group::Done => Tone::Quiet,
            Group::NeedsYou | Group::Working | Group::Failed => Tone::Usual,
        };
        let drawn = OverviewRow::new(id, row.title.clone())
            .says(label)
            .mark(mark)
            .tone(tone)
            .meta(pr)
            .note(row.age.clone(), cx)
            .action(Some(more));
        let drawn = match asks {
            Some(asks) => drawn.below(asks),
            None => drawn,
        };
        let (title, from) = (row.title.clone(), DragFrom::Overview);
        let drag = self.make_dragged_subthread(thread, title, None, from, window, cx);
        drawn
            .pressable(cx)
            .group(group)
            .relative()
            .child(self.spots.record(menu_spot.into()))
            .children(spot)
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.go(crate::shell::At::Thread(thread), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    shell.show_thread_menu(thread, event.position, window, cx);
                }),
            )
            .into_any_element()
    }
}
