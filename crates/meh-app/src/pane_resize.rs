use crate::{
    shell::{GAP, Shell},
    theme::look,
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_desktop::prefs;

const NARROWEST_PANEL: f32 = 300.;
const NARROWEST_SIDEBAR: f32 = 240.;
const WIDEST_SIDEBAR: f32 = 480.;
const USUAL_SIDEBAR: f32 = 280.;
const USUAL_PANEL: f32 = 440.;
const READABLE: f32 = 320.;
const ROOM_FOR_A_SIDEBAR: f32 = 760.;
const MOST_OF_THE_WINDOW: f32 = 0.5;
const MOST_BESIDE_THE_SIDEBAR: f32 = 0.62;
const INSIDE_THE_SIDEBAR: f32 = 6.;
const LINE: f32 = 2.;
const GRIP: f32 = 28.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeEdge {
    Sidebar,
    Panel,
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
    panel: Option<f32>,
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
            panel: kept.panel_width,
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
            GAP
        } else {
            self.sidebar()
        };
        self.window - sidebar - GAP * 2.
    }

    fn room_for_both(self) -> f32 {
        self.beside_sidebar() - GAP
    }

    pub fn panel(self) -> f32 {
        let most = self.room_for_both() * MOST_BESIDE_THE_SIDEBAR;
        let wanted = self.panel.unwrap_or(USUAL_PANEL);
        wanted.clamp(NARROWEST_PANEL, most.max(NARROWEST_PANEL))
    }

    pub fn has_room_for_both(self) -> bool {
        self.room_for_both() >= READABLE + NARROWEST_PANEL
    }

    fn dragged(mut self, edge: ResizeEdge, pointer: f32, shows_both: bool) -> f32 {
        let pointer = pointer.round();
        match edge {
            ResizeEdge::Sidebar => {
                let wanted = pointer + INSIDE_THE_SIDEBAR / 2.;
                let most = self.window - GAP * 3. - READABLE - NARROWEST_PANEL;
                self.sidebar = Some(if shows_both { wanted.min(most) } else { wanted });
                self.sidebar()
            }
            ResizeEdge::Panel => {
                self.panel = Some(self.window - GAP * 2. - pointer - GAP / 2.);
                self.panel()
            }
        }
    }
}

impl Shell {
    pub fn widths(&self, window: &Window) -> Widths {
        let width = f32::from(window.viewport_size().width);
        Widths::of(&self.kept, self.opened_while_narrow, width)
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
        let shows_both = self.is_side_open() && !self.is_side_alone(window);
        let pointer = f32::from(event.event.position.x);
        let width = self.widths(window).dragged(edge, pointer, shows_both);
        self.set_width(edge, Some(width), cx);
    }

    fn set_width(&mut self, edge: ResizeEdge, width: Option<f32>, cx: &mut Context<Self>) {
        self.keep(cx, |kept| match edge {
            ResizeEdge::Sidebar => kept.sidebar_width = width,
            ResizeEdge::Panel => kept.panel_width = width,
        });
    }

    pub fn render_edge(&self, edge: ResizeEdge, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let (id, name) = match edge {
            ResizeEdge::Sidebar => ("sidebar-edge", "Resize the sidebar"),
            ResizeEdge::Panel => ("panel-edge", "Resize the side panel"),
        };
        let is_held = self.held_edge(cx) == Some(edge);
        let shell = cx.weak_entity();
        let line = div()
            .w(px(LINE))
            .rounded_full()
            .map(|line| match (is_held, edge) {
                (true, _) => line.h_full().bg(look.bar),
                (false, ResizeEdge::Sidebar) => line.h(px(GRIP)).bg(look.line),
                (false, ResizeEdge::Panel) => line.h_full().bg(transparent_black()),
            })
            .group_hover(id, |line| line.h_full().bg(look.bar));
        div()
            .id(id)
            .group(id)
            .role(Role::Splitter)
            .named(name)
            .absolute()
            .top_0()
            .bottom_0()
            .map(|handle| match edge {
                ResizeEdge::Sidebar => handle.right_0().w(px(INSIDE_THE_SIDEBAR)),
                ResizeEdge::Panel => handle.left_0().w(px(GAP)),
            })
            .py(px(10.))
            .flex()
            .items_center()
            .justify_center()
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
    use super::{ResizeEdge, Widths, prefs};

    fn window(window: f32) -> Widths {
        Widths {
            window,
            sidebar_hidden: false,
            sidebar: None,
            panel: None,
        }
    }

    #[test]
    fn an_edge_follows_the_pointer_until_a_side_is_too_narrow_or_too_wide() {
        let drag = |edge, pointer| window(1400.).dragged(edge, pointer, false);
        assert_eq!(drag(ResizeEdge::Sidebar, 350.), 353.);
        assert_eq!(drag(ResizeEdge::Sidebar, 20.), 240.);
        assert_eq!(drag(ResizeEdge::Sidebar, 1300.), 480.);
        assert_eq!(drag(ResizeEdge::Panel, 880.), 500.);
        assert_eq!(drag(ResizeEdge::Panel, 1390.), 300.);
        let widest = drag(ResizeEdge::Panel, 0.);
        assert!(widest < window(1400.).beside_sidebar() - 300.);
    }

    #[test]
    fn a_wider_sidebar_never_takes_the_conversation_away() {
        let mut both = window(1000.);
        assert!(both.has_room_for_both());
        both.sidebar = Some(both.dragged(ResizeEdge::Sidebar, 900., true));
        assert!(both.has_room_for_both());
        assert_eq!(both.sidebar(), 356.);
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
        assert_eq!(hidden.beside_sidebar(), 976.);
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
