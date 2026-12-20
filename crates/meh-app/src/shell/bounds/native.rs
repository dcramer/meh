use anyhow::Context as _;
use gpui_kit::{App, Window};
use meh_desktop::placement::{Area, Placement, Screen, Shown};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromWindow,
    },
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{
            DefWindowProcW, GetWindowPlacement, GetWindowRect, HTTOP, IsIconic, IsZoomed,
            SW_MAXIMIZE, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow, WINDOWPLACEMENT,
            WM_NCLBUTTONDBLCLK,
        },
    },
};
use windows::core::BOOL;

#[cfg(test)]
mod hidden;

windows::core::link!("user32.dll" "system" fn IsWindowArranged(window: HWND) -> BOOL);

pub fn read(window: &Window) -> Option<Placement> {
    let placed = handle(window).and_then(|handle| {
        let is_away = window.is_fullscreen() || unsafe { IsIconic(handle) }.as_bool();
        (!is_away).then(|| placement(handle)).transpose()
    });
    placed.unwrap_or_else(|error| {
        meh_telemetry::report!(error, "couldn't tell where the window is");
        None
    })
}

pub fn restore(kept: Placement, window: &Window, cx: &App) {
    let handle = handle(window);
    cx.spawn(async move |_| {
        if let Err(error) = handle.and_then(|handle| place(kept, handle)) {
            meh_telemetry::report!(error, "couldn't open the window where it was");
        }
    })
    .detach();
}

fn handle(window: &Window) -> anyhow::Result<HWND> {
    match HasWindowHandle::window_handle(window)?.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut _)),
        other => anyhow::bail!("{other:?} is no window of Windows"),
    }
}

fn placement(window: HWND) -> anyhow::Result<Placement> {
    let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
    let shown = match () {
        () if unsafe { IsZoomed(window) }.as_bool() => Shown::Maximized,
        () if unsafe { IsWindowArranged(window) }.as_bool() => Shown::Snapped(shown_at(window)?),
        () => Shown::Normal,
    };
    Ok(Placement {
        normal: match shown {
            Shown::Normal => shown_at(window)?,
            Shown::Snapped(_) | Shown::Maximized => restores_to(window, monitor)?,
        },
        shown,
        screen: screen(monitor)?,
    })
}

fn place(kept: Placement, window: HWND) -> anyhow::Result<()> {
    let kept = kept.on(&screens()?).context("there's no screen")?;
    move_to(window, kept.normal)?;
    match kept.shown {
        Shown::Normal => Ok(()),
        Shown::Snapped(area) => snap_to(window, area),
        Shown::Maximized => {
            let _ = unsafe { ShowWindow(window, SW_MAXIMIZE) };
            Ok(())
        }
    }
}

fn snap_to(window: HWND, area: Area) -> anyhow::Result<()> {
    if !unsafe { IsWindowArranged(window) }.as_bool() {
        let on_top_edge = WPARAM(HTTOP as usize);
        unsafe { DefWindowProcW(window, WM_NCLBUTTONDBLCLK, on_top_edge, LPARAM(0)) };
    }
    move_to(window, area)
}

fn move_to(window: HWND, to: Area) -> anyhow::Result<()> {
    let go = || {
        let (width, height) = (to.right - to.left, to.bottom - to.top);
        let how = SWP_NOZORDER | SWP_NOACTIVATE;
        unsafe { SetWindowPos(window, None, to.left, to.top, width, height, how) }
    };
    go()?;
    let was_scaled_on_the_way = shown_at(window)? != to;
    if was_scaled_on_the_way {
        go()?;
    }
    Ok(())
}

fn shown_at(window: HWND) -> anyhow::Result<Area> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(window, &mut rect)? };
    Ok(area(rect))
}

fn restores_to(window: HWND, monitor: HMONITOR) -> anyhow::Result<Area> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe { GetWindowPlacement(window, &mut placement)? };
    let MONITORINFO {
        rcMonitor, rcWork, ..
    } = info(monitor)?;
    let (right, down) = (rcWork.left - rcMonitor.left, rcWork.top - rcMonitor.top);
    let from_usable = area(placement.rcNormalPosition);
    Ok(Area {
        left: from_usable.left + right,
        top: from_usable.top + down,
        right: from_usable.right + right,
        bottom: from_usable.bottom + down,
    })
}

fn screens() -> anyhow::Result<Vec<Screen>> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> BOOL {
        let all = unsafe { &mut *(all.0 as *mut Vec<HMONITOR>) };
        all.push(monitor);
        true.into()
    }
    let mut all: Vec<HMONITOR> = Vec::new();
    let into = LPARAM(&raw mut all as isize);
    unsafe { EnumDisplayMonitors(None, None, Some(add), into) }.ok()?;
    all.into_iter().map(screen).collect()
}

fn screen(monitor: HMONITOR) -> anyhow::Result<Screen> {
    let (mut dpi, mut dpi_down) = (0, 0);
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_down)? };
    Ok(Screen {
        usable: area(info(monitor)?.rcWork),
        dpi,
    })
}

fn info(monitor: HMONITOR) -> anyhow::Result<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.ok()?;
    Ok(info)
}

fn area(rect: RECT) -> Area {
    Area {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}
