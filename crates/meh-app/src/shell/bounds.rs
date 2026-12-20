use super::Role;
use gpui_kit::*;
use meh_desktop::prefs;

const USUAL: Size<Pixels> = size(px(1180.), px(780.));
const ROUNDING: Pixels = px(1.);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    At(Bounds<Pixels>),
    Maximized,
}

pub fn opening(role: Role, kept: &prefs::Window, cx: &App) -> WindowBounds {
    let usual = || Bounds::centered(None, USUAL, cx);
    if role != Role::Main {
        return WindowBounds::Windowed(usual());
    }
    let bounds = kept.bounds.map_or_else(usual, |[x, y, width, height]| {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    });
    match kept.maximized {
        true => WindowBounds::Maximized(bounds),
        false => WindowBounds::Windowed(bounds),
    }
}

pub fn keep(kept: &mut prefs::Window, window: &Window, cx: &App) {
    let screen = || Some(window.display(cx)?.bounds());
    match seen(window.window_bounds(), window.bounds(), screen) {
        Some(Seen::At(at)) => {
            let sides = [at.origin.x, at.origin.y, at.size.width, at.size.height];
            kept.bounds = Some(sides.map(f32::from));
            kept.maximized = false;
        }
        Some(Seen::Maximized) => kept.maximized = true,
        None => {}
    }
}

fn seen(
    restored: WindowBounds,
    shown: Bounds<Pixels>,
    screen: impl FnOnce() -> Option<Bounds<Pixels>>,
) -> Option<Seen> {
    let restored = match restored {
        WindowBounds::Windowed(restored) => restored,
        WindowBounds::Maximized(_) => return Some(Seen::Maximized),
        WindowBounds::Fullscreen(_) => return None,
    };
    let differs = |a: Pixels, b: Pixels| (a - b).abs() > ROUNDING;
    let is_snapped = differs(restored.size.width, shown.size.width)
        || differs(restored.size.height, shown.size.height);
    if !is_snapped {
        return Some(Seen::At(restored));
    }
    let is_on_screen = screen().is_some_and(|screen| screen.contains(&shown.center()));
    is_on_screen.then_some(Seen::At(shown))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn at(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    fn on_a_wide_screen(restored: WindowBounds, shown: Bounds<Pixels>) -> Option<Seen> {
        seen(restored, shown, || Some(at(0., 0., 3440., 1440.)))
    }

    #[test]
    fn a_window_snapped_to_half_the_screen_is_kept_there() {
        let before = WindowBounds::Windowed(at(2535., 366., 1274., 967.));
        let half = at(1721., 0., 1718., 1391.);
        assert_eq!(on_a_wide_screen(before, half), Some(Seen::At(half)));
    }

    #[test]
    fn a_window_that_isnt_snapped_is_kept_where_it_restores_to() {
        let restored = at(300., 204., 1274., 967.);
        let shown = at(300., 200., 1274., 967.);
        let kept = on_a_wide_screen(WindowBounds::Windowed(restored), shown);
        assert_eq!(kept, Some(Seen::At(restored)));
    }

    #[test]
    fn minimizing_a_snapped_or_maximized_window_forgets_nothing() {
        let before = WindowBounds::Windowed(at(2535., 366., 1274., 967.));
        let away = at(-32000., -32000., 1718., 1391.);
        assert_eq!(on_a_wide_screen(before, away), None);
    }

    #[test]
    fn a_maximized_window_is_kept_as_one() {
        let before = WindowBounds::Maximized(at(300., 200., 1274., 967.));
        let full = at(0., 0., 3440., 1392.);
        assert_eq!(on_a_wide_screen(before, full), Some(Seen::Maximized));
    }
}
