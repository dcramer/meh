use super::{
    CHAR_WIDTH, CLOSE_ROOM, DIMMED_OPACITY, DRAG_ROOM, LEADING_GAP, MARK_WIDTH, MoreLabel,
    SLOT_WIDTH, TAB_GAP, TAB_PADDING, TITLE_MIN, TabRow, TabShell, hidden_until_hover,
    panel_tabs::{MIN_SPLIT_TAB, OtherThread, PanelStrip, estimate_panel_tab_width, more_label},
    render_tab_slot, tab_shell,
};
use crate::{
    icon_tiles,
    overlays::{Line as MenuLine, Sits},
    shell::{At, Shell},
    tab_drag::{DragFrom, DragKind, DragScope, DropTarget},
    theme::{button_ground, look},
    ui,
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    space_icon, spaces,
    tabs::{Pane, layout_tabs},
};
use meh_proto::{id::ThreadId, thread::State};

const THREAD_TAB_MAX: f32 = 260.;
const THREAD_TAB_MAX_IN_ONE_ROW: f32 = 170.;
const MENU_BUTTON: f32 = 22.;
const CLOSE_WIDTH: f32 = ui::CLOSE_TAB + 2.;
const MIN_THREAD_TAB: f32 = TAB_PADDING + AROUND_THREAD_TITLE + TITLE_MIN;
const AROUND_THREAD_TITLE: f32 = 23.;
const SPACE_ICON: Pixels = px(18.);

fn estimate_thread_tab_width(title: &str, leading: f32) -> f32 {
    (TAB_PADDING + leading + title.chars().count() as f32 * CHAR_WIDTH + AROUND_THREAD_TITLE)
        .clamp(80., THREAD_TAB_MAX)
}

const fn around_subthread_title(has_mark: bool, active: bool) -> f32 {
    let leading = if has_mark { 10. + LEADING_GAP } else { 0. };
    let menu = if active { MENU_BUTTON + 2. } else { 0. };
    leading + menu + CLOSE_ROOM
}

fn estimate_subthread_tab_width(title: &str, has_mark: bool, active: bool) -> f32 {
    let around = around_subthread_title(has_mark, active);
    (TAB_PADDING + around + title.chars().count() as f32 * CHAR_WIDTH).clamp(72., THREAD_TAB_MAX)
}

pub(super) fn least_room_for_thread_tabs(threads: usize) -> f32 {
    let leading = f32::from(SPACE_ICON) + 8.;
    if threads <= 1 {
        return MIN_THREAD_TAB + leading + 8. + 2. * TAB_GAP;
    }
    let more = MoreLabel::of(threads - 1).width(true) + MARK_WIDTH;
    MIN_THREAD_TAB + leading + CLOSE_WIDTH + more + 3. * TAB_GAP
}

fn min_width_of_thread_tabs(threads: usize) -> f32 {
    let subthread = TAB_PADDING + around_subthread_title(true, true) + TITLE_MIN;
    let more = match threads > 2 {
        true => MoreLabel::of(threads - 2).width(false) + TAB_GAP,
        false => 0.,
    };
    MIN_THREAD_TAB + TAB_GAP + subthread + more
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabLeadingState {
    OnIcon(Option<State>),
    Inline(Option<State>),
}

fn tab_leading_state(has_icon: bool, active: bool, state: State) -> TabLeadingState {
    let mark = (state != State::Quiet).then_some(state);
    if has_icon {
        TabLeadingState::OnIcon(mark)
    } else {
        TabLeadingState::Inline((!active).then_some(mark).flatten())
    }
}

fn tab_leading_width(state: TabLeadingState) -> f32 {
    match state {
        TabLeadingState::OnIcon(_) => f32::from(SPACE_ICON) + 8.,
        TabLeadingState::Inline(Some(_)) => 17.,
        TabLeadingState::Inline(None) => 0.,
    }
}

struct Subthread {
    thread: ThreadId,
    place: usize,
    title: String,
    mark: Option<State>,
}

impl Shell {
    fn title_and_state(&self, thread: ThreadId, cx: &App) -> (String, State) {
        let listed = self.hub.read(cx).index.threads.get(&thread);
        listed.map_or_else(
            || (String::new(), State::Quiet),
            |listed| {
                let state = self.sidebar.read(cx).showing().state(thread, listed);
                (listed.summary.title.clone(), state)
            },
        )
    }

    pub(super) fn render_subthread_mark(&self, thread: ThreadId, cx: &App) -> Option<AnyElement> {
        let (_, state) = self.title_and_state(thread, cx);
        let connected = !self.is_disconnected(cx);
        (state != State::Quiet)
            .then(|| ui::mark(state, connected, &look(cx), cx).into_any_element())
    }

    fn render_thread_tab_leading(
        &self,
        root: ThreadId,
        thread: ThreadId,
        active: bool,
        state: State,
        group: SharedString,
        cx: &App,
    ) -> (Option<AnyElement>, f32) {
        let look = look(cx);
        let connected = !self.is_disconnected(cx);
        let hub = self.hub.read(cx);
        let space_icon = spaces::of_thread(&hub.index, root)
            .and_then(|(id, _)| space_icon::of(&hub.index.spaces, id));
        let leading_state = tab_leading_state(space_icon.is_some(), active, state);
        let width = tab_leading_width(leading_state);
        let element = match (space_icon, leading_state) {
            (Some(icon), TabLeadingState::OnIcon(badge_state)) => {
                let tile = icon_tiles::space_tile(&icon, SPACE_ICON, hub, cx);
                let ground = if active { look.raise_2 } else { look.ink };
                let hover = (!active).then(|| (group, button_ground(&look)));
                Some(
                    ui::tile_with_corner_mark(
                        tile,
                        SPACE_ICON,
                        ui::CornerBadge {
                            state: badge_state.unwrap_or(State::Quiet),
                            is_live: connected,
                            id: SharedString::from(format!("tab-mark-{thread}")),
                            news: Some(&self.news),
                            ground,
                            hover,
                        },
                        &look,
                        cx,
                    )
                    .mr(px(1.))
                    .into_any_element(),
                )
            }
            (None, TabLeadingState::Inline(Some(state))) => {
                Some(ui::mark(state, connected, &look, cx).into_any_element())
            }
            _ => None,
        };
        (element, width)
    }

    fn render_thread_tab(
        &self,
        (root, thread): (ThreadId, ThreadId),
        active: bool,
        max_width: f32,
        cx: &mut Context<Self>,
    ) -> (AnyElement, f32) {
        let (title, state) = self.title_and_state(thread, cx);
        let group = SharedString::from("open-tab");
        let (leading, leading_width) =
            self.render_thread_tab_leading(root, thread, active, state, group.clone(), cx);
        let is_subthread = thread != root;
        let close_width = if is_subthread { CLOSE_WIDTH } else { 0. };
        let width = estimate_thread_tab_width(&title, leading_width + close_width).min(max_width);
        let close = is_subthread.then(|| {
            ui::close_tab_button("close-open-tab", &title, &self.holes, cx)
                .map(|close| hidden_until_hover(close, active, group.clone()))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.close_subthread_tab(thread, window, cx);
                }))
        });
        let more = active.then(|| self.render_thread_menu_button(thread, is_subthread, cx));
        let trailing = (active || is_subthread).then(|| {
            let buttons = div().flex().flex_none().items_center().gap(px(2.));
            buttons.children(more).children(close).into_any_element()
        });
        let tab = tab_shell(
            "open-tab",
            TabShell {
                active,
                max_width,
                group: Some(group),
                leading,
                title: title.clone(),
                title_min: TITLE_MIN,
                around_title: leading_width + AROUND_THREAD_TITLE + close_width,
                italic: false,
                trailing,
            },
            &self.holes,
            cx,
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                shell.show_open_thread_menu(is_subthread, thread, event.position, window, cx);
            }),
        )
        .when(is_subthread, |tab| {
            tab.on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.close_subthread_tab(thread, window, cx);
                }),
            )
        })
        .when(!active || self.beside.thread.is_some(), |tab| {
            tab.named(title)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.select_thread_tab(thread, window, cx);
                }))
        });
        (tab.into_any_element(), width)
    }

    fn render_thread_menu_button(
        &self,
        thread: ThreadId,
        is_subthread: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        ui::more("open-thread", &self.spots, &self.holes, cx)
            .size(px(MENU_BUTTON))
            .occlude()
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu_from_the_left("open-thread");
                shell.show_open_thread_menu(is_subthread, thread, at, window, cx);
            }))
            .into_any_element()
    }

    fn thread_tab_leading_width(
        &self,
        (root, thread): (ThreadId, ThreadId),
        active: bool,
        cx: &App,
    ) -> f32 {
        let (_, state) = self.title_and_state(thread, cx);
        let index = &self.hub.read(cx).index;
        let space = spaces::of_thread(index, root);
        let has_icon = space.is_some_and(|(id, _)| space_icon::of(&index.spaces, id).is_some());
        tab_leading_width(tab_leading_state(has_icon, active, state))
    }

    pub(super) fn render_one_row_tabs(
        &self,
        current: ThreadId,
        panes: &'static [Pane],
        available: f32,
        adds_from_more: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> TabRow {
        let (root, threads) = self
            .thread_row(cx)
            .unwrap_or_else(|| (current, vec![current]));
        let others = threads.into_iter().filter(|thread| *thread != current);
        let mut other_threads: Vec<_> = others.map(|it| self.other_thread(it, cx)).collect();
        let is_active = !self.is_conversation_covered(window);
        let close_width = if current == root { 0. } else { CLOSE_WIDTH };
        let tabs = panes.iter().map(|pane| self.side.tabs.of(*pane).len());
        let tabs: usize = tabs.sum();
        let widest_label = more_label(tabs, &other_threads);
        let leading = self.thread_tab_leading_width((root, current), is_active, cx);
        let both = MIN_THREAD_TAB + leading + close_width + TAB_GAP + MIN_SPLIT_TAB;
        let needed = both + 3. * TAB_GAP + widest_label.width(true);
        let for_more = 3. * TAB_GAP + widest_label.width(true);
        let alone = match is_active {
            true => MIN_THREAD_TAB + leading + close_width,
            false => MIN_SPLIT_TAB,
        };
        let has_more = !is_active || tabs > 0 || !other_threads.is_empty();
        let hides_tabs = has_more && available < alone + for_more;
        let fits = (is_active && !hides_tabs) || available >= needed;
        let (thread_tab, thread_width) = if fits {
            let max_width = THREAD_TAB_MAX_IN_ONE_ROW;
            let (tab, width) = self.render_thread_tab((root, current), is_active, max_width, cx);
            (Some(tab), width)
        } else {
            other_threads.insert(0, self.other_thread(current, cx));
            (None, 0.)
        };
        let strip = PanelStrip {
            panes,
            available,
            thread_width,
            drag_room: DRAG_ROOM,
            other_threads,
            adds_from_more,
            hides_tabs,
        };
        let mut row = self.render_panel_tabs(strip, window, cx);
        if is_active && hides_tabs {
            let is_subthread = current != root;
            row.tabs
                .push(self.render_thread_menu_button(current, is_subthread, cx));
        }
        row.tabs.splice(0..0, thread_tab);
        row
    }

    fn other_thread(&self, thread: ThreadId, cx: &App) -> OtherThread {
        let (title, state) = self.title_and_state(thread, cx);
        OtherThread {
            thread,
            title,
            mark: (state != State::Quiet).then_some(state),
        }
    }

    pub(super) fn render_main_tabs(
        &self,
        (root, threads): (ThreadId, &[ThreadId]),
        available: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> TabRow {
        let At::Thread(current) = self.at else {
            return TabRow::default();
        };
        let tabs = &self.side.tabs.main;
        let target = self.active_tab_drag(cx).and_then(|active| active.target);
        let has_slot = matches!(target, Some(DropTarget::MainBar(_) | DropTarget::Main));
        if tabs.is_empty() && !has_slot {
            return self.render_thread_tabs((root, threads), available, window, cx);
        }
        let titles = tabs.iter().map(|tab| self.tab_title(tab, cx));
        let wanted: f32 = titles
            .map(|title| estimate_panel_tab_width(&title) + TAB_GAP)
            .sum();
        let for_slot = if has_slot { SLOT_WIDTH + TAB_GAP } else { 0. };
        let is_active = !self.is_conversation_covered(window);
        let for_threads = match threads.len() > 1 {
            true => min_width_of_thread_tabs(threads.len()),
            false => MIN_THREAD_TAB + self.thread_tab_leading_width((root, root), is_active, cx),
        };
        let for_more = MoreLabel::of(tabs.len()).width(true) + TAB_GAP;
        let for_tabs = TAB_GAP + MIN_SPLIT_TAB + TITLE_MIN + for_more + for_slot;
        if available < for_threads + for_tabs {
            return self.render_one_row_tabs(current, &[Pane::Main], available, false, window, cx);
        }
        let room = (available - wanted - for_slot).max(for_threads);
        let mut row = self.render_thread_tabs((root, threads), room, window, cx);
        let strip = PanelStrip {
            panes: &[Pane::Main],
            available: available - row.width.min(room) - TAB_GAP,
            ..PanelStrip::default()
        };
        let panels = self.render_panel_tabs(strip, window, cx);
        row.tabs
            .extend(row.more.take().into_iter().chain(panels.tabs));
        row.more = panels.more;
        row.hides_overview = panels.hides_overview;
        row.width = available;
        row
    }

    fn render_thread_tabs(
        &self,
        (root, threads): (ThreadId, &[ThreadId]),
        available: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> TabRow {
        let At::Thread(current) = self.at else {
            return TabRow::default();
        };
        let in_sight = !self.is_conversation_covered(window);
        if threads.len() > 1 && available < min_width_of_thread_tabs(threads.len()) {
            let others = threads.iter().filter(|thread| **thread != current);
            let others: Vec<_> = others.map(|it| self.other_thread(*it, cx)).collect();
            let (tab, width) =
                self.render_thread_tab((root, current), in_sight, THREAD_TAB_MAX, cx);
            let label = more_label(0, &others);
            let is_compact = available < width + 2. * TAB_GAP + label.width(false);
            return TabRow {
                tabs: vec![tab],
                more: Some(self.render_more_threads(others, &label, is_compact, cx)),
                width: width + TAB_GAP + label.width(is_compact),
                hides_overview: false,
            };
        }
        let (thread_tab, thread_width) = self.render_thread_tab(
            (root, root),
            in_sight && current == root,
            THREAD_TAB_MAX,
            cx,
        );
        let subthreads: Vec<Subthread> = {
            let tabs = self.tabs_of_thread(root, self.hub.read(cx));
            let places = tabs.map(|tabs| tabs.subthreads.as_slice()).unwrap_or(&[]);
            let subthreads = threads.iter().filter(|thread| **thread != root);
            subthreads
                .map(|&thread| {
                    let (title, state) = self.title_and_state(thread, cx);
                    let place = places.iter().position(|it| it.thread == thread);
                    Subthread {
                        thread,
                        place: place.unwrap_or(places.len()),
                        title,
                        mark: (state != State::Quiet).then_some(state),
                    }
                })
                .collect()
        };
        let active_drag = self.active_tab_drag(cx);
        let slot = active_drag.and_then(|active| match active.target {
            Some(DropTarget::Row(slot)) => Some(slot),
            _ => None,
        });
        let dragged = active_drag.and_then(|active| match active.drag.kind {
            DragKind::Subthread { subthread, .. } => Some(subthread),
            _ => None,
        });
        let (remaining, _): (Vec<Subthread>, Vec<_>) = subthreads
            .into_iter()
            .partition(|it| slot.is_none() || dragged != Some(it.thread));
        let widths: Vec<f32> = remaining
            .iter()
            .map(|it| {
                estimate_subthread_tab_width(&it.title, it.mark.is_some(), it.thread == current)
            })
            .collect();
        let for_slot = slot.map_or(0., |_| SLOT_WIDTH + TAB_GAP);
        let placed = layout_tabs(
            (available - for_slot).max(0.),
            thread_width,
            &widths,
            remaining.iter().position(|it| it.thread == current),
            TAB_GAP,
            MoreLabel::of(remaining.len()).width(false),
            DRAG_ROOM,
        );
        let mut elements = vec![thread_tab];
        for (at, &idx) in placed.visible.iter().enumerate() {
            if slot == Some(at) {
                elements.push(render_tab_slot(self.tab_drag_slot.clone(), cx));
            }
            let subthread = &remaining[idx];
            let is_active = in_sight && subthread.thread == current;
            let is_dimmed = slot.is_none() && dragged == Some(subthread.thread);
            elements
                .push(self.render_subthread_tab(root, subthread, is_active, is_dimmed, window, cx));
        }
        if slot.is_some_and(|slot| slot >= placed.visible.len()) {
            elements.push(render_tab_slot(self.tab_drag_slot.clone(), cx));
        }
        let hidden = placed.overflow.iter().map(|&idx| {
            let it = &remaining[idx];
            OtherThread {
                thread: it.thread,
                title: it.title.clone(),
                mark: it.mark,
            }
        });
        let hidden: Vec<_> = hidden.collect();
        let shown = placed.visible.iter().map(|&at| widths[at] + TAB_GAP);
        let mut width = thread_width + for_slot + shown.sum::<f32>();
        if !hidden.is_empty() {
            width += TAB_GAP + MoreLabel::of(hidden.len()).width(false);
        }
        let more = (!hidden.is_empty()).then(|| {
            let label = MoreLabel::of(hidden.len());
            self.render_more_threads(hidden, &label, false, cx)
        });
        TabRow {
            tabs: elements,
            more,
            width,
            hides_overview: false,
        }
    }

    fn render_subthread_tab(
        &self,
        root: ThreadId,
        subthread: &Subthread,
        active: bool,
        dimmed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Subthread {
            thread,
            place,
            ref title,
            mark,
        } = *subthread;
        let look = look(cx);
        let connected = !self.is_disconnected(cx);
        let leading = mark.map(|state| ui::mark(state, connected, &look, cx).into_any_element());
        let group = SharedString::from(format!("thread-tab-group-{thread}"));
        let close = ui::close_tab_button(("close-tab", place), title, &self.holes, cx)
            .map(|close| hidden_until_hover(close, active, group.clone()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.close_subthread_tab(thread, window, cx);
            }));
        let more = active.then(|| {
            ui::more("open-thread", &self.spots, &self.holes, cx)
                .size(px(MENU_BUTTON))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    let at = shell.spots.menu_from_the_left("open-thread");
                    shell.show_subthread_tab_menu(thread, at, window, cx);
                }))
        });
        let trailing = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .children(more)
            .child(close);
        let rects = self.tab_drag_rects.clone();
        let from = DragFrom::TopTab;
        let drag = self.make_dragged_subthread(thread, title.clone(), mark, from, window, cx);
        tab_shell(
            ("thread-tab", place),
            TabShell {
                active,
                max_width: THREAD_TAB_MAX,
                group: Some(group),
                leading,
                title: title.clone(),
                title_min: TITLE_MIN,
                around_title: around_subthread_title(mark.is_some(), active),
                italic: false,
                trailing: Some(trailing.into_any_element()),
            },
            &self.holes,
            cx,
        )
        .named(title.clone())
        .when(dimmed, |el| el.opacity(DIMMED_OPACITY))
        .child(
            canvas(
                move |bounds, _, _| {
                    let scope = DragScope::Subthreads(root);
                    rects.borrow_mut().push((scope, place, bounds));
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.select_thread_tab(thread, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.close_subthread_tab(thread, window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                shell.show_subthread_tab_menu(thread, event.position, window, cx);
            }),
        )
        .when_some(drag, |el, drag| {
            el.on_drag(drag, self.tab_drag_constructor(cx))
        })
        .into_any_element()
    }

    fn render_more_threads(
        &self,
        hidden: Vec<OtherThread>,
        label: &MoreLabel,
        is_compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const ID: &str = "more-tabs";
        self.more_tabs_button(ID, label, is_compact, cx)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu_from_the_left(ID);
                let lines = hidden.iter().map(|other| {
                    let thread = other.thread;
                    MenuLine {
                        mark: other.mark,
                        sits: Sits::First,
                        ..MenuLine::new(other.title.clone(), move |shell, window, cx| {
                            shell.select_thread_tab(thread, window, cx);
                        })
                    }
                });
                let lines = lines.collect();
                shell.show_menu_of(ID, at, lines, window, cx);
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn tab_width_estimates_respect_max_caps() {
        assert_eq!(
            estimate_thread_tab_width(&"a".repeat(200), 0.),
            THREAD_TAB_MAX
        );
        assert_eq!(
            estimate_subthread_tab_width(&"a".repeat(200), true, true),
            THREAD_TAB_MAX
        );
        assert_eq!(
            estimate_subthread_tab_width(&"a".repeat(200), false, false),
            THREAD_TAB_MAX
        );
        assert!(estimate_thread_tab_width("Hi", 0.) >= 80.);
        assert!(estimate_subthread_tab_width("Hi", true, true) >= 72.);
    }

    #[test]
    fn icon_tabs_badge_on_icon_and_keep_constant_width() {
        let idle_width = tab_leading_width(tab_leading_state(true, true, State::Quiet));
        assert_eq!(
            tab_leading_state(true, true, State::Quiet),
            TabLeadingState::OnIcon(None)
        );
        assert_eq!(
            tab_leading_state(true, false, State::Quiet),
            TabLeadingState::OnIcon(None)
        );
        for state in [
            State::Working,
            State::Later,
            State::NeedsYou,
            State::Failed,
            State::Unread,
        ] {
            for active in [true, false] {
                let leading = tab_leading_state(true, active, state);
                assert_eq!(leading, TabLeadingState::OnIcon(Some(state)));
                assert_eq!(
                    tab_leading_width(leading),
                    idle_width,
                    "icon tab width must not shift for {state:?} (active={active})"
                );
            }
        }
    }

    #[test]
    fn iconless_tabs_only_show_inline_mark_when_inactive_and_non_quiet() {
        assert_eq!(
            tab_leading_state(false, true, State::Quiet),
            TabLeadingState::Inline(None)
        );
        assert_eq!(
            tab_leading_state(false, false, State::Quiet),
            TabLeadingState::Inline(None)
        );
        assert_eq!(tab_leading_width(TabLeadingState::Inline(None)), 0.);
        for state in [
            State::Working,
            State::Later,
            State::NeedsYou,
            State::Failed,
            State::Unread,
        ] {
            assert_eq!(
                tab_leading_state(false, true, state),
                TabLeadingState::Inline(None)
            );
            assert_eq!(
                tab_leading_state(false, false, state),
                TabLeadingState::Inline(Some(state))
            );
            assert!(tab_leading_width(TabLeadingState::Inline(Some(state))) > 0.);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn space_tab_renders_corner_badge_across_states_and_widths() {
        use crate::linux::mock_shell::{draws, runs_in_a_window};
        use meh_client::tabs::{SpacePanel, Tab};
        use meh_client_mock::Scenario;

        runs_in_a_window(
            "shell::top_row::thread_tabs::tests::space_tab_renders_corner_badge_across_states_and_widths",
            Scenario::Spaces,
            async move |shell, window, cx| {
                draws(2, window, cx).await;
                let space_thread = window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            let thread = shell
                                .hub
                                .read(cx)
                                .index
                                .spaces
                                .values()
                                .find(|space| !space.unavailable)
                                .expect("an available space")
                                .thread_id;
                            shell.go(At::Thread(thread), window, cx);
                            thread
                        })
                    })
                    .unwrap();
                draws(2, window, cx).await;

                window
                    .update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.open_tab_in(
                                space_thread,
                                Tab::space(SpacePanel::Brief),
                                true,
                                window,
                                cx,
                            );
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;

                window
                    .update(cx, |_, _, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.leave_unread(space_thread, cx);
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;

                for state in [
                    State::Quiet,
                    State::Working,
                    State::NeedsYou,
                    State::Unread,
                    State::Failed,
                    State::Later,
                ] {
                    for active in [true, false] {
                        let leading_width = window
                            .update(cx, |_, _, cx| {
                                let shell = shell.read(cx);
                                let (el, width) = shell.render_thread_tab_leading(
                                    space_thread,
                                    space_thread,
                                    active,
                                    state,
                                    SharedString::from("open-tab"),
                                    cx,
                                );
                                assert!(el.is_some(), "space tab always renders its icon tile");
                                width
                            })
                            .unwrap();
                        assert_eq!(leading_width, f32::from(SPACE_ICON) + 8.);
                    }
                }

                window
                    .update(cx, |_, window, cx| {
                        window.resize(size(px(700.), px(640.)));
                        shell.update(cx, |shell, cx| {
                            shell.sidebar.update(cx, |sidebar, _| {
                                sidebar.showing_mut().unsent.insert(space_thread);
                            });
                            cx.notify();
                        });
                    })
                    .unwrap();
                draws(2, window, cx).await;
            },
        );
    }
}
