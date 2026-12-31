use super::{
    AROUND,
    layout::{CardFrame, CardHost},
    overview::{section, section_action, section_header},
};
use crate::{
    shell::Shell,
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

    pub(super) fn render_subthreads(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.space_shown(cx).is_some() {
            return self.render_space_subthreads(cx);
        }
        let thread = self.side.thread?;
        let hub = self.hub.read(cx);
        let unsent = hub.not_sent();
        let sec = subthreads::section(&hub.index, thread, &unsent, now_ms())?;
        let connected = !self.is_disconnected(cx);
        let working_count = sec
            .rows
            .iter()
            .filter(|row| row.state == State::Working && connected)
            .count();
        let mut working_at = 0;
        let rows: Vec<AnyElement> = sec
            .rows
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let turn = (row.state == State::Working && connected).then(|| {
                    let turn = (working_at, working_count);
                    working_at += 1;
                    turn
                });
                self.render_subthread_row(("subthread", at), row, turn, None, connected, cx)
            })
            .collect();
        let all = sec.all.map(|says| {
            section_action("all-subthreads", says, false, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.open_all_subthreads(window, cx)))
                .into_any_element()
        });
        Some(section(
            section_header("Subthreads", Some(sec.total), all, cx),
            rows,
        ))
    }

    fn render_space_subthreads(&self, cx: &mut Context<Self>) -> Option<Div> {
        let thread = self.side.thread?;
        let sec = {
            let hub = self.hub.read(cx);
            let unsent = hub.not_sent();
            subthreads::space_section(&hub.index, thread, &unsent, now_ms())?
        };
        let look = look(cx);
        let connected = !self.is_disconnected(cx);
        let working_count = sec
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .filter(|row| row.state == State::Working && connected)
            .count();
        let mut working_at = 0;
        let mut row_at: usize = 0;
        let show_group_labels = sec.groups.len() > 1;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (group_idx, group) in sec.groups.iter().enumerate() {
            if show_group_labels {
                rows.push(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .pt(if group_idx == 0 { px(4.) } else { px(10.) })
                        .pb(px(2.))
                        .px(px(ui::LIST_ROW_SIDES))
                        .child(
                            ui::row_note(group.name.to_owned(), &look)
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .into_any_element(),
                );
            }
            for row in &group.rows {
                let turn = (row.state == State::Working && connected).then(|| {
                    let turn = (working_at, working_count);
                    working_at += 1;
                    turn
                });
                rows.push(self.render_subthread_row(
                    ("subthread", row_at),
                    row,
                    turn,
                    None,
                    connected,
                    cx,
                ));
                row_at += 1;
            }
        }
        let all = sec.all.map(|says| {
            section_action("all-subthreads", says, false, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.open_all_subthreads(window, cx)))
                .into_any_element()
        });
        Some(section(
            section_header("Subthreads", Some(sec.total), all, cx),
            rows,
        ))
    }

    pub(super) fn render_all_subthreads(
        &mut self,
        host: CardHost,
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
            cx.processor(move |shell: &mut Self, at, _, cx| {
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
                                connected,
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
        CardFrame::new(host).control_some(field).finish(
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
        connected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let thread = row.thread;
        let is_done = row.group == Group::Done;
        let asks = (row.group == Group::NeedsYou)
            .then_some(row.asks.as_deref())
            .flatten()
            .filter(|asks| !asks.is_empty());
        let has_asks = asks.is_some();
        let id = id.into();
        let mark_el = if let Some(rings) = rings {
            let wave =
                (row.state == State::Working && connected).then(|| (id.clone(), rings.clone()));
            ui::mark_in_group(row.state, connected, wave, &look, cx)
        } else {
            ui::mark_in_turn(row.state, connected, turn, &look, cx)
        };
        let mark = div()
            .w(px(16.))
            .h(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(mark_el);
        let title = div()
            .truncate()
            .when(!is_done, |it| it.font_weight(FontWeight::MEDIUM))
            .text_color(if is_done { look.quiet } else { look.text })
            .child(row.title.clone());
        let words = div()
            .flex_1()
            .min_w_0()
            .child(title)
            .children(asks.map(|asks| {
                div()
                    .text_color(look.quiet)
                    .line_clamp(2)
                    .child(asks.to_owned())
            }));
        let right = (row.pr.is_some() || !row.age.is_empty()).then(|| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(5.))
                .when(has_asks, |it| it.h(px(20.)))
                .children(
                    row.pr
                        .as_ref()
                        .map(|pr| ui::pr(pr.icon, pr.tone, &look).size(px(12.))),
                )
                .when(!row.age.is_empty(), |it| {
                    it.child(ui::row_note(row.age.clone(), &look).font_features(ui::even_digits()))
                })
        });
        let label = match row.says {
            "" => row.title.clone(),
            says => format!("{}, {says}", row.title),
        };
        let group = SharedString::from(format!("subthread-row-{thread}"));
        let menu_spot = SharedString::from(format!("subthread-menu-spot-{thread}"));
        let more_spot = menu_spot.clone();
        let more_btn = ui::icon_button(
            SharedString::from(format!("subthread-more-{thread}")),
            "ellipsis",
            "More",
            &self.holes,
            cx,
        )
        .size(px(22.))
        .hide_until_focused(look.focus)
        .group_hover(group.clone(), |s| s.opacity(1.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            let at = shell.spots.menu(more_spot.clone());
            shell.show_thread_menu(thread, at, window, cx);
        }));
        let spot = (rings.is_some() && row.state == State::Working && connected)
            .then(|| self.spots.record(id.clone()));
        ui::list_row_button(id, label, cx)
            .group(group)
            .relative()
            .gap(px(10.))
            .when(has_asks, |it| it.items_start().py(px(6.)))
            .when(!has_asks, |it| it.items_center().min_h(px(32.)))
            .child(self.spots.record(menu_spot.into()))
            .children(spot)
            .child(mark)
            .child(words)
            .children(right)
            .child(div().flex_none().mr(px(-4.)).child(more_btn))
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
