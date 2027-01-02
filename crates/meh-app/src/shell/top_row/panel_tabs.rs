use super::{
    CHAR_WIDTH, CLOSE_ROOM, DIMMED_OPACITY, LEADING_GAP, MoreLabel, SLOT_WIDTH, TAB_GAP,
    TAB_PADDING, TITLE_MIN, TabRow, TabShell, hidden_until_hover, render_tab_slot, tab_shell,
};
use crate::{
    overlays::{Line as MenuLine, Sits},
    shell::Shell,
    tab_drag::{DragFrom, DragScope, DropTarget},
    theme::look,
    ui,
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::tabs::{Key, Pane, Tab, is_same_key, layout_tabs};
use meh_proto::{id::ThreadId, thread::State};

const SPLIT_TAB_MAX: f32 = 180.;
const READABLE_THREAD_TAB: f32 = 100.;
const ICON: f32 = 14.;
const AROUND_TITLE: f32 = ICON + LEADING_GAP + CLOSE_ROOM;
pub(super) const MIN_SPLIT_TAB: f32 = TAB_PADDING + AROUND_TITLE;

pub(super) struct OtherThread {
    pub thread: ThreadId,
    pub title: String,
    pub mark: Option<State>,
}

#[derive(Default)]
pub(super) struct PanelStrip {
    pub panes: &'static [Pane],
    pub available: f32,
    pub thread_width: f32,
    pub drag_room: f32,
    pub other_threads: Vec<OtherThread>,
    pub adds_from_more: bool,
    pub hides_tabs: bool,
}

struct PanelTabItem<'a> {
    pane: Pane,
    idx: usize,
    tab: &'a Tab,
    title: &'a str,
    active: bool,
    has_news: bool,
    dimmed: bool,
}

pub(super) fn estimate_panel_tab_width(title: &str) -> f32 {
    (MIN_SPLIT_TAB + title.chars().count() as f32 * CHAR_WIDTH).clamp(72., SPLIT_TAB_MAX)
}

pub(super) fn more_label(tabs: usize, others: &[OtherThread]) -> MoreLabel {
    let waiting = others
        .iter()
        .filter(|it| it.mark == Some(State::NeedsYou))
        .count();
    if waiting > 0 {
        let verb = if waiting == 1 { "needs" } else { "need" };
        return MoreLabel {
            count: waiting,
            words: format!("{waiting} {verb} you"),
            mark: Some(State::NeedsYou),
        };
    }
    let has_unread = others.iter().any(|it| it.mark == Some(State::Unread));
    MoreLabel {
        mark: has_unread.then_some(State::Unread),
        ..MoreLabel::of(tabs + others.len())
    }
}

impl Shell {
    pub(super) fn render_panel_tabs(
        &self,
        strip: PanelStrip,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> TabRow {
        let PanelStrip {
            panes,
            available,
            thread_width,
            drag_room,
            other_threads,
            adds_from_more,
            hides_tabs,
        } = strip;
        let places: Vec<(Pane, usize)> = panes
            .iter()
            .flat_map(|&pane| (0..self.side.tabs.of(pane).len()).map(move |idx| (pane, idx)))
            .collect();
        let tabs: Vec<&Tab> = places
            .iter()
            .map(|&(pane, idx)| &self.side.tabs.of(pane)[idx])
            .collect();
        let shown_in = |pane| match pane {
            Pane::Main => self.shown_main_key(window),
            Pane::Split => self.shown_split_key(window),
        };
        let active_idx = (0..tabs.len())
            .find(|&at| shown_in(places[at].0).is_some_and(|key| is_same_key(&tabs[at].key, key)));
        let current_thread = self.active_thread_for_drop();
        let active_drag = self
            .active_tab_drag(cx)
            .filter(|active| active.drag.goes_in_split_of(current_thread));
        let index_of_dragged = |active: &crate::tab_drag::ActiveTabDrag| {
            let dragged = active.drag.tab()?;
            tabs.iter()
                .position(|it| is_same_key(&it.key, &dragged.key))
        };
        let slot = active_drag.and_then(|active| match active.target {
            Some(DropTarget::MainBar(slot)) => Some((Pane::Main, slot)),
            Some(DropTarget::Main) => Some((Pane::Main, usize::MAX)),
            Some(DropTarget::SplitBar(slot)) => Some((Pane::Split, slot)),
            Some(DropTarget::Side) if index_of_dragged(active).is_none() => {
                Some((Pane::Split, usize::MAX))
            }
            _ => None,
        });
        let slot = slot.filter(|(pane, _)| panes.contains(pane));
        let dragged_idx = active_drag
            .filter(|active| matches!(active.drag.from, DragFrom::MainTab | DragFrom::SplitTab))
            .and_then(index_of_dragged);
        let remaining: Vec<usize> = (0..tabs.len())
            .filter(|&idx| !(slot.is_some() && dragged_idx == Some(idx)))
            .collect();
        let titles: Vec<String> = tabs.iter().map(|tab| self.tab_title(tab, cx)).collect();
        let widths: Vec<f32> = remaining
            .iter()
            .map(|&idx| estimate_panel_tab_width(&titles[idx]))
            .collect();
        let active_in_remaining =
            active_idx.and_then(|idx| remaining.iter().position(|&item| item == idx));
        let for_slot = slot.map_or(0., |_| SLOT_WIDTH + TAB_GAP);
        let hidden_at_most = tabs.len().saturating_sub(usize::from(active_idx.is_some()));
        let widest_label = more_label(hidden_at_most, &other_threads);
        let active_width = active_in_remaining
            .map_or(0., |at| TAB_GAP + widths[at].min(MIN_SPLIT_TAB + TITLE_MIN));
        let readable =
            thread_width.min(READABLE_THREAD_TAB) + active_width + 2. * TAB_GAP + drag_room / 2.;
        let is_compact = available - for_slot < readable + widest_label.width(false);
        let more_width = widest_label.width(is_compact);
        let for_others = match other_threads.is_empty() {
            true => 0.,
            false => more_width + TAB_GAP,
        };
        let mut placed = layout_tabs(
            (available - for_slot - for_others).max(0.),
            thread_width,
            &widths,
            active_in_remaining,
            TAB_GAP,
            (more_width - for_others).max(0.),
            drag_room,
        );
        if hides_tabs {
            placed.overflow = (0..remaining.len()).collect();
            placed.visible.clear();
        }
        let in_main = |at: &usize| places[remaining[*at]].0 == Pane::Main;
        let main_tabs = placed.visible.iter().filter(|at| in_main(at)).count();
        let slot = slot.map(|(pane, slot)| match pane {
            Pane::Main => slot.min(main_tabs),
            Pane::Split => slot.saturating_add(main_tabs).min(placed.visible.len()),
        });
        let news = self.side_news(cx);
        let has_unopened_news = self.has_unopened_news(cx);
        let mut elements = Vec::with_capacity(placed.visible.len() + 2);
        for (at, &rem_idx) in placed.visible.iter().enumerate() {
            if slot == Some(at) {
                elements.push(render_tab_slot(self.tab_drag_slot.clone(), cx));
            }
            let idx = remaining[rem_idx];
            let tab = tabs[idx];
            let active = active_idx == Some(idx);
            let has_its_news = match tab.key {
                Key::Overview => has_unopened_news,
                _ => news.iter().any(|item| is_same_key(&item.key, &tab.key)),
            };
            let (pane, place) = places[idx];
            let item = PanelTabItem {
                pane,
                idx: place,
                tab,
                title: &titles[idx],
                active,
                has_news: !active && has_its_news,
                dimmed: slot.is_none() && dragged_idx == Some(idx),
            };
            elements.push(self.render_panel_tab(item, window, cx));
        }
        if slot.is_some_and(|slot| slot >= placed.visible.len()) {
            elements.push(render_tab_slot(self.tab_drag_slot.clone(), cx));
        }
        let hides_overview = placed
            .overflow
            .iter()
            .any(|&rem_idx| tabs[remaining[rem_idx]].key == Key::Overview);
        let hidden: Vec<(Key, String, String)> = placed
            .overflow
            .iter()
            .map(|&rem_idx| {
                let idx = remaining[rem_idx];
                let tab = tabs[idx];
                (tab.key.clone(), titles[idx].clone(), self.tab_icon(tab, cx))
            })
            .collect();
        let more = (!hidden.is_empty() || !other_threads.is_empty()).then(|| {
            let id = match panes.contains(&Pane::Split) {
                true => "more-split-tabs",
                false => "more-main-tabs",
            };
            let label = more_label(hidden.len(), &other_threads);
            self.more_tabs_button(id, &label, is_compact, cx)
                .on_click(self.open_more_tabs(id, hidden, other_threads, adds_from_more, cx))
                .into_any_element()
        });
        TabRow {
            tabs: elements,
            more,
            width: available,
            hides_overview,
        }
    }

    fn render_panel_tab(
        &self,
        item: PanelTabItem<'_>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let PanelTabItem {
            pane,
            idx,
            tab,
            title,
            active,
            has_news,
            dimmed,
        } = item;
        let look = look(cx);
        let (id, closes, from) = match pane {
            Pane::Main => ("main-tab", "main-close-tab", DragFrom::MainTab),
            Pane::Split => ("split-tab", "split-close-tab", DragFrom::SplitTab),
        };
        let group = SharedString::from(format!("{id}-group-{idx}"));
        let icon = match (tab.key.subthread(), self.pull_request_in(&tab.key, cx)) {
            (Some(thread), _) => self.render_subthread_mark(thread, cx),
            (None, Some((icon, tone))) => {
                Some(ui::pr(icon, tone, &look).size(px(ICON)).into_any_element())
            }
            (None, None) => {
                let icon_name = self.tab_icon(tab, cx);
                let icon = ui::icon(ui::known_icon(&icon_name)).size(px(ICON));
                let tone = if active { look.text } else { look.quiet };
                Some(icon.text_color(tone).into_any_element())
            }
        };
        let (close_key, mid_key) = (tab.key.clone(), tab.key.clone());
        let (select_key, right_key) = (tab.key.clone(), tab.key.clone());
        let close = ui::close_tab_button((closes, idx), title, &self.holes, cx)
            .map(|close| hidden_until_hover(close, active, group.clone()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.close_tab(&close_key, window, cx);
            }));
        let trailing = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .children(has_news.then(|| ui::dot(look.news).size(px(6.)).flex_none()))
            .child(close);
        let drag =
            self.make_dragged_tab(tab.clone(), from, None, Some(title.to_owned()), window, cx);
        let rects = self.tab_drag_rects.clone();
        let thread = self.side.thread;
        tab_shell(
            (id, idx),
            TabShell {
                active,
                max_width: SPLIT_TAB_MAX,
                group: Some(group),
                leading: icon,
                title: title.to_owned(),
                title_min: 0.,
                around_title: AROUND_TITLE + if has_news { 8. } else { 0. },
                italic: self.side.tabs.is_preview(&tab.key),
                trailing: Some(trailing.into_any_element()),
            },
            &self.holes,
            cx,
        )
        .named(title.to_owned())
        .when(dimmed, |el| el.opacity(DIMMED_OPACITY))
        .child(
            canvas(
                move |bounds, _, _| {
                    if let Some(thread) = thread {
                        let scope = match pane {
                            Pane::Main => DragScope::Main(thread),
                            Pane::Split => DragScope::Split(thread),
                        };
                        rects.borrow_mut().push((scope, idx, bounds));
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .on_click(cx.listener(
            move |shell, event: &ClickEvent, window, cx| match event.click_count() >= 2 {
                true => shell.pin_preview_tab(&select_key, cx),
                false => shell.select_tab(&select_key, window, cx),
            },
        ))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.close_tab(&mid_key, window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                shell.show_tab_menu(&right_key, event.position, window, cx);
            }),
        )
        .when_some(drag, |el, drag| {
            el.on_drag(drag, self.tab_drag_constructor(cx))
        })
        .into_any_element()
    }

    fn open_more_tabs(
        &self,
        id: &'static str,
        tabs: Vec<(Key, String, String)>,
        others: Vec<OtherThread>,
        adds: bool,
        cx: &Context<Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |shell, _, window, cx| {
            let threads = others.iter().map(|other| {
                let thread = other.thread;
                MenuLine {
                    mark: other.mark,
                    sits: Sits::First,
                    ..MenuLine::new(other.title.clone(), move |shell, window, cx| {
                        shell.select_thread_tab(thread, window, cx);
                    })
                }
            });
            let mut lines: Vec<MenuLine> = threads.collect();
            for (key, title, icon) in &tabs {
                let key = key.clone();
                let pr = shell.pull_request_in(&key, cx);
                lines.push(MenuLine {
                    icon: pr.is_none().then(|| ui::known_icon(icon)),
                    pr,
                    sits: Sits::First,
                    ..MenuLine::new(title.clone(), move |shell, window, cx| {
                        shell.select_tab(&key, window, cx);
                    })
                });
            }
            if adds {
                lines.extend(shell.tab_launcher_lines(cx));
            }
            let at = shell.spots.menu_from_the_left(id);
            shell.show_menu_of(id, at, lines, window, cx);
        })
    }

    pub(super) fn render_add_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        const ID: &str = "split-add";
        ui::icon_button(ID, "plus", "Open a tab", &self.holes, cx)
            .occlude()
            .relative()
            .child(self.spots.record(ID.into()))
            .on_click(cx.listener(|shell, _, window, cx| {
                let at = shell.spots.menu_from_the_left(ID);
                let lines = shell.tab_launcher_lines(cx);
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
    fn what_needs_you_is_said_before_how_many_more_there_are() {
        let thread = |mark| OtherThread {
            thread: ThreadId::made_at(1),
            title: "Cart page".to_owned(),
            mark,
        };
        assert_eq!(more_label(3, &[]), MoreLabel::of(3));
        let others = [thread(None), thread(Some(State::Unread))];
        let unread = more_label(1, &others);
        assert_eq!(unread.words, "3 more");
        assert_eq!(unread.mark, Some(State::Unread));
        assert!(unread.width(true) < unread.width(false));
        let others = [thread(Some(State::NeedsYou)), thread(Some(State::Unread))];
        assert_eq!(more_label(4, &others).words, "1 needs you");
        let others = [thread(Some(State::NeedsYou)), thread(Some(State::NeedsYou))];
        assert_eq!(more_label(0, &others).words, "2 need you");
    }

    #[test]
    fn a_tab_is_never_wider_than_its_limit_or_too_small_to_read() {
        assert_eq!(estimate_panel_tab_width(&"b".repeat(200)), SPLIT_TAB_MAX);
        assert!(estimate_panel_tab_width("Hi") >= 72.);
    }
}
