mod platform;
mod window;

use crate::{ActualSize, ZoomIn, ZoomOut, app_state::hub, titlebar};
use gpui_kit::*;
use std::{cell::Cell, rc::Rc};

const USUAL: u16 = 100;
const LEVELS: [u16; 9] = [70, 80, 90, USUAL, 110, 125, 150, 175, 200];
const LIGHTS_LEFT: f32 = 17.;
const LIGHTS_MIDDLE: f32 = titlebar::HEADER / 2.;
const LIGHTS_RADIUS: f32 = 7.;
const ROOM_FOR_LIGHTS: f32 = 84.;

macro_rules! passed_on {
    ($($(#[$when:meta])* fn $name:ident($($own:tt)*) $(-> $gives:ty)?;)*) => {
        $(passed_on!(@one [$(#[$when])*] $name [$($gives)?] $($own)*);)*
    };
    (@one [$(#[$when:meta])*] $name:ident [$($gives:ty)?] &self $(, $with:ident: $kind:ty)*) => {
        $(#[$when])*
        fn $name(&self $(, $with: $kind)*) $(-> $gives)? {
            self.real.$name($($with),*)
        }
    };
    (@one [$(#[$when:meta])*] $name:ident [$($gives:ty)?] &mut self $(, $with:ident: $kind:ty)*) => {
        $(#[$when])*
        fn $name(&mut self $(, $with: $kind)*) $(-> $gives)? {
            self.real.$name($($with),*)
        }
    };
}
use passed_on;

#[derive(Clone)]
pub struct Zoom(Rc<Cell<f32>>);

impl Global for Zoom {}

impl Default for Zoom {
    fn default() -> Self {
        Self(Rc::new(Cell::new(1.)))
    }
}

impl Zoom {
    pub fn application(&self) -> Application {
        #[cfg(target_os = "linux")]
        let real = crate::linux::platform();
        #[cfg(not(target_os = "linux"))]
        let real = gpui_kit::platform::current_platform(false);
        Application::with_platform(Rc::new(platform::Zooming {
            real,
            zoom: self.clone(),
        }))
    }

    fn get(&self) -> f32 {
        self.0.get()
    }

    fn inside(&self, at: Point<Pixels>) -> Point<Pixels> {
        at.map(|side| side / self.get())
    }

    fn size_inside(&self, size: Size<Pixels>) -> Size<Pixels> {
        size.map(|side| side / self.get())
    }

    fn insets_inside(&self, insets: WindowInsets) -> WindowInsets {
        let inside = |side: &Pixels| *side / self.get();
        WindowInsets {
            safe_area: insets.safe_area.map(inside),
            ime: insets.ime.map(inside),
            corner_radii: insets.corner_radii.map(inside),
        }
    }

    fn outside(&self, area: Bounds<Pixels>) -> Bounds<Pixels> {
        area.map(|side| side * self.get())
    }

    fn input_inside(&self, mut input: PlatformInput) -> PlatformInput {
        let move_in = |at: &mut Point<Pixels>| *at = self.inside(*at);
        match &mut input {
            PlatformInput::KeyDown(_)
            | PlatformInput::KeyUp(_)
            | PlatformInput::ModifiersChanged(_) => {}
            PlatformInput::MouseDown(event) => move_in(&mut event.position),
            PlatformInput::MouseUp(event) => move_in(&mut event.position),
            PlatformInput::MousePressure(event) => move_in(&mut event.position),
            PlatformInput::MouseMove(event) => move_in(&mut event.position),
            PlatformInput::MouseExited(event) => move_in(&mut event.position),
            PlatformInput::Scroll(event) => {
                move_in(&mut event.position);
                if let ScrollDelta::Pixels(by) = &mut event.delta {
                    move_in(by);
                }
            }
            PlatformInput::Pinch(event) => move_in(&mut event.position),
            PlatformInput::LongPress(event) => {
                move_in(&mut event.start_position);
                move_in(&mut event.position);
            }
            PlatformInput::TouchDrag(event) => {
                move_in(&mut event.start_position);
                move_in(&mut event.position);
            }
            PlatformInput::BackGesture(event) => move_in(&mut event.start_position),
            PlatformInput::FileDrop(event) => match event {
                FileDropEvent::Entered { position, .. }
                | FileDropEvent::Pending { position }
                | FileDropEvent::Submit { position } => move_in(position),
                FileDropEvent::Exited | FileDropEvent::Ended => {}
            },
            PlatformInput::Touch(event) => {
                move_in(&mut event.position);
                event.predicted_position.iter_mut().for_each(move_in);
            }
        }
        input
    }
}

pub fn start(zoom: Zoom, kept: Option<u16>, cx: &mut App) {
    zoom.0.set(share(kept));
    cx.set_global(zoom);
    cx.on_action(|_: &ZoomIn, cx| change(larger, cx));
    cx.on_action(|_: &ZoomOut, cx| change(smaller, cx));
    cx.on_action(|_: &ActualSize, cx| change(|_| USUAL, cx));
}

pub fn zoom(cx: &App) -> f32 {
    cx.global::<Zoom>().get()
}

pub fn lights(cx: &App) -> Point<Pixels> {
    lights_at(zoom(cx))
}

pub fn lights_at(scale: f32) -> Point<Pixels> {
    let top = LIGHTS_MIDDLE * scale - LIGHTS_RADIUS;
    point(px(LIGHTS_LEFT), px(top))
}

pub fn room_for_lights_width(has_lights: bool, usual: f32, scale: f32) -> f32 {
    if has_lights {
        ROOM_FOR_LIGHTS / scale
    } else {
        usual
    }
}

pub fn room_for_lights(window: &Window, usual: Pixels, cx: &App) -> Pixels {
    let has_lights = cfg!(target_os = "macos") && !window.is_fullscreen();
    px(room_for_lights_width(
        has_lights,
        f32::from(usual),
        zoom(cx),
    ))
}

fn change(to: impl FnOnce(u16) -> u16, cx: &mut App) {
    let hub = hub(cx);
    let next = to(percent(hub.read(cx).prefs.zoom));
    hub.update(cx, |hub, cx| {
        hub.remember(cx, |prefs| prefs.zoom = (next != USUAL).then_some(next));
    });
    cx.global::<Zoom>().0.set(share(Some(next)));
    cx.defer(|cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, cx| {
                #[cfg(target_os = "macos")]
                window.set_traffic_light_position(lights(cx));
                window.bounds_changed(cx);
            });
        }
    });
}

fn percent(kept: Option<u16>) -> u16 {
    let [least, .., most] = LEVELS;
    kept.unwrap_or(USUAL).clamp(least, most)
}

fn share(kept: Option<u16>) -> f32 {
    f32::from(percent(kept)) / 100.
}

fn larger(than: u16) -> u16 {
    let next = LEVELS.into_iter().find(|level| *level > than);
    next.unwrap_or(than)
}

fn smaller(than: u16) -> u16 {
    let next = LEVELS.into_iter().rfind(|level| *level < than);
    next.unwrap_or(than)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn at(share: f32) -> Zoom {
        let zoom = Zoom::default();
        zoom.0.set(share);
        zoom
    }

    #[test]
    fn it_steps_through_every_level_and_stops_at_both_ends() {
        let mut level = USUAL;
        for expected in [110, 125, 150, 175, 200, 200] {
            level = larger(level);
            assert_eq!(level, expected);
        }
        for expected in [175, 150, 125, 110, 100, 90, 80, 70, 70] {
            level = smaller(level);
            assert_eq!(level, expected);
        }
        assert_eq!((larger(120), smaller(120)), (125, 110));
    }

    #[test]
    fn a_kept_level_never_makes_the_app_unusable() {
        assert_eq!(share(None), 1.);
        assert_eq!(share(Some(125)), 1.25);
        assert_eq!(share(Some(0)), 0.7);
        assert_eq!(share(Some(9000)), 2.);
    }

    #[test]
    fn a_click_lands_on_what_is_drawn_there() {
        let click = PlatformInput::MouseDown(MouseDownEvent {
            position: point(px(300.), px(150.)),
            ..Default::default()
        });
        let PlatformInput::MouseDown(inside) = at(1.5).input_inside(click) else {
            panic!("it became something else");
        };
        assert_eq!(inside.position, point(px(200.), px(100.)));
    }

    #[test]
    fn scrolling_follows_the_fingers_at_any_size() {
        let scrolled = |delta| {
            let scroll = PlatformInput::Scroll(ScrollEvent {
                delta,
                ..Default::default()
            });
            match at(2.).input_inside(scroll) {
                PlatformInput::Scroll(event) => event.delta,
                _ => panic!("it became something else"),
            }
        };
        let ScrollDelta::Pixels(by) = scrolled(ScrollDelta::Pixels(point(px(0.), px(40.)))) else {
            panic!("it became lines");
        };
        assert_eq!(by, point(px(0.), px(20.)));
        let ScrollDelta::Lines(by) = scrolled(ScrollDelta::Lines(point(0., 3.))) else {
            panic!("it became pixels");
        };
        assert_eq!(by, point(0., 3.), "a line grows with the text");
    }

    #[test]
    fn mac_lights_stay_centered_in_the_top_row_at_every_zoom_level() {
        for level in LEVELS {
            let scale = share(Some(level));
            let pos = lights_at(scale);
            let center = f32::from(pos.y) + LIGHTS_RADIUS;
            assert!((center - titlebar::HEADER * scale / 2.).abs() < 0.01);
            assert_eq!(pos.x, px(LIGHTS_LEFT));
            let room = room_for_lights_width(true, 14., scale);
            assert!((room * scale - ROOM_FOR_LIGHTS).abs() < 0.01);
        }
        assert_eq!(room_for_lights_width(false, 14., 2.), 14.);
    }
}
