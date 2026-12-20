use super::Role;
use gpui_kit::*;
use meh_desktop::prefs;

const USUAL: Size<Pixels> = size(px(1180.), px(780.));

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
    let bounds = last_shown(kept).unwrap_or_else(usual);
    match kept.maximized {
        true => WindowBounds::Maximized(bounds),
        false => WindowBounds::Windowed(bounds),
    }
}

fn last_shown(kept: &prefs::Window) -> Option<Bounds<Pixels>> {
    let [x, y, width, height] = kept.bounds?.map(px);
    Some(Bounds::new(point(x, y), size(width, height)))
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
    let is_on_screen =
        restored == shown || screen().is_some_and(|screen| screen.contains(&shown.center()));
    is_on_screen.then_some(Seen::At(shown))
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq)]
struct Correction {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(any(windows, test))]
impl Correction {
    fn between(opened: Bounds<Pixels>, wanted: Bounds<Pixels>, scale: f32) -> Self {
        let pixels = |from: Pixels, to: Pixels| (f32::from(to - from) * scale).round() as i32;
        Self {
            left: pixels(opened.left(), wanted.left()),
            top: pixels(opened.top(), wanted.top()),
            right: pixels(opened.right(), wanted.right()),
            bottom: pixels(opened.bottom(), wanted.bottom()),
        }
    }
}

#[cfg(windows)]
pub fn correct(kept: &prefs::Window, window: &Window, cx: &App) -> anyhow::Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::HWND,
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                GetWindowPlacement, SetWindowPlacement, USER_DEFAULT_SCREEN_DPI, WINDOWPLACEMENT,
            },
        },
    };

    let Some(wanted) = last_shown(kept) else {
        return Ok(());
    };
    let screen = window.display(cx).map(|display| display.bounds());
    if !screen.is_some_and(|screen| screen.contains(&wanted.center())) {
        return Ok(());
    }
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window)?.as_raw() else {
        return Ok(());
    };
    let handle = HWND(handle.hwnd.get() as *mut _);
    let scale = unsafe { GetDpiForWindow(handle) } as f32 / USER_DEFAULT_SCREEN_DPI as f32;
    let by = Correction::between(window.bounds(), wanted, scale);
    cx.spawn(async move |_| {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe { GetWindowPlacement(handle, &mut placement)? };
        let normal = &mut placement.rcNormalPosition;
        normal.left += by.left;
        normal.top += by.top;
        normal.right += by.right;
        normal.bottom += by.bottom;
        unsafe { SetWindowPlacement(handle, &placement)? };
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
    Ok(())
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
    fn a_window_moved_to_the_other_half_is_kept_there() {
        let right = WindowBounds::Windowed(at(1721., 4., 1718., 1391.));
        let left = at(1., 0., 1718., 1391.);
        assert_eq!(on_a_wide_screen(right, left), Some(Seen::At(left)));
    }

    #[test]
    fn a_window_that_isnt_snapped_is_kept_where_its_shown() {
        let restored = at(300., 204., 1274., 967.);
        let shown = at(300., 200., 1274., 967.);
        let kept = on_a_wide_screen(WindowBounds::Windowed(restored), shown);
        assert_eq!(kept, Some(Seen::At(shown)));
    }

    #[test]
    fn a_window_that_opened_too_high_is_moved_to_where_it_was() {
        let wanted = at(1721., 0., 1718., 1391.);
        let opened = at(1721., -4., 1718., 1391.);
        let down = |by| Correction {
            left: 0,
            top: by,
            right: 0,
            bottom: by,
        };
        assert_eq!(Correction::between(opened, wanted, 1.), down(4));
        assert_eq!(Correction::between(opened, wanted, 1.5), down(6));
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
