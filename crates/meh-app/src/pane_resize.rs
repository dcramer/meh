use crate::{shell::Shell, theme::look, ui_inspector::Named as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_desktop::prefs;

const NARROWEST_SIDEBAR: f32 = 240.;
const WIDEST_SIDEBAR: f32 = 480.;
const USUAL_SIDEBAR: f32 = 280.;
const READABLE: f32 = 320.;
const NARROWEST_SPLIT: f32 = 300.;
pub const NARROW_WORKSPACE: f32 = 716.;
pub const NARROW_HYSTERESIS: f32 = 40.;
const ROOM_FOR_A_SIDEBAR: f32 = 760.;
const MOST_OF_THE_WINDOW: f32 = 0.5;
pub const HANDLE: f32 = 6.;
const HELD_LINE: f32 = 2.;
const DEFAULT_SPLIT_RATIO: f32 = 0.44;
const MIN_SPLIT_RATIO: f32 = 0.25;
const MAX_SPLIT_RATIO: f32 = 0.70;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceTier {
    Standard,
    Narrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeEdge {
    Sidebar,
    Split,
}

pub struct Held(ResizeEdge);

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Clone, Copy)]
pub struct Widths {
    window: f32,
    sidebar_hidden: bool,
    sidebar: Option<f32>,
    split_ratio: Option<f32>,
}

impl Widths {
    fn of(kept: &prefs::Window, opened_while_narrow: bool, window: f32) -> Self {
        Self {
            window,
            sidebar_hidden: match window < ROOM_FOR_A_SIDEBAR {
                true => !opened_while_narrow,
                false => kept.sidebar_hidden,
            },
            sidebar: kept.sidebar_width,
            split_ratio: kept.split_ratio,
        }
    }

    pub fn is_narrow(self) -> bool {
        self.window < ROOM_FOR_A_SIDEBAR
    }

    pub fn sidebar(self) -> f32 {
        let most = self.window * MOST_OF_THE_WINDOW;
        let most = most.clamp(NARROWEST_SIDEBAR, WIDEST_SIDEBAR);
        let wanted = self.sidebar.unwrap_or(USUAL_SIDEBAR);
        wanted.clamp(NARROWEST_SIDEBAR, most)
    }

    pub fn beside_sidebar(self) -> f32 {
        let sidebar = if self.sidebar_hidden {
            0.
        } else {
            self.sidebar()
        };
        self.window - sidebar
    }

    pub fn tier_with_hysteresis(self, was_narrow: bool) -> WorkspaceTier {
        let available = self.beside_sidebar();
        if was_narrow {
            if available >= NARROW_WORKSPACE + NARROW_HYSTERESIS {
                WorkspaceTier::Standard
            } else {
                WorkspaceTier::Narrow
            }
        } else if available < NARROW_WORKSPACE {
            WorkspaceTier::Narrow
        } else {
            WorkspaceTier::Standard
        }
    }

    #[cfg(test)]
    pub fn tier(self) -> WorkspaceTier {
        self.tier_with_hysteresis(false)
    }

    pub fn split_ratio(self) -> f32 {
        self.split_ratio
            .unwrap_or(DEFAULT_SPLIT_RATIO)
            .clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO)
    }

    pub fn right_pane(self) -> f32 {
        let usable = self.beside_sidebar().max(NARROWEST_SPLIT);
        let max_split = (usable - READABLE).max(NARROWEST_SPLIT);
        (usable * self.split_ratio()).clamp(NARROWEST_SPLIT, max_split)
    }

    pub fn side_drop_width(self, pane_open: bool) -> f32 {
        let full = self.right_pane();
        if pane_open {
            full
        } else {
            full.min(self.beside_sidebar() * 0.5)
        }
    }

    #[cfg(test)]
    pub fn has_room_for_both(self) -> bool {
        self.tier() == WorkspaceTier::Standard
    }

    fn dragged_split_ratio(self, workspace_left: f32, workspace_width: f32, pointer: f32) -> f32 {
        let usable = workspace_width.max(NARROWEST_SPLIT);
        let wanted = workspace_left + workspace_width - pointer.round() - HANDLE / 2.;
        let max_split = (usable - READABLE).max(NARROWEST_SPLIT);
        let clamped = wanted.clamp(NARROWEST_SPLIT, max_split);
        (clamped / usable).clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO)
    }

    fn dragged(mut self, edge: ResizeEdge, pointer: f32, shows_both: bool) -> f32 {
        let pointer = pointer.round();
        match edge {
            ResizeEdge::Sidebar => {
                let wanted = pointer + HANDLE / 2.;
                let most = self.window - READABLE - NARROWEST_SPLIT;
                self.sidebar = Some(if shows_both { wanted.min(most) } else { wanted });
                self.sidebar()
            }
            ResizeEdge::Split => self.split_ratio(),
        }
    }
}

impl Shell {
    pub fn widths(&self, window: &Window) -> Widths {
        let width = f32::from(window.viewport_size().width);
        Widths::of(&self.kept, self.opened_while_narrow, width)
    }

    pub fn workspace_tier(&self, window: &Window) -> WorkspaceTier {
        let tier = self
            .widths(window)
            .tier_with_hysteresis(self.was_narrow_workspace.get());
        self.was_narrow_workspace.set(tier == WorkspaceTier::Narrow);
        tier
    }

    pub fn is_narrow_workspace(&self, window: &Window) -> bool {
        self.workspace_tier(window) == WorkspaceTier::Narrow
    }

    pub fn is_sidebar_hidden(&self, window: &Window) -> bool {
        self.widths(window).sidebar_hidden
    }

    pub fn turn_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.widths(window).is_narrow() {
            return self.keep(cx, |kept| kept.sidebar_hidden = !kept.sidebar_hidden);
        }
        self.opened_while_narrow = self.is_sidebar_hidden(window);
        cx.notify();
    }

    pub fn hide_sidebar_when_narrow_again(&mut self, window: &Window) {
        if !self.widths(window).is_narrow() {
            self.opened_while_narrow = false;
        }
    }

    pub fn held_edge(&self, cx: &App) -> Option<ResizeEdge> {
        let held = self.held.as_ref()?.upgrade()?;
        Some(held.read(cx).0)
    }

    pub fn drag_edge(
        &mut self,
        event: &DragMoveEvent<ResizeEdge>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let edge = *event.drag(cx);
        let pointer = f32::from(event.event.position.x);
        if edge == ResizeEdge::Split {
            let widths = self.widths(window);
            let left = if widths.sidebar_hidden {
                0.
            } else {
                widths.sidebar()
            };
            let workspace_width = widths.beside_sidebar().max(READABLE + NARROWEST_SPLIT);
            let ratio = widths.dragged_split_ratio(left, workspace_width, pointer);
            self.set_width(edge, Some(ratio), cx);
            return;
        }
        let shows_both = self.is_right_pane_visible(window);
        let width = self.widths(window).dragged(edge, pointer, shows_both);
        self.set_width(edge, Some(width), cx);
    }

    fn set_width(&mut self, edge: ResizeEdge, width: Option<f32>, cx: &mut Context<Self>) {
        self.keep(cx, |kept| match edge {
            ResizeEdge::Sidebar => kept.sidebar_width = width,
            ResizeEdge::Split => kept.split_ratio = width,
        });
    }

    pub fn render_edge(&self, edge: ResizeEdge, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let (id, name) = match edge {
            ResizeEdge::Sidebar => ("sidebar-edge", "Resize the sidebar"),
            ResizeEdge::Split => ("split-edge", "Resize the right pane"),
        };
        let is_held = self.held_edge(cx) == Some(edge);
        let shell = cx.weak_entity();
        let line = div()
            .w(px(HELD_LINE))
            .h_full()
            .when(is_held, |line| line.bg(look.bar))
            .group_hover(id, |line| line.bg(look.bar));
        div()
            .id(id)
            .group(id)
            .role(Role::Splitter)
            .named(name)
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(HANDLE))
            .flex()
            .justify_end()
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .child(line)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |shell, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    shell.set_width(edge, None, cx);
                }
            }))
            .on_drag(edge, move |edge, _, _, cx| {
                let held = cx.new(|_| Held(*edge));
                let _ = shell.update(cx, |shell, _| shell.held = Some(held.downgrade()));
                held
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{HANDLE, ResizeEdge, Widths, WorkspaceTier, prefs};

    fn window(window: f32) -> Widths {
        Widths {
            window,
            sidebar_hidden: false,
            sidebar: None,
            split_ratio: None,
        }
    }

    #[test]
    fn an_edge_follows_the_pointer_until_a_side_is_too_narrow_or_too_wide() {
        let drag = |edge, pointer| window(1400.).dragged(edge, pointer, false);
        assert_eq!(drag(ResizeEdge::Sidebar, 350.), 353.);
        assert_eq!(drag(ResizeEdge::Sidebar, 20.), 240.);
        assert_eq!(drag(ResizeEdge::Sidebar, 1300.), 480.);
    }

    #[test]
    fn responsive_workspace_tier_uses_716px_with_40px_hysteresis() {
        let at_beside = |beside: f32| Widths {
            window: beside,
            sidebar_hidden: true,
            sidebar: None,
            split_ratio: None,
        };
        assert_eq!(
            at_beside(716.).tier_with_hysteresis(false),
            WorkspaceTier::Standard
        );
        assert_eq!(
            at_beside(715.).tier_with_hysteresis(false),
            WorkspaceTier::Narrow
        );
        assert_eq!(
            at_beside(755.).tier_with_hysteresis(true),
            WorkspaceTier::Narrow
        );
        assert_eq!(
            at_beside(756.).tier_with_hysteresis(true),
            WorkspaceTier::Standard
        );
    }

    #[test]
    fn right_pane_width_and_drag_respect_readable_minimums() {
        let w = window(1200.);
        let width = w.right_pane();
        assert!((300.0..=580.0).contains(&width));
        let ratio = w.dragged_split_ratio(280., 900., 680.);
        assert!((0.25..=0.70).contains(&ratio));
        let min_ratio = w.dragged_split_ratio(280., 900., 1400.);
        assert!((min_ratio * 900. - 300.).abs() < 1.0);
        let held = w.dragged_split_ratio(280., 900., 680.);
        assert!((held * 900. - (500. - HANDLE / 2.)).abs() < 1.0);
    }

    #[test]
    fn side_drop_width_matches_open_pane_and_caps_closed_preview() {
        for ratio in [0.25, 0.44, 0.70] {
            let w = Widths {
                split_ratio: Some(ratio),
                ..window(1400.)
            };
            assert_eq!(w.side_drop_width(true), w.right_pane());
            let pane_left = w.sidebar();
            let midpoint = (pane_left + w.window) * 0.5;
            let closed_left = w.window - w.side_drop_width(false);
            assert!(closed_left >= midpoint - 0.01);
        }
        let wide = Widths {
            split_ratio: Some(0.70),
            ..window(1400.)
        };
        assert!(wide.side_drop_width(true) > wide.side_drop_width(false));
    }

    #[test]
    fn a_wider_sidebar_never_takes_the_conversation_away() {
        let mut both = window(1200.);
        assert!(both.has_room_for_both());
        both.sidebar = Some(both.dragged(ResizeEdge::Sidebar, 900., true));
        assert!(both.sidebar() <= 480.);
    }

    #[test]
    fn a_wide_sidebar_gives_way_in_a_small_window_and_comes_back() {
        let wide = |size| Widths {
            sidebar: Some(480.),
            ..window(size)
        };
        assert_eq!(wide(560.).sidebar(), 280.);
        assert_eq!(wide(1400.).sidebar(), 480.);
    }

    #[test]
    fn a_hidden_sidebar_takes_no_room() {
        let hidden = Widths {
            sidebar_hidden: true,
            sidebar: Some(480.),
            ..window(1000.)
        };
        assert_eq!(hidden.beside_sidebar(), 1000.);
    }

    #[test]
    fn a_narrow_window_hides_the_sidebar_until_its_opened_there() {
        for sidebar_hidden in [false, true] {
            let kept = prefs::Window {
                sidebar_hidden,
                ..prefs::Window::default()
            };
            for opened in [false, true] {
                let is_hidden = |window| Widths::of(&kept, opened, window).sidebar_hidden;
                assert_eq!(is_hidden(759.), !opened);
                assert_eq!(is_hidden(760.), sidebar_hidden);
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod window_tests {
    use super::*;
    use crate::{
        linux::mock_shell::{draws, runs_in_a_window},
        shell::At,
    };
    use meh_client::conversation::Wants;
    use meh_client_mock::Scenario;
    use std::prelude::v1::test;

    const NAME: &str =
        "pane_resize::window_tests::a_held_edge_stays_when_the_pointer_enters_the_page";

    #[test]
    fn a_held_edge_stays_when_the_pointer_enters_the_page() {
        runs_in_a_window(NAME, Scenario::Typical, async |shell, window, cx| {
            let does =
                |cx: &mut AsyncApp, does: &dyn Fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
                    let done = window.update(cx, |_, window, cx| {
                        shell.update(cx, |shell, cx| does(shell, window, cx));
                    });
                    done.unwrap();
                };
            let sides = |cx: &mut AsyncApp| {
                let widths = window.update(cx, |_, window, cx| shell.read(cx).widths(window));
                let widths = widths.unwrap();
                (widths.sidebar(), widths.right_pane())
            };
            let enters = |shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>| {
                let At::Thread(thread) = shell.at else {
                    panic!("a thread is open");
                };
                let page = shell.page.clone();
                shell.page_wants(&page, thread, &Wants::Entered, window, cx);
            };
            let gets = |cx: &mut AsyncApp, input: PlatformInput| {
                let got = window.update(cx, |_, window, cx| window.dispatch_event(input, cx));
                got.unwrap();
            };
            does(cx, &|shell, window, cx| {
                window.resize(size(px(1400.), px(640.)));
                if !shell.is_right_pane_visible(window) {
                    shell.toggle_right_pane(window, cx);
                }
            });
            draws(2, window, cx).await;
            for edge in [ResizeEdge::Split, ResizeEdge::Sidebar] {
                let (sidebar, right_pane) = sides(cx);
                let from = match edge {
                    ResizeEdge::Split => 1400. - right_pane,
                    ResizeEdge::Sidebar => sidebar,
                };
                let at = |by: f32| point(px(from - HANDLE / 2. + by), px(300.));
                gets(
                    cx,
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: at(0.),
                        click_count: 1,
                        ..MouseDownEvent::default()
                    }),
                );
                for by in [20., 40.] {
                    gets(
                        cx,
                        PlatformInput::MouseMove(MouseMoveEvent {
                            position: at(by),
                            pressed_button: Some(MouseButton::Left),
                            modifiers: Modifiers::default(),
                        }),
                    );
                    draws(1, window, cx).await;
                }
                let dragged = sides(cx);
                assert_ne!(dragged, (sidebar, right_pane), "{edge:?} follows");
                does(cx, &enters);
                assert_eq!(sides(cx), dragged, "{edge:?} stays at the pointer");
                gets(
                    cx,
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: at(40.),
                        click_count: 1,
                        ..MouseUpEvent::default()
                    }),
                );
                draws(1, window, cx).await;
            }
            does(cx, &enters);
            does(cx, &|_, window, _| {
                let gone = point(px(-1.), px(-1.));
                assert_eq!(window.mouse_position(), gone, "nothing stays lit");
            });
        });
    }
}
