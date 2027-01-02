mod panel_tabs;
mod thread_tabs;
#[cfg(all(test, target_os = "linux"))]
mod window_tests;

use self::{
    panel_tabs::{MIN_SPLIT_TAB, PanelStrip},
    thread_tabs::least_room_for_thread_tabs,
};
use super::{At, Shell, thread_header::ThreadPlace};
use crate::{
    Jump, ToggleConversationView, ToggleSidePanel,
    app_state::{AppState, Status},
    keys,
    panel::artifact_menu::ArtifactMenuPlace,
    tab_drag::make_artifact_drag,
    theme::look,
    titlebar,
    ui::{self, Ring as _, Weight},
    ui_inspector::Named as _,
    zoom,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    sidebar,
    tabs::{Pane, Tab},
};
use meh_proto::{id::ArtifactId, thread::State};
use std::{cell::Cell, rc::Rc};

const MINUTE_MS: u64 = 60_000;
const SEARCH_GAP: f32 = 2.;
const HIDDEN_GAP: f32 = 12.;
const HIDDEN_COMPACT_GAP: f32 = 10.;
const MIN_RIGHT_FOR_SEARCH: f32 = 160.;
const ICON_BUTTON: f32 = 28.;
const TAB_LEFT: f32 = 10.;
const TAB_RIGHT: f32 = 6.;
const LEADING_GAP: f32 = 7.;
const TRAILING_GAP: f32 = 2.;
const TRAILING_OVERHANG: f32 = 3.;
const CLOSE_ROOM: f32 = TRAILING_GAP + ui::CLOSE_TAB - TRAILING_OVERHANG;
const TAB_PADDING: f32 = TAB_LEFT + TAB_RIGHT;
const PANE_LEFT: f32 = 12.;
const PANE_RIGHT: f32 = 8.;
const ROW_RIGHT: f32 = 10.;
const OPEN_ARTIFACT_MAX: f32 = 260.;
pub(crate) const TAB_GAP: f32 = 4.;
const PLACE_PADDING: f32 = 10.;
const MORE_AROUND: f32 = 35.;
const MARK_WIDTH: f32 = 14.;
const DRAG_ROOM: f32 = 48.;
const TITLE_MIN: f32 = 30.;
const ROOM_FOR_WAITING_WORDS: f32 = 260.;
const ROOM_BESIDE_ONE_TAB: f32 = 170.;
const LONE_TAB_DRAG: f32 = 8.;
const MIN_ROOM_FOR_TABS: f32 = 170.;
const WHY_OLD_WIDTH: f32 = 26.;
const CHAR_WIDTH: f32 = 7.4;
const SLOT_WIDTH: f32 = 112.;
const DIMMED_OPACITY: f32 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    left_pad: f32,
    left_width: Option<f32>,
    left_right_pad: f32,
    show_pages: bool,
    show_search: bool,
    search_beside_toggle: bool,
    right_pad: f32,
    compact_trouble: bool,
}

#[derive(Clone, Copy)]
struct LayoutInput {
    is_macos: bool,
    is_fullscreen: bool,
    has_window_buttons: bool,
    zoom: f32,
    window_width: f32,
    sidebar_width: f32,
    sidebar_hidden: bool,
    is_narrow: bool,
}

impl Layout {
    fn compute(input: LayoutInput) -> Self {
        let has_lights = input.is_macos && !input.is_fullscreen;
        let sidebar_pad = crate::sidebar::icon_center() - ICON_BUTTON / 2.;
        let left_pad = zoom::room_for_lights_width(has_lights, sidebar_pad, input.zoom);
        let right_pad = titlebar::room_width(input.has_window_buttons, ROW_RIGHT);
        let left_width = (!input.sidebar_hidden).then(|| {
            let max_left =
                (input.window_width - right_pad - ICON_BUTTON - 4.).max(left_pad + ICON_BUTTON);
            input.sidebar_width.min(max_left)
        });
        let show_search = match left_width {
            Some(width) => width >= left_pad + ICON_BUTTON + SEARCH_GAP + ICON_BUTTON + sidebar_pad,
            None => {
                let left_with_search =
                    left_pad + ICON_BUTTON + SEARCH_GAP + ICON_BUTTON + HIDDEN_GAP;
                input.window_width - left_with_search - right_pad >= MIN_RIGHT_FOR_SEARCH
            }
        };
        let left_right_pad = if !input.sidebar_hidden {
            sidebar_pad
        } else if show_search {
            HIDDEN_GAP
        } else {
            HIDDEN_COMPACT_GAP
        };
        let show_pages = left_width.is_some_and(|width| {
            show_search
                && width
                    >= left_pad
                        + ICON_BUTTON
                        + SEARCH_GAP
                        + ICON_BUTTON
                        + SEARCH_GAP
                        + ICON_BUTTON
                        + sidebar_pad
        });
        Self {
            left_pad,
            left_width,
            left_right_pad,
            show_pages,
            show_search,
            search_beside_toggle: input.sidebar_hidden && show_search,
            right_pad,
            compact_trouble: input.is_narrow,
        }
    }

    fn left_used(self) -> f32 {
        self.left_width.unwrap_or_else(|| {
            let search = if self.search_beside_toggle {
                SEARCH_GAP + ICON_BUTTON
            } else {
                0.
            };
            self.left_pad + ICON_BUTTON + search + self.left_right_pad
        })
    }

    #[cfg(test)]
    fn sidebar_toggle_x(self) -> f32 {
        self.left_pad
    }

    #[cfg(test)]
    fn search_x(self) -> Option<f32> {
        if !self.show_search {
            return None;
        }
        Some(match self.left_width {
            Some(width) => width - self.left_right_pad - ICON_BUTTON,
            None => self.left_pad + ICON_BUTTON + SEARCH_GAP,
        })
    }

    #[cfg(test)]
    fn pages_x(self) -> Option<f32> {
        if !self.show_pages {
            return None;
        }
        self.search_x().map(|x| x - SEARCH_GAP - ICON_BUTTON)
    }

    #[cfg(test)]
    fn tab_x(self) -> f32 {
        self.left_used()
    }

    #[cfg(test)]
    fn side_toggle_right_x(self, window_width: f32) -> f32 {
        window_width - self.right_pad
    }
}

fn place_width(content: f32, available: f32) -> f32 {
    (content + 2. * PLACE_PADDING).min(available / 3.).min(240.)
}

struct TabShell {
    active: bool,
    max_width: f32,
    group: Option<SharedString>,
    leading: Option<AnyElement>,
    title: String,
    title_min: f32,
    around_title: f32,
    italic: bool,
    trailing: Option<AnyElement>,
}

#[derive(Default)]
struct TabRow {
    tabs: Vec<AnyElement>,
    more: Option<AnyElement>,
    width: f32,
    hides_overview: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MoreLabel {
    count: usize,
    words: String,
    mark: Option<State>,
}

impl MoreLabel {
    fn of(count: usize) -> Self {
        Self {
            count,
            words: format!("{count} more"),
            mark: None,
        }
    }

    fn shown(&self, is_compact: bool) -> String {
        match is_compact {
            true => self.count.to_string(),
            false => self.words.clone(),
        }
    }

    fn width(&self, is_compact: bool) -> f32 {
        let mark = self.mark.map_or(0., |_| MARK_WIDTH);
        MORE_AROUND + mark + self.shown(is_compact).chars().count() as f32 * CHAR_WIDTH
    }
}

fn render_tab_slot(drawn_at: Rc<Cell<Option<Bounds<Pixels>>>>, cx: &App) -> AnyElement {
    let look = look(cx);
    div()
        .id("tab-drop-slot")
        .flex_none()
        .w(px(SLOT_WIDTH))
        .h(px(ui::TAB))
        .rounded(ui::corner::CONTROL)
        .bg(look.raise_2)
        .relative()
        .child(record_bounds(drawn_at))
        .into_any_element()
}

fn tab_shell(
    id: impl Into<ElementId>,
    spec: TabShell,
    holes: &ui::Holes,
    cx: &App,
) -> Stateful<Div> {
    let TabShell {
        active,
        max_width,
        group,
        leading,
        title,
        title_min,
        around_title,
        italic,
        trailing,
    } = spec;
    let look = look(cx);
    let title_min = (title.chars().count() as f32 * CHAR_WIDTH).min(title_min);
    ui::pane_tab(div().id(id.into()), title.clone(), active, &look)
        .when_some(group, |tab, group| tab.group(group))
        .relative()
        .flex()
        .flex_shrink(1.)
        .min_w(px(TAB_PADDING + around_title + title_min))
        .max_w(px(max_width))
        .pl(px(TAB_LEFT))
        .pr(px(TAB_RIGHT))
        .gap(px(TRAILING_GAP))
        .items_center()
        .tooltip(ui::tip_below(px(titlebar::HEADER), title.clone(), holes))
        .children(leading.map(|leading| {
            let leading = div().flex().flex_none().items_center().child(leading);
            leading.mr(px(LEADING_GAP - TRAILING_GAP))
        }))
        .child(
            div()
                .min_w(px(title_min))
                .truncate()
                .when(italic, |el| el.italic())
                .child(title),
        )
        .children(
            trailing.map(|trailing| div().flex_none().mr(px(-TRAILING_OVERHANG)).child(trailing)),
        )
}

fn hidden_until_hover(button: Stateful<Div>, is_shown: bool, group: SharedString) -> Stateful<Div> {
    button.when(!is_shown, |button| {
        button
            .opacity(0.)
            .group_hover(group, |style| style.opacity(1.))
    })
}

fn centered(control: AnyElement) -> Div {
    div()
        .flex()
        .flex_none()
        .h_full()
        .items_center()
        .child(control)
}

fn clipped_tabs(tabs: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .min_w_0()
        .h_full()
        .items_center()
        .gap(px(TAB_GAP))
        .overflow_hidden()
        .children(tabs)
}

fn record_bounds(into: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(move |bounds, _, _| into.set(Some(bounds)), |_, (), _, _| {})
        .absolute()
        .inset_0()
}

struct Segments {
    main: f32,
    split: Option<f32>,
}

impl Shell {
    fn render_view_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let (words, icon) = match self.hub.read(cx).prefs.shows_transcript {
            true => ("Show summary", "view-summary"),
            false => ("Show transcript", "view-transcript"),
        };
        let shortcut = keys::that(&ToggleConversationView);
        let tip = match shortcut.is_empty() {
            true => words.to_owned(),
            false => format!("{words} ({shortcut})"),
        };
        ui::icon_button("conversation-view", icon, tip, &self.holes, cx)
            .occlude()
            .on_click(
                cx.listener(|shell, _, window, cx| shell.toggle_conversation_view(window, cx)),
            )
            .into_any_element()
    }

    fn render_expand_button(
        &self,
        id: &'static str,
        expands: Option<&str>,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let (icon, words) = match expands {
            None => ("minimize-2", "Collapse".to_owned()),
            Some(name) => ("maximize-2", format!("Expand {name}")),
        };
        ui::icon_button(id, icon, words, &self.holes, cx)
            .occlude()
            .relative()
            .child(self.spots.record(id.into()))
            .on_click(cx.listener(move |shell, _, window, cx| run(shell, window, cx)))
            .into_any_element()
    }

    fn render_right_pane_button(&self, is_open: bool, cx: &mut Context<Self>) -> AnyElement {
        let words = match is_open {
            true => "Hide the right pane",
            false => "Show the right pane",
        };
        let shortcut = keys::that(&ToggleSidePanel);
        let tip = match shortcut.is_empty() {
            true => words.to_owned(),
            false => format!("{words} ({shortcut})"),
        };
        ui::icon_button("right-pane", "panel-right", tip, &self.holes, cx)
            .occlude()
            .on_click(cx.listener(|shell, _, window, cx| shell.toggle_right_pane(window, cx)))
            .into_any_element()
    }

    fn covering_tab(&self, window: &Window) -> Option<Tab> {
        let tabs = &self.side.tabs;
        let tab = match self.is_split_alone(window) {
            true => tabs.split_active(),
            false => tabs.main_active(),
        };
        tab.filter(|_| self.is_conversation_covered(window))
            .cloned()
    }

    fn top_row_layout(&self, window: &Window, cx: &App) -> Layout {
        let widths = self.widths(window);
        let hidden = self.is_sidebar_hidden(window);
        let window_width = f32::from(window.viewport_size().width);
        Layout::compute(LayoutInput {
            is_macos: cfg!(target_os = "macos"),
            is_fullscreen: window.is_fullscreen(),
            has_window_buttons: titlebar::is_ours(window),
            zoom: zoom::zoom(cx),
            window_width,
            sidebar_width: widths.sidebar(),
            sidebar_hidden: hidden,
            is_narrow: widths.is_narrow(),
        })
    }

    pub(super) fn fits_in_top_row(&self, place: &ThreadPlace, window: &Window, cx: &App) -> bool {
        if self.is_narrow_workspace(window) || self.is_conversation_covered(window) {
            return false;
        }
        let layout = self.top_row_layout(window, cx);
        let widths = self.widths(window);
        let split = self.is_right_pane_visible(window);
        let beside = if split { widths.right_pane() } else { 0. };
        let main = f32::from(window.viewport_size().width) - layout.left_used() - beside;
        let right_pad = if beside > 0. {
            PANE_RIGHT
        } else {
            layout.right_pad
        };
        let hidden = self.is_sidebar_hidden(window);
        let waits = if hidden { 1. } else { 0. };
        let trouble = ConnectionStatus::of(self.hub.read(cx), self.at).filter(|_| hidden);
        let trouble = trouble.map_or(0., |it| it.estimated_width(layout.compact_trouble));
        let buttons = waits + if split { 2. } else { 4. };
        let main_tabs = match self.side.tabs.main.len() {
            0 => 0.,
            tabs => MIN_SPLIT_TAB + MoreLabel::of(tabs).width(true) + 2. * TAB_GAP,
        };
        let threads = self.thread_row(cx).map_or(1, |(_, threads)| threads.len());
        let taken = PANE_LEFT
            + right_pad
            + trouble
            + buttons * (ICON_BUTTON + TAB_GAP)
            + least_room_for_thread_tabs(threads)
            + main_tabs
            + place.least
            + 2. * PLACE_PADDING
            + TAB_GAP;
        taken <= main
    }

    pub(super) fn render_top_row(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let layout = self.top_row_layout(window, cx);
        let widths = self.widths(window);
        let window_width = f32::from(window.viewport_size().width);
        let refused = matches!(
            self.hub.read(cx).status,
            Status::Refused(_) | Status::Suspended | Status::TooOld
        );
        let show_content = !refused && !self.shows_trouble;
        let split =
            (show_content && self.is_right_pane_visible(window)).then(|| widths.right_pane());
        let segments = Segments {
            main: window_width - layout.left_used() - split.unwrap_or(0.),
            split,
        };
        let (split, hides_overview) = segments
            .split
            .map(|width| self.render_split_segment(width, layout.right_pad, window, cx))
            .unzip();
        let has_overview =
            self.is_overview_tab_in_sight(window) && !hides_overview.unwrap_or_default();
        let mut render_main = |has_overview: bool, cx: &mut Context<Self>| {
            self.render_main_segment(&segments, layout, show_content, has_overview, window, cx)
        };
        let main = match render_main(has_overview, cx) {
            (_, true) if has_overview => render_main(false, cx).0,
            (main, _) => main,
        };
        let has_controls = show_content && matches!(self.at, At::Thread(_) | At::Artifact(_));
        div()
            .id("top-row")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(px(titlebar::HEADER))
            .child(self.render_sidebar_segment(layout, refused, window, cx))
            .child(main)
            .children(split)
            .children(titlebar::separator(window, cx).filter(|_| has_controls))
            .into_any_element()
    }

    fn render_sidebar_segment(
        &self,
        layout: Layout,
        refused: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let jump = format!("Jump to anything, {}", keys::that(&Jump));
        let make_search = |cx: &mut Context<Self>| {
            ui::icon_button("jump", "search", jump.clone(), &self.holes, cx)
                .occlude()
                .on_click(cx.listener(|shell, _, window, cx| shell.show_jump(window, cx)))
        };
        let pages = (layout.show_pages && self.setup.is_none() && !refused)
            .then(|| self.render_pages_button(cx))
            .flatten();
        div()
            .flex()
            .flex_none()
            .items_center()
            .h_full()
            .when_some(layout.left_width, |row, width| row.w(px(width)))
            .pl(px(layout.left_pad))
            .pr(px(layout.left_right_pad))
            .child(self.render_sidebar_toggle(window, cx))
            .when(layout.search_beside_toggle, |row| {
                row.child(div().pl(px(SEARCH_GAP)).child(make_search(cx)))
            })
            .when(layout.show_search && !layout.search_beside_toggle, |row| {
                row.child(div().flex_1())
                    .when_some(pages, |row, pages| {
                        row.child(div().pr(px(SEARCH_GAP)).child(pages))
                    })
                    .child(make_search(cx))
            })
    }

    fn render_main_segment(
        &mut self,
        segments: &Segments,
        layout: Layout,
        show_content: bool,
        has_overview: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Div, bool) {
        let look = look(cx);
        let hidden = self.is_sidebar_hidden(window);
        let thread = match self.at {
            At::Thread(thread) if show_content => Some(thread),
            _ => None,
        };
        let has_panels = thread.is_some() && self.side.thread == thread;
        let is_narrow = self.is_narrow_workspace(window);
        let is_expanded = self.is_split_expanded();
        let is_one_row = is_expanded || is_narrow;
        let covering = self.covering_tab(window).filter(|_| has_panels);
        let why_old = covering
            .as_ref()
            .filter(|_| !is_one_row)
            .and_then(|tab| self.why_old(&tab.key, cx));
        let card_action = self.render_card_action(covering, cx);
        let index = &self.hub.read(cx).index;
        let unread = || {
            let unread = sidebar::unread(index);
            let others = unread.iter().filter(|it| Some(**it) != thread).count();
            (others > 0).then(|| (State::Unread, format!("{others} unread")))
        };
        let waits_info = sidebar::need_you(index, thread)
            .map(|words| (State::NeedsYou, words))
            .or_else(unread)
            .filter(|_| hidden);
        let trouble_width = hidden
            .then(|| ConnectionStatus::of(self.hub.read(cx), self.at))
            .flatten()
            .map_or(0., |status| status.estimated_width(layout.compact_trouble));
        let trouble = hidden
            .then(|| self.render_top_trouble(layout.compact_trouble, cx))
            .flatten();
        let artifact_actions = match self.at {
            At::Artifact(id) if show_content => self.render_standalone_artifact_top_actions(id, cx),
            _ => None,
        };
        let is_split = segments.split.is_some();
        let mut buttons: Vec<AnyElement> = vec![];
        let mut buttons_width = 0.;
        if show_content && self.is_conversation_in_sight(window, cx) {
            buttons.push(self.render_view_toggle(cx));
        }
        if has_panels && !has_overview {
            buttons.push(self.render_overview_button(cx));
        }
        let collapse = (has_panels && is_expanded && !is_narrow)
            .then(|| self.render_expand_button("expand-split", None, cx, Self::restore_split));
        let right_pane = (has_panels && !is_split && !is_narrow)
            .then(|| self.render_right_pane_button(is_expanded, cx));
        let icon_buttons =
            buttons.len() + usize::from(collapse.is_some()) + usize::from(right_pane.is_some());
        buttons_width += icon_buttons as f32 * (ICON_BUTTON + TAB_GAP);
        if let Some((action, width)) = card_action {
            buttons.insert(0, action);
            buttons_width += width + TAB_GAP;
        }
        if let Some(why) = why_old {
            buttons.insert(0, ui::why_old(why, &self.holes, cx).into_any_element());
            buttons_width += WHY_OLD_WIDTH + TAB_GAP;
        }
        let right_pad = match is_split {
            true => PANE_RIGHT,
            false => layout.right_pad,
        };
        let has_one_row_of_tabs = is_one_row && self.side.tabs.all().next().is_some();
        let adds = has_panels && !is_split;
        let add_width = if adds { ICON_BUTTON + TAB_GAP } else { 0. };
        let without_add = PANE_LEFT + right_pad + trouble_width + buttons_width;
        let adds_from_more = adds
            && has_one_row_of_tabs
            && segments.main - without_add - add_width < MIN_ROOM_FOR_TABS;
        let reserved = without_add + if adds_from_more { 0. } else { add_width };
        let threads = self.thread_row(cx).map_or(1, |(_, threads)| threads.len());
        let has_several_tabs =
            threads > 1 || has_one_row_of_tabs || !self.side.tabs.main.is_empty();
        let place = thread
            .and_then(|id| self.render_place(id, window, cx))
            .filter(|place| self.fits_in_top_row(place, window, cx));
        let place_least = place
            .as_ref()
            .map_or(0., |place| place.least + 2. * PLACE_PADDING);
        let waits = waits_info.map(|(state, words)| {
            let wide = 28. + words.len() as f32 * 7. + TAB_GAP;
            let room = segments.main - reserved - place_least - wide;
            let is_compact = match has_several_tabs {
                true => room < ROOM_FOR_WAITING_WORDS,
                false => is_split && room < ROOM_BESIDE_ONE_TAB,
            };
            let (label, width) = match is_compact {
                true => (String::new(), ICON_BUTTON + TAB_GAP),
                false => (words.clone(), wide),
            };
            let button = ui::button_named("waiting", words.clone(), label, Weight::Quiet, cx)
                .occlude()
                .when(is_compact, |button| {
                    button
                        .w(px(ICON_BUTTON))
                        .px_0()
                        .gap_0()
                        .justify_center()
                        .tooltip(ui::tip(words, &self.holes))
                })
                .flex_row_reverse()
                .text_color(look.quiet)
                .child(ui::mark(state, false, &look, cx))
                .on_click(cx.listener(|shell, _, window, cx| shell.next_waiting(window, cx)));
            (button, width)
        });
        let waits_width = waits.as_ref().map_or(0., |(_, width)| *width);
        let available = (segments.main - reserved - waits_width).max(0.);
        let place = place.map(|place| {
            let width = place_width(place.width, available).max(place_least);
            (place.line, width)
        });
        let tabs_available = available - place.as_ref().map_or(0., |(_, width)| width + TAB_GAP);
        let add = (adds && !adds_from_more).then(|| self.render_add_tab(cx));
        let row = match self.at {
            At::Thread(current) if show_content && is_one_row => {
                let panes = &[Pane::Main, Pane::Split];
                self.render_one_row_tabs(current, panes, tabs_available, adds_from_more, window, cx)
            }
            At::Thread(_) if show_content => self
                .thread_row(cx)
                .map(|(root, threads)| {
                    self.render_main_tabs((root, &threads), tabs_available, window, cx)
                })
                .unwrap_or_default(),
            At::Artifact(artifact) if show_content => {
                let tabs = vec![self.render_open_artifact_tab(artifact, window, cx)];
                TabRow {
                    tabs,
                    ..TabRow::default()
                }
            }
            _ => TabRow::default(),
        };
        let back_to_threads = self.at.page().filter(|_| hidden).map(|_| {
            ui::button("threads-again", "Back to threads", Weight::Quiet, cx)
                .occlude()
                .text_color(look.quiet)
                .on_click(cx.listener(|shell, _, window, cx| shell.leave_settings(window, cx)))
        });
        let is_lone = row.more.is_none() && row.tabs.len() <= 1;
        let has_drag_room = is_lone && tabs_available >= MIN_SPLIT_TAB + LONE_TAB_DRAG;
        let row_bounds = match self.is_split_expanded() {
            true => self.split_drag_row.clone(),
            false => self.tab_drag_row.clone(),
        };
        let hides_overview = row.hides_overview;
        let segment = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(TAB_GAP))
            .pl(px(PANE_LEFT))
            .pr(px(right_pad))
            .child(record_bounds(row_bounds))
            .children(back_to_threads.map(|button| centered(button.into_any_element())))
            .when(!row.tabs.is_empty(), |line| {
                line.child(clipped_tabs(row.tabs))
            })
            .children(row.more.map(centered))
            .child(match has_drag_room {
                true => div().flex_1().min_w(px(LONE_TAB_DRAG)),
                false => div().flex_1().ml(px(-TAB_GAP)),
            })
            .children(waits.map(|(button, _)| centered(button.into_any_element())))
            .children(trouble.map(centered))
            .children(artifact_actions.map(|actions| centered(actions).min_w_0()))
            .when_some(place, |row, (place, width)| {
                row.child(
                    centered(place.into_any_element())
                        .min_w_0()
                        .max_w(px(width))
                        .px(px(PLACE_PADDING)),
                )
            })
            .children(buttons.into_iter().map(centered))
            .children(add.map(centered))
            .children(collapse.map(centered))
            .children(right_pane.map(centered));
        (segment, hides_overview)
    }

    fn render_split_segment(
        &mut self,
        width: f32,
        right_pad: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Div, bool) {
        let tab = self.side.tabs.split_active().cloned();
        let why_old = tab.as_ref().and_then(|tab| self.why_old(&tab.key, cx));
        let card_action = self.render_card_action(tab, cx);
        let action_width = card_action.as_ref().map_or(0., |(_, width)| *width);
        let old_width = if why_old.is_some() { WHY_OLD_WIDTH } else { 0. };
        let controls = 3. * (ICON_BUTTON + TAB_GAP) + action_width + old_width;
        let available = (width - PANE_RIGHT - right_pad - controls).max(0.);
        let hidden = self.side.tabs.split.len().saturating_sub(1);
        let needed = MIN_SPLIT_TAB + TAB_GAP + MoreLabel::of(hidden).width(true);
        let adds_from_more = hidden > 0 && available < needed;
        let strip = PanelStrip {
            panes: &[Pane::Split],
            available: available
                + if adds_from_more {
                    ICON_BUTTON + TAB_GAP
                } else {
                    0.
                },
            adds_from_more,
            ..PanelStrip::default()
        };
        let row = self.render_panel_tabs(strip, window, cx);
        let shown = self.side.tabs.split_active();
        let name = shown.map_or_else(|| "tab".to_owned(), |tab| self.tab_title(tab, cx));
        let expand =
            self.render_expand_button("expand-split", Some(&name), cx, |shell, window, cx| {
                shell.expand_split(window, cx);
            });
        let segment = div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w(px(width))
            .h_full()
            .gap(px(TAB_GAP))
            .pl(px(PANE_RIGHT))
            .pr(px(right_pad))
            .child(record_bounds(self.split_drag_row.clone()))
            .child(clipped_tabs(row.tabs))
            .children(row.more)
            .child(div().flex_1())
            .children(why_old.map(|why| ui::why_old(why, &self.holes, cx)))
            .children(card_action.map(|(action, _)| action))
            .children((!adds_from_more).then(|| self.render_add_tab(cx)))
            .child(expand)
            .child(self.render_right_pane_button(true, cx));
        (segment, row.hides_overview)
    }

    fn render_open_artifact_tab(
        &self,
        artifact: ArtifactId,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let summary = self.hub.read(cx).index.artifacts.get(&artifact);
        let icon = summary
            .and_then(|summary| summary.icon.as_deref())
            .map_or("layout-grid", ui::known_icon);
        let name = summary.map_or_else(|| "Artifact".to_owned(), |summary| summary.name.clone());
        let leading = ui::icon(icon)
            .size(px(14.))
            .text_color(look(cx).quiet)
            .into_any_element();
        let drag = self
            .can_pin_artifact(artifact, cx)
            .then(|| make_artifact_drag(summary?, window.window_handle().window_id()))
            .flatten();
        tab_shell(
            "open-tab",
            TabShell {
                active: true,
                max_width: OPEN_ARTIFACT_MAX,
                group: None,
                leading: Some(leading),
                title: name,
                title_min: TITLE_MIN,
                around_title: 14. + LEADING_GAP,
                italic: false,
                trailing: None,
            },
            &self.holes,
            cx,
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let place = ArtifactMenuPlace::Standalone;
                shell.show_artifact_menu(artifact, place, event.position, window, cx);
            }),
        )
        .when_some(drag, |el, drag| {
            el.on_drag(drag, self.tab_drag_constructor(cx))
        })
        .into_any_element()
    }

    fn more_tabs_button(
        &self,
        id: &'static str,
        label: &MoreLabel,
        is_compact: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let look = look(cx);
        let connected = !self.is_disconnected(cx);
        ui::tab(
            div().id(id).role(Role::Button).named(label.words.clone()),
            false,
            &look,
        )
        .tab_index(0)
        .ring(look.focus)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(ui::TAB))
        .px(px(9.))
        .rounded(ui::corner::CONTROL)
        .text_size(ui::text::LABEL)
        .child(self.spots.record(id.into()))
        .children(
            label
                .mark
                .map(|state| ui::mark(state, connected, &look, cx)),
        )
        .child(label.shown(is_compact))
        .child(
            ui::icon("chevron-down")
                .size(px(13.))
                .text_color(look.quiet),
        )
    }

    fn render_top_trouble(&self, compact: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let status = ConnectionStatus::of(self.hub.read(cx), self.at)?;
        let right = if compact {
            status.unsent
        } else {
            status.unsent.or(status.since)
        };
        let look = look(cx);
        let icon_color = if status.is_warning {
            look.needs_you
        } else {
            look.failed
        };
        let words = SharedString::from(status.words);
        let tip = words.clone();
        let line = ui::selectable_row(div().id("trouble"), words.clone(), false, &look)
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.))
            .h(px(ICON_BUTTON))
            .px(px(8.))
            .rounded(ui::corner::CONTROL)
            .when(compact, |button| button.tooltip(ui::tip(tip, &self.holes)))
            .child(
                ui::icon(status.icon)
                    .size(px(15.))
                    .text_color(icon_color)
                    .flex_none(),
            )
            .when(!compact, |button| {
                button.child(
                    div()
                        .text_size(ui::text::LABEL)
                        .text_color(look.text)
                        .child(words),
                )
            })
            .when_some(right, |button, right| {
                button.child(
                    div()
                        .text_size(ui::text::NOTE)
                        .text_color(look.quiet)
                        .font_features(ui::even_digits())
                        .child(right),
                )
            })
            .on_click(cx.listener(|shell, _, window, cx| shell.show_trouble(window, cx)));
        Some(line.into_any_element())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ConnectionStatus {
    pub icon: &'static str,
    pub is_warning: bool,
    pub words: String,
    pub unsent: Option<String>,
    pub since: Option<String>,
}

impl ConnectionStatus {
    pub fn of(hub: &AppState, at: At) -> Option<Self> {
        let trouble = hub.trouble_line()?;
        if at == At::Nothing && !matches!(hub.status, Status::TooOld) {
            return None;
        }
        let waiting = hub.board.waiting();
        let now = meh_client::now_ms();
        let since = hub.board.cut_off_since_ms();
        let since = since.filter(|since| now.saturating_sub(*since) >= MINUTE_MS);
        Some(Self {
            icon: trouble.icon,
            is_warning: trouble.is_warning,
            words: trouble.words,
            unsent: (waiting > 0).then(|| format!("{waiting} unsent")),
            since: since.map(|since| meh_client::formatting::age(since, now)),
        })
    }

    fn estimated_width(&self, compact: bool) -> f32 {
        let wide = |words: &String| words.len() as f32 * 7.;
        let words = match compact {
            true => self.unsent.as_ref().map_or(0., wide),
            false => {
                let right = self.unsent.as_ref().or(self.since.as_ref());
                self.words.len() as f32 * 7.5 + right.map_or(0., |right| 10. + wide(right))
            }
        };
        34. + words + TAB_GAP
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn sidebar_toggle_never_moves_when_toggled_on_any_platform() {
        for (is_macos, is_fullscreen, has_buttons, zoom) in [
            (true, false, false, 1.0),
            (true, false, false, 2.0),
            (true, true, false, 1.0),
            (false, false, true, 1.0),
            (false, false, false, 1.0),
        ] {
            let shown = Layout::compute(LayoutInput {
                is_macos,
                is_fullscreen,
                has_window_buttons: has_buttons,
                zoom,
                window_width: 1200.,
                sidebar_width: 280.,
                sidebar_hidden: false,
                is_narrow: false,
            });
            let hidden = Layout::compute(LayoutInput {
                is_macos,
                is_fullscreen,
                has_window_buttons: has_buttons,
                zoom,
                window_width: 1200.,
                sidebar_width: 280.,
                sidebar_hidden: true,
                is_narrow: false,
            });
            if !is_macos || is_fullscreen {
                assert_eq!(shown.sidebar_toggle_x() + ICON_BUTTON / 2., 26.);
            }
            assert_eq!(
                shown.search_x().unwrap() + ICON_BUTTON / 2.,
                shown.tab_x() - crate::sidebar::icon_center()
            );
            assert_eq!(shown.sidebar_toggle_x(), hidden.sidebar_toggle_x());
            assert_eq!(shown.tab_x(), 280.);
            assert_eq!(
                hidden.search_x(),
                Some(hidden.sidebar_toggle_x() + ICON_BUTTON + SEARCH_GAP)
            );
            assert!(
                hidden.tab_x()
                    >= hidden.search_x().unwrap() + ICON_BUTTON + f32::from(ui::corner::POPUP)
            );
            assert!(shown.show_pages);
            assert!(!hidden.show_pages);
            assert_eq!(
                shown.pages_x(),
                Some(shown.search_x().unwrap() - SEARCH_GAP - ICON_BUTTON)
            );
            assert_eq!(hidden.pages_x(), None);
            assert!(shown.show_search);
            assert!(hidden.show_search);
            assert!(!shown.search_beside_toggle);
            assert!(hidden.search_beside_toggle);
        }
    }

    #[test]
    fn search_gives_way_in_cramped_windows_on_windows() {
        let cramped = Layout::compute(LayoutInput {
            is_macos: false,
            is_fullscreen: false,
            has_window_buttons: true,
            zoom: 2.0,
            window_width: 340.,
            sidebar_width: 280.,
            sidebar_hidden: true,
            is_narrow: true,
        });
        assert!(!cramped.show_search);
        assert!(!cramped.search_beside_toggle);
        assert_eq!(cramped.search_x(), None);
        assert!(340. - cramped.left_used() - cramped.right_pad >= MIN_RIGHT_FOR_SEARCH);

        let narrow_regular = Layout::compute(LayoutInput {
            is_macos: false,
            is_fullscreen: false,
            has_window_buttons: true,
            zoom: 1.0,
            window_width: 700.,
            sidebar_width: 280.,
            sidebar_hidden: true,
            is_narrow: true,
        });
        assert!(narrow_regular.show_search);
        assert!(narrow_regular.search_beside_toggle);
    }

    #[test]
    fn windows_reserves_room_for_window_buttons_and_keeps_side_toggle_steady() {
        let windows = Layout::compute(LayoutInput {
            is_macos: false,
            is_fullscreen: false,
            has_window_buttons: true,
            zoom: 1.0,
            window_width: 1200.,
            sidebar_width: 280.,
            sidebar_hidden: false,
            is_narrow: false,
        });
        let mac = Layout::compute(LayoutInput {
            is_macos: true,
            is_fullscreen: false,
            has_window_buttons: false,
            zoom: 1.0,
            window_width: 1200.,
            sidebar_width: 280.,
            sidebar_hidden: false,
            is_narrow: false,
        });
        assert!(windows.right_pad > mac.right_pad);
        assert_eq!(
            windows.side_toggle_right_x(1200.),
            1200. - windows.right_pad
        );
        assert_eq!(windows.right_pad, 123.);
        assert_eq!(mac.right_pad, ROW_RIGHT);
    }

    #[test]
    fn side_toggle_still_fits_at_max_zoom_with_sidebar_open_on_windows() {
        let cramped = Layout::compute(LayoutInput {
            is_macos: false,
            is_fullscreen: false,
            has_window_buttons: true,
            zoom: 2.0,
            window_width: 250.,
            sidebar_width: 240.,
            sidebar_hidden: false,
            is_narrow: true,
        });
        let left_width = cramped.left_width.unwrap();
        assert!(left_width + ICON_BUTTON + cramped.right_pad <= 250.);
        assert!(!cramped.show_pages);
    }

    #[test]
    fn narrow_window_compacts_connection_status() {
        let wide = Layout::compute(LayoutInput {
            is_macos: false,
            is_fullscreen: false,
            has_window_buttons: true,
            zoom: 1.0,
            window_width: 1200.,
            sidebar_width: 280.,
            sidebar_hidden: true,
            is_narrow: false,
        });
        let narrow = Layout::compute(LayoutInput {
            is_macos: false,
            is_fullscreen: false,
            has_window_buttons: true,
            zoom: 1.0,
            window_width: 600.,
            sidebar_width: 280.,
            sidebar_hidden: true,
            is_narrow: true,
        });
        assert!(!wide.compact_trouble);
        assert!(narrow.compact_trouble);
    }

    #[test]
    fn a_project_name_takes_at_most_a_third() {
        assert_eq!(place_width(40., 720.), 60.);
        assert_eq!(place_width(500., 600.), 200.);
    }
}
