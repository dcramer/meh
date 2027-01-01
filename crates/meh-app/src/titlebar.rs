use crate::{mascot_renderer::Sky, theme::look, ui, ui_inspector::Named as _};
use gpui_kit::component::GlobalState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_desktop::wsl;
use std::{cell::Cell, rc::Rc};

pub const HEADER: f32 = 48.;
const GROUND: f32 = 28.;
const EACH: f32 = 34.;
const TO_THE_CORNER: f32 = (HEADER - EACH) / 2.;
const BEFORE_SEPARATOR: f32 = 8.;
const BEFORE_THEM: f32 = BEFORE_SEPARATOR * 2. + 1. - (EACH - GROUND) / 2.;
const ROOM: f32 = BEFORE_THEM + EACH * 3. + TO_THE_CORNER;
const POINTED_AT: f32 = 0.14;

#[cfg(test)]
thread_local!(pub static DRAWS_BUTTONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

pub fn is_ours(window: &Window) -> bool {
    #[cfg(test)]
    if DRAWS_BUTTONS.get() {
        return true;
    }
    wsl::is_here() && !window.is_fullscreen()
}

pub fn room_width(has_buttons: bool, usual: f32) -> f32 {
    if has_buttons { ROOM } else { usual }
}

pub fn room_for_buttons(window: &Window, usual: Pixels) -> Pixels {
    px(room_width(is_ours(window), f32::from(usual)))
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Held {
    #[default]
    Elsewhere,
    Pressed,
    Clicked,
}

#[derive(Clone, Default)]
pub struct Grip(Rc<Cell<Held>>);

#[derive(Debug, PartialEq)]
enum Does {
    Nothing,
    Move,
    DoubleClick,
}

impl Grip {
    fn someone_presses(&self, clicks: usize) {
        if clicks <= 1 {
            self.0.set(Held::Elsewhere);
        }
    }

    fn pressed(&self, clicks: usize, is_taken: bool) -> Does {
        if is_taken {
            self.0.set(Held::Elsewhere);
        } else if clicks <= 1 {
            self.0.set(Held::Pressed);
        } else if clicks == 2 && self.0.take() != Held::Elsewhere {
            return Does::DoubleClick;
        }
        Does::Nothing
    }

    fn pulled(&self, held: Option<MouseButton>) -> Does {
        if held == Some(MouseButton::Left) && self.0.get() == Held::Pressed {
            self.0.set(Held::Clicked);
            Does::Move
        } else {
            Does::Nothing
        }
    }

    fn released(&self) {
        if self.0.get() == Held::Pressed {
            self.0.set(Held::Clicked);
        }
    }

    fn listen(self, window: &mut Window) {
        let (pulled, released) = (self.clone(), self.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
            if phase == DispatchPhase::Capture {
                self.someone_presses(event.click_count);
            }
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
            if phase == DispatchPhase::Capture {
                released.released();
            }
        });
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
            if phase == DispatchPhase::Capture && pulled.pulled(event.pressed_button) == Does::Move
            {
                window.start_window_move();
            }
        });
    }
}

pub fn drag_strip(grip: &Grip, window: &Window) -> Option<Div> {
    let moves_it_ourselves = cfg!(target_os = "macos") && !window.is_fullscreen();
    let strip = || {
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEADER))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                GlobalState::suppress_text_selection(cx);
            })
    };
    if is_ours(window) {
        return Some(strip().window_control_area(WindowControlArea::Drag));
    }
    moves_it_ourselves.then(|| {
        let (pressed, listens) = (grip.clone(), grip.clone());
        strip()
            .on_mouse_down(MouseButton::Left, move |event, window, _| {
                let is_taken = window.default_prevented();
                if pressed.pressed(event.click_count, is_taken) == Does::DoubleClick {
                    double_clicked(window);
                }
            })
            .child(canvas(|_, _, _| {}, move |_, (), window, _| listens.listen(window)).size_0())
    })
}

pub fn separator(window: &Window, cx: &App) -> Option<Div> {
    is_ours(window).then(|| {
        div()
            .absolute()
            .top_0()
            .right(px(ROOM - BEFORE_SEPARATOR - 1.))
            .h(px(HEADER))
            .flex()
            .items_center()
            .child(ui::vertical_separator(cx))
    })
}

fn double_clicked(window: &Window) {
    #[cfg(target_os = "macos")]
    if fills_on_double_click() {
        return window.zoom_window();
    }
    window.titlebar_double_click();
}

#[cfg(target_os = "macos")]
fn fills_on_double_click() -> bool {
    use objc2_foundation::{NSUserDefaults, ns_string};
    let picked =
        NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleActionOnDoubleClick"));
    picked.is_some_and(|picked| picked.to_string() == "Fill")
}

pub fn render_buttons(on: Option<Sky>, window: &Window, cx: &App) -> Option<AnyElement> {
    if !is_ours(window) {
        return None;
    }
    let (size, icon) = if window.is_maximized() {
        ("Restore", "window-restore")
    } else {
        ("Maximize", "window-maximize")
    };
    let all = [
        ("Minimize", "window-minimize", WindowControlArea::Min),
        (size, icon, WindowControlArea::Max),
        ("Close", "window-close", WindowControlArea::Close),
    ];
    let all = all.map(|(name, icon, does)| button(name, icon, does, on, cx));
    let all = div().absolute().top_0().right_0().flex().children(all);
    Some(deferred(all).with_priority(50).into_any_element())
}

fn button(
    name: &'static str,
    icon: &'static str,
    does: WindowControlArea,
    on: Option<Sky>,
    cx: &App,
) -> impl IntoElement {
    let look = look(cx);
    let is_last = does == WindowControlArea::Close;
    let (ink, ground) = match on {
        Some(sky) => (
            sky.ink,
            Rgba {
                a: POINTED_AT,
                ..sky.ink
            },
        ),
        None => (look.quiet, look.raise_2),
    };
    let id = SharedString::from(format!("window-{name}"));
    div()
        .id(id.clone())
        .group(id.clone())
        .role(Role::Button)
        .named(name)
        .occlude()
        .window_control_area(does)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(HEADER))
        .w(px(EACH))
        .when(is_last, |last| {
            last.w(px(EACH + TO_THE_CORNER)).pr(px(TO_THE_CORNER))
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(GROUND))
                .rounded(ui::corner::CONTROL)
                .group_hover(id, |button| button.bg(ground))
                .child(ui::icon(icon).size(px(14.)).text_color(ink)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn click(grip: &Grip, clicks: usize, is_on_the_strip: bool) -> Does {
        grip.someone_presses(clicks);
        if is_on_the_strip {
            grip.pressed(clicks, false)
        } else {
            Does::Nothing
        }
    }

    #[test]
    fn a_double_click_counts_only_if_both_were_on_the_strip() {
        let grip = Grip::default();
        assert_eq!(click(&grip, 1, true), Does::Nothing);
        assert_eq!(click(&grip, 2, true), Does::DoubleClick);
        assert_eq!(click(&grip, 3, true), Does::Nothing);

        click(&grip, 1, true);
        grip.pulled(Some(MouseButton::Left));
        let with_a_shaky_hand = click(&grip, 2, true);
        assert_eq!(with_a_shaky_hand, Does::DoubleClick);

        click(&grip, 1, true);
        click(&grip, 1, false);
        let after_a_button_moved_away = click(&grip, 2, true);
        assert_eq!(after_a_button_moved_away, Does::Nothing);
    }

    #[test]
    fn a_button_on_the_strip_keeps_its_presses() {
        let grip = Grip::default();
        for clicks in [1, 2] {
            grip.someone_presses(clicks);
            assert_eq!(grip.pressed(clicks, true), Does::Nothing);
            assert_eq!(grip.pulled(Some(MouseButton::Left)), Does::Nothing);
        }

        click(&grip, 1, true);
        grip.someone_presses(2);
        let on_a_button_that_came = grip.pressed(2, true);
        assert_eq!(on_a_button_that_came, Does::Nothing);
    }

    #[test]
    fn it_moves_once_and_only_when_pulled_from_the_strip() {
        let left = Some(MouseButton::Left);
        let grip = Grip::default();
        assert_eq!(grip.pulled(left), Does::Nothing);
        click(&grip, 1, true);
        assert_eq!(grip.pulled(left), Does::Move);
        assert_eq!(grip.pulled(left), Does::Nothing);

        click(&grip, 1, true);
        grip.released();
        let as_a_file_is_dropped = grip.pulled(left);
        assert_eq!(as_a_file_is_dropped, Does::Nothing);
        assert_eq!(click(&grip, 2, true), Does::DoubleClick);

        click(&grip, 1, true);
        assert_eq!(grip.pulled(None), Does::Nothing);
        click(&grip, 1, false);
        assert_eq!(grip.pulled(left), Does::Nothing);
    }

    #[test]
    fn windows_buttons_clear_the_top_row_and_align_with_the_corner() {
        let buttons_width = EACH * 3. + TO_THE_CORNER;
        assert_eq!(room_width(true, 8.), BEFORE_THEM + buttons_width);
        assert_eq!(room_width(false, 8.), 8.);
        let close_inset = (EACH - GROUND) / 2. + TO_THE_CORNER;
        let vertical_inset = (HEADER - GROUND) / 2.;
        assert_eq!(close_inset, vertical_inset);
        let after_separator = BEFORE_THEM - BEFORE_SEPARATOR - 1. + (EACH - GROUND) / 2.;
        assert_eq!(after_separator, BEFORE_SEPARATOR);
    }
}
