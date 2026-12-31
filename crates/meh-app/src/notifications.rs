mod active_updates;
mod security;
mod todos;

use self::todos::Place;
use crate::{
    overlays::Overlay,
    settings::page::centred,
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Lit as _, Ring as _, heading,
        segments::{segment, segments},
    },
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::{FocusTrapElement as _, scroll::ScrollableElement as _},
    *,
};
use meh_client::{
    notifications::{self, Day, History, Line, Proof},
    todos::Row as Todo,
};
use meh_link::{
    api::{
        sign_ins::SignInTo,
        threads::{MarkUnread, RestoreThread},
    },
    trust_alert::TrustAlert,
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::State,
};
use security::render_proof;
use std::fmt;

const WIDTH: Pixels = px(440.);
const TALLEST: Pixels = px(360.);
const ROW: Pixels = px(34.);
const TWO_LINES: Pixels = px(48.);
const BEYOND_THE_EDGES: Pixels = px(400.);
const LOADS_BEFORE_THE_END: usize = 12;
const SEVERAL: &str = "several ";
const DOOR: &str = "door ";
const SIGN_IN: &str = "sign-in ";
const DEVICE: &str = "device ";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tag {
    Thread(ThreadId),
    Several(ThreadId),
    Door(DeviceId),
    SignIn(SignInTo),
    Device(DeviceId, TrustAlert),
}

impl Tag {
    pub fn read(tag: &str) -> Option<Self> {
        if let Some(device) = tag.strip_prefix(DOOR) {
            return device.parse().ok().map(Self::Door);
        }
        if let Some(to) = tag.strip_prefix(SIGN_IN) {
            return serde_json::from_str(to).ok().map(Self::SignIn);
        }
        if let Some(its) = tag.strip_prefix(DEVICE) {
            let (about, device) = its.split_once(' ')?;
            let Ok(about) = about.parse();
            return Some(Self::Device(device.parse().ok()?, about));
        }
        match tag.strip_prefix(SEVERAL) {
            Some(first) => first.parse().ok().map(Self::Several),
            None => tag.parse().ok().map(Self::Thread),
        }
    }

    pub fn opens(self) -> Option<At> {
        match self {
            Self::Thread(thread) => Some(At::Thread(thread)),
            Self::Several(_) => Some(At::Notifications),
            Self::Door(_) | Self::SignIn(_) | Self::Device(..) => None,
        }
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Thread(thread) => write!(out, "{thread}"),
            Self::Several(first) => write!(out, "{SEVERAL}{first}"),
            Self::Door(device) => write!(out, "{DOOR}{device}"),
            Self::Device(device, about) => write!(out, "{DEVICE}{about} {device}"),
            Self::SignIn(to) => {
                let to = serde_json::to_string(to).map_err(|_| fmt::Error)?;
                write!(out, "{SIGN_IN}{to}")
            }
        }
    }
}

pub struct Popover {
    opened: usize,
    chosen: Option<String>,
    scroll: ScrollHandle,
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Todo(Todo),
    Restart,
    Day(String),
    Line(Box<Line>),
    Proof { all: Vec<Proof>, has_more: bool },
    Words(String),
}

pub struct AllNotifications {
    history: History,
    rows: Vec<Row>,
    drawn_rows: ListState,
}

impl AllNotifications {
    fn new(is_security: bool) -> Self {
        Self {
            history: History::of(is_security),
            rows: vec![],
            drawn_rows: ListState::new(0, ListAlignment::Top, BEYOND_THE_EDGES),
        }
    }

    fn rows_of(lines: Vec<Line>) -> impl Iterator<Item = Row> {
        lines.into_iter().flat_map(|line| {
            let its = line.security.as_ref().filter(|its| its.is_open());
            let proof = its.map(|its| Row::Proof {
                all: its.proof.clone(),
                has_more: its.has_more,
            });
            [Some(Row::Line(Box::new(line))), proof]
                .into_iter()
                .flatten()
        })
    }

    fn show(&mut self, mut rows: Vec<Row>, days: Vec<Day>, ends_with: Option<String>) {
        for day in days {
            rows.push(Row::Day(day.name));
            rows.extend(Self::rows_of(day.lines));
        }
        rows.extend(ends_with.map(Row::Words));
        if rows.len() != self.rows.len() {
            let before = self.drawn_rows.logical_scroll_top();
            self.drawn_rows.reset(rows.len());
            self.drawn_rows.scroll_to(before);
        }
        self.rows = rows;
    }
}

impl Shell {
    pub fn render_bell(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let news = notifications::news(&hub.index, hub.device);
        let is_open = matches!(self.over, Some(Overlay::Notifications(_)));
        let updating = meh_client::active_updates::mark(&self.underway(cx));
        let says = match news {
            Some(State::NeedsYou) => "Inbox, needs you",
            Some(_) => "Inbox, new",
            None if updating.is_some() => "Inbox, updating",
            None => "Inbox",
        };
        let (mark, edge) = match news {
            Some(state) => (Some(ui::mark(state, false, &look, cx)), 3.),
            None => (updating.map(|mark| active_updates::ring(mark, &look)), 1.),
        };
        let on = is_open || (self.at == At::Notifications && !self.shows_trouble);
        let icon = ui::icon(meh_client::icons::NOTIFICATIONS).text_color(if on {
            look.text
        } else {
            look.quiet
        });
        let ring_bg = if on { look.pick } else { look.rail };
        ui::icon_button_with(icon, "bell", says, &self.holes, cx)
            .relative()
            .when(on, |bell| bell.bg(look.pick))
            .children(mark.map(|mark| {
                div()
                    .absolute()
                    .top(px(edge))
                    .right(px(edge))
                    .p(px(1.5))
                    .rounded_full()
                    .bg(ring_bg)
                    .child(mark)
            }))
            .child(self.spots.record("bell".into()))
            .on_click(cx.listener(|shell, _, window, cx| shell.show_unread(window, cx)))
    }

    pub fn show_unread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.over, Some(Overlay::Notifications(_))) {
            return self.dismiss(window, cx);
        }
        self.make_way(window, cx);
        self.list_focus.focus(window, cx);
        self.over = Some(Overlay::Notifications(Popover {
            opened: self.next_opened(),
            chosen: None,
            scroll: ScrollHandle::new(),
        }));
        self.hub.update(cx, |hub, cx| hub.see_notifications(cx));
        cx.notify();
    }

    fn unread_lines(&self, cx: &App) -> Vec<Line> {
        notifications::unread(&self.hub.read(cx).index, meh_client::now_ms())
    }

    pub fn step_notification(&mut self, by: isize, cx: &mut Context<Self>) {
        let lines = self.unread_lines(cx);
        let above = usize::from(self.has_todos(cx)) + usize::from(!self.underway(cx).is_empty());
        let Some(Overlay::Notifications(popover)) = &mut self.over else {
            return;
        };
        let here = lines
            .iter()
            .position(|line| popover.chosen.as_ref() == Some(&line.id));
        let next = match here {
            Some(at) => at.checked_add_signed(by),
            None => (by > 0).then_some(0),
        };
        if let Some((at, line)) = next.and_then(|at| Some((at, lines.get(at)?))) {
            popover.chosen = Some(line.id.clone());
            popover.scroll.scroll_to_item(at + above);
            cx.notify();
        }
    }

    pub fn take_notification(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Overlay::Notifications(popover)) = &self.over else {
            return;
        };
        let lines = self.unread_lines(cx);
        let chosen = popover.chosen.clone();
        let Some(line) = lines
            .into_iter()
            .find(|line| chosen.as_ref() == Some(&line.id))
        else {
            return;
        };
        match line.thread {
            Some(thread) => self.open_notification(thread, window, cx),
            None if line.security.is_some() => self.open_security(&line, window, cx),
            None => {}
        }
    }

    fn read_notifications(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let all = self.fields.notifications.as_ref();
        let history = all.map(|all| &all.history);
        self.hub
            .update(cx, |hub, cx| hub.read_notifications(ids, history, cx));
    }

    fn open_security(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) {
        if self.over.take().is_some() || self.at != At::Notifications {
            self.go(At::Notifications, window, cx);
            let mut all = AllNotifications::new(true);
            all.history.opens(&line.id);
            self.fields.notifications = Some(all);
        } else if let Some(all) = &mut self.fields.notifications {
            all.history.turns(&line.id);
        }
        if line.can_read {
            self.read_notifications(vec![line.id.clone()], cx);
        }
        self.follow_notifications(cx);
        cx.notify();
    }

    fn open_notification(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.over = None;
        self.go_to_conversation(thread, window, cx);
        if self.at == At::Thread(thread) {
            self.read_open(window, cx);
        }
        cx.notify();
    }

    pub fn render_unread(
        &self,
        popover: &Popover,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let lines = self.unread_lines(cx);
        let readable = notifications::can_be_read(&lines);
        let rows: Vec<_> = lines
            .iter()
            .map(|line| {
                let is_chosen = popover.chosen.as_ref() == Some(&line.id);
                self.render_notification(line, is_chosen, cx)
            })
            .collect();
        let todos = self.render_todos(cx);
        let underway = self.render_underway(cx);
        let is_empty = rows.is_empty() && todos.is_none() && underway.is_none();
        let most = TALLEST.min(window.viewport_size().height * 0.7);
        let rows = div()
            .id("unread")
            .flex()
            .flex_col()
            .max_h(most)
            .overflow_y_scroll()
            .track_scroll(&popover.scroll)
            .children(todos)
            .children(underway)
            .children(rows)
            .when(is_empty, |rows| {
                let words = self.hub.read(cx).nothing_new();
                rows.child(ui::quiet(words, cx).px(px(9.)).py(px(12.)))
            });
        let all = div()
            .id("show-all")
            .role(Role::Link)
            .named("Show all")
            .tab_index(0)
            .flex()
            .items_center()
            .justify_center()
            .h(px(32.))
            .rounded(ui::corner::CONTROL)
            .text_color(look.quiet)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2).text_color(look.text))
            .ring(look.focus)
            .child("Show all")
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.over = None;
                shell.go(At::Notifications, window, cx);
                cx.notify();
            }));
        let box_ = ui::popup(cx)
            .id("notifications")
            .key_context("List")
            .role(Role::Dialog)
            .named("Inbox")
            .focus_trap("notifications", &self.list_focus)
            .w(WIDTH)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(34.))
                    .pl(px(10.))
                    .pr(px(3.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Inbox"))
                    .children(self.render_read_all("read-all", readable, cx)),
            )
            .child(rows)
            .child(
                div()
                    .mt(px(5.))
                    .pt(px(5.))
                    .border_t_1()
                    .border_color(look.line)
                    .child(all),
            )
            .on_mouse_down_out(cx.listener(|shell, event: &MouseDownEvent, window, cx| {
                if !shell.spots.has("bell", event.position) {
                    shell.dismiss(window, cx);
                }
            }));
        let box_ = ui::float(box_, ("notifications", popover.opened), &self.holes, cx);
        anchored()
            .anchor(Anchor::BottomLeft)
            .position(self.spots.over_first(&["bell"]))
            .snap_to_window_with_margin(px(8.))
            .child(box_)
            .into_any_element()
    }

    fn render_read_all(
        &self,
        id: &'static str,
        ids: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let button = ui::icon_button(id, "check-check", "Mark all as read", &self.holes, cx);
        (!ids.is_empty()).then(|| {
            button.on_click(cx.listener(move |shell, _, _, cx| {
                shell.read_notifications(ids.clone(), cx);
            }))
        })
    }

    fn render_clear(
        &self,
        lines: &[&Line],
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let ids = notifications::can_be_read(lines.iter().copied());
        let button = ui::icon_button("clear-all", "brush-cleaning", "Clear all", &self.holes, cx);
        notifications::can_be_cleared(lines.iter().copied()).then(|| {
            button.on_click(cx.listener(move |shell, _, _, cx| {
                let ids = ids.clone();
                shell
                    .hub
                    .update(cx, |hub, cx| hub.clear_notifications(ids, cx));
            }))
        })
    }

    fn render_notification(
        &self,
        line: &Line,
        is_chosen: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let thread = line.thread;
        let is_unread = line.is_unread();
        let group = SharedString::from(format!("notification-{}", line.id));
        let button = |what: &str, icon, label, cx: &mut Context<Self>| {
            let id = SharedString::from(format!("{what}-{}", line.id));
            ui::icon_button(id, icon, label, &self.holes, cx)
        };
        let id = line.id.clone();
        let restore = thread.filter(|_| line.can_restore).map(|thread| {
            let restore = button("restore", "archive-restore", "Restore", cx);
            restore.on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.read(thread, cx);
                shell.tell(RestoreThread { thread }, cx);
            }))
        });
        let read = line.can_read.then(|| {
            let read = button("read", "check", "Mark as read", cx);
            read.on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.read_notifications(vec![id.clone()], cx);
            }))
        });
        let unread = thread.filter(|_| line.can_put_back).map(|thread| {
            let unread = button("unread", "circle-dot", "Mark as unread", cx);
            unread.on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.tell(MarkUnread { thread }, cx);
            }))
        });
        let buttons: Vec<_> = [restore, read, unread].into_iter().flatten().collect();
        let has_buttons = !buttons.is_empty();
        let end = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .text_size(ui::text::NOTE)
            .text_color(look.beside(is_chosen))
            .children((!line.detail.is_empty()).then(|| line.detail.clone()))
            .child(line.when.clone())
            .child(
                div()
                    .flex()
                    .justify_center()
                    .w(px(10.))
                    .child(match line.logo {
                        Some(_) => ui::icon(line.icon)
                            .size(px(14.))
                            .text_color(look.quiet)
                            .into_any_element(),
                        None => ui::mark(line.state, false, &look, cx),
                    }),
            );
        let within = line.within.as_ref().map(|title| {
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .min_w_0()
                .when(line.words.is_some(), |within| within.max_w(relative(0.45)))
                .child(
                    ui::icon("corner-left-up")
                        .size(px(12.))
                        .flex_none()
                        .text_color(look.faint),
                )
                .child(div().min_w_0().truncate().child(title.clone()))
        });
        let words = line.words.as_ref();
        let words = words.map(|words| {
            div()
                .id("words")
                .flex_1()
                .min_w_0()
                .truncate()
                .tooltip(ui::tip_in_list(words.clone(), &self.holes))
                .child(words.clone())
        });
        let below = (within.is_some() || words.is_some()).then(|| {
            div()
                .flex()
                .gap(px(10.))
                .text_size(ui::text::NOTE)
                .text_color(look.quiet)
                .children(within)
                .children(words)
        });
        let icon = div()
            .id("what")
            .flex_none()
            .tooltip(ui::tip_in_list(line.what.clone(), &self.holes))
            .child(match &line.logo {
                Some(logo) => self.render_logo(logo, cx),
                None => ui::icon(line.icon)
                    .text_color(match line.tone {
                        Some(tone) => look.tone(tone),
                        None if is_unread => look.text,
                        None => look.faint,
                    })
                    .into_any_element(),
            });
        let row = div().id(group.clone()).named(line.aloud());
        let row = match thread {
            None if line.takes_a_click() => {
                let row = self.opens_security(row, line, cx);
                row.when(is_chosen, |row| row.bg(look.raise_3))
            }
            None => row.role(Role::ListItem),
            Some(thread) => row
                .role(Role::Link)
                .tab_index(0)
                .cursor_pointer()
                .lit(is_chosen.then_some(look.raise_3), look.raise_2)
                .ring(look.focus)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.open_notification(thread, window, cx);
                })),
        };
        row.group(group.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .h(if below.is_some() { TWO_LINES } else { ROW })
            .px(px(9.))
            .rounded(ui::corner::CONTROL)
            .child(icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        active_updates::name_and_version(&line.title, line.version.as_ref(), &look)
                            .text_color(if is_unread { look.text } else { look.thread })
                            .when(is_unread, |title| title.font_weight(FontWeight::SEMIBOLD)),
                    )
                    .children(below),
            )
            .child(end.when(has_buttons, |end| {
                end.when(is_chosen, Styled::invisible)
                    .group_hover(group.clone(), |style| style.invisible())
            }))
            .children(has_buttons.then(|| {
                div()
                    .absolute()
                    .right(px(5.))
                    .flex()
                    .gap(px(2.))
                    .when(!is_chosen, |buttons| {
                        buttons
                            .invisible()
                            .group_hover(group, |style| style.visible())
                    })
                    .children(buttons)
            }))
            .into_any_element()
    }

    pub fn arrive_at_notifications(&mut self, cx: &mut Context<Self>) {
        self.fields.notifications = Some(AllNotifications::new(false));
        self.hub.update(cx, |hub, cx| hub.see_notifications(cx));
    }

    pub fn follow_notifications(&mut self, cx: &mut Context<Self>) {
        let now = meh_client::now_ms();
        let Some(mut all) = self.fields.notifications.take() else {
            return;
        };
        let hub = self.hub.read(cx);
        all.history.follow(&hub.board, now);
        let is_security = all.history.is_security();
        let mut rows = vec![];
        for todo in self.todos(cx) {
            if !all.history.shows(&todo) {
                continue;
            }
            let places = todo
                .copied_key()
                .map(|device| all.history.copied_key(device, now));
            rows.push(Row::Todo(todo));
            rows.extend(places.filter(|its| !its.is_empty()).map(|all| Row::Proof {
                all,
                has_more: false,
            }));
        }
        rows.extend((!is_security && self.has_an_update(cx)).then_some(Row::Restart));
        let days = all.history.days(&hub.index, now);
        let is_empty = rows.is_empty() && days.is_empty();
        let ends_with = all.history.ends_with(is_empty);
        all.show(rows, days, ends_with);
        self.fields.notifications = Some(all);
    }

    fn shows_security(&mut self, is_security: bool, cx: &mut Context<Self>) {
        let all = self.fields.notifications.as_ref();
        if all.is_some_and(|all| all.history.is_security() != is_security) {
            self.fields.notifications = Some(AllNotifications::new(is_security));
            self.follow_notifications(cx);
            cx.notify();
        }
    }

    fn render_which(&self, is_security: bool, cx: &mut Context<Self>) -> Div {
        let one = |words: &'static str, its: bool, cx: &mut Context<Self>| {
            segment(words, words, its == is_security, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.shows_security(its, cx)))
        };
        let both = [one("All", false, cx), one("Security", true, cx)];
        segments(both, cx)
    }

    fn render_history_row(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(all) = &self.fields.notifications else {
            return Empty.into_any_element();
        };
        if at + LOADS_BEFORE_THE_END > all.rows.len() && !all.history.is_complete() {
            cx.defer_in(window, |shell, _, cx| {
                if let Some(all) = &mut shell.fields.notifications {
                    all.history.reach_back();
                    shell.follow_notifications(cx);
                }
            });
        }
        let is_security = all.history.is_security();
        let content = match all.rows.get(at) {
            Some(Row::Todo(todo)) => self.render_todo(todo.clone(), Place::Page, cx),
            Some(Row::Restart) => match self.render_restart(Place::Page, cx) {
                Some(row) => row,
                None => return Empty.into_any_element(),
            },
            Some(Row::Proof { all, has_more }) => {
                render_proof(all, *has_more, cx).into_any_element()
            }
            Some(Row::Day(name)) => div()
                .pt(px(if at == 0 { 4. } else { 22. }))
                .pb(px(6.))
                .text_size(ui::text::BODY)
                .font_weight(FontWeight::SEMIBOLD)
                .child(name.clone())
                .into_any_element(),
            Some(Row::Line(line)) => match &line.security {
                Some(its) if is_security => self.render_security(line, its, cx),
                _ => div()
                    .mx(px(-9.))
                    .child(self.render_notification(line, false, cx))
                    .into_any_element(),
            },
            Some(Row::Words(words)) => ui::quiet(words.clone(), cx).py(px(8.)).into_any_element(),
            None => return Empty.into_any_element(),
        };
        centred(div().child(content)).into_any_element()
    }

    pub fn render_notifications(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(all) = &self.fields.notifications else {
            return Empty.into_any_element();
        };
        all.history.is_drawn();
        let lines = all.rows.iter().filter_map(|row| match row {
            Row::Line(line) => Some(&**line),
            _ => None,
        });
        let lines: Vec<_> = lines.collect();
        let is_security = all.history.is_security();
        let does = (!is_security).then(|| {
            let readable = notifications::can_be_read(lines.iter().copied());
            div()
                .flex()
                .gap(px(2.))
                .children(self.render_read_all("read-all-here", readable, cx))
                .children(self.render_clear(&lines, cx))
        });
        let rows = list(
            all.drawn_rows.clone(),
            cx.processor(|shell: &mut Self, at, window, cx| {
                shell.render_history_row(at, window, cx)
            }),
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_color(look(cx).text)
            .text_size(ui::text::CONTROL)
            .child(
                centred(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .h(px(76.))
                        .pt(px(20.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(16.))
                                .child(heading("Inbox"))
                                .child(self.render_which(is_security, cx)),
                        )
                        .children(does),
                )
                .flex_none(),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(rows.size_full())
                    .vertical_scrollbar(&all.drawn_rows),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{At, Tag};
    use meh_link::trust_alert::TrustAlert;
    use meh_proto::id::{DeviceId, ThreadId};

    #[test]
    fn a_device_at_the_door_is_known_by_its_notification() {
        let tag = Tag::Door(DeviceId::made_at(1));
        assert_eq!(Tag::read(&tag.to_string()), Some(tag));
        assert_eq!(tag.opens(), None);
        let tag = Tag::Device(DeviceId::made_at(1), TrustAlert::CopiedKey);
        assert_eq!(Tag::read(&tag.to_string()), Some(tag));
    }

    #[test]
    fn a_click_opens_the_thread_or_the_list_of_several() {
        let thread = ThreadId::made_at(1);
        let opens = |tag: Tag| Tag::read(&tag.to_string()).and_then(Tag::opens);
        assert_eq!(opens(Tag::Thread(thread)), Some(At::Thread(thread)));
        assert_eq!(opens(Tag::Several(thread)), Some(At::Notifications));
        assert_eq!(Tag::read("tray"), None);
    }
}
