use super::*;
use crate::shell::{
    Role,
    bounds::{Opening, keep, restore, watch},
};
use gpui_kit::*;
use meh_desktop::prefs;
use rand::{RngExt as _, SeedableRng as _, rngs::StdRng};
use std::{cell::RefCell, prelude::v1::test, rc::Rc, time::Duration};
use windows::Win32::{
    Foundation::{GENERIC_ALL, HANDLE},
    System::{
        StationsAndDesktops::{
            CreateDesktopW, DESKTOP_CONTROL_FLAGS, GetThreadDesktop, GetUserObjectInformationW,
            SetThreadDesktop, UOI_NAME,
        },
        Threading::GetCurrentThreadId,
    },
    UI::WindowsAndMessaging::{SW_MINIMIZE, SW_RESTORE},
};
use windows::core::{HSTRING, PCWSTR};

const ROUNDS: u64 = 150;
const SETTLING: Duration = Duration::from_millis(60);
const INVISIBLE_BORDER: i32 = 7;

type Kept = Rc<RefCell<prefs::Window>>;

struct Blank {
    kept: Kept,
    _watching: Subscription,
}

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn hide_from_the_user() {
    let name = format!("meh-test-{}", std::process::id());
    let mut own = [0_u16; 64];
    unsafe {
        let how = DESKTOP_CONTROL_FLAGS(0);
        let named = HSTRING::from(&name);
        let desktop = CreateDesktopW(&named, PCWSTR::null(), None, how, GENERIC_ALL.0, None);
        SetThreadDesktop(desktop.unwrap()).unwrap();
        let here = HANDLE(GetThreadDesktop(GetCurrentThreadId()).unwrap().0);
        let into = Some(own.as_mut_ptr().cast());
        GetUserObjectInformationW(here, UOI_NAME, into, size_of_val(&own) as u32, None).unwrap();
    }
    let own = String::from_utf16_lossy(&own);
    assert_eq!(own.trim_end_matches('\0'), name);
}

struct Opened {
    window: AnyWindowHandle,
    native: HWND,
}

impl Opened {
    async fn new(kept: &Kept, cx: &mut AsyncApp) -> Self {
        let text = serde_json::to_string(&*kept.borrow()).unwrap();
        let from: prefs::Window = serde_json::from_str(&text).unwrap();
        let kept = kept.clone();
        let opening = cx.update(|cx| {
            let opening = Opening::new(Role::Main, &from, cx);
            let titlebar = TitlebarOptions {
                appears_transparent: true,
                ..Default::default()
            };
            let options = WindowOptions {
                window_bounds: Some(opening.bounds),
                display_id: opening.display,
                titlebar: Some(titlebar),
                window_min_size: Some(size(px(560.), px(420.))),
                ..Default::default()
            };
            open_window(options, cx, move |window, cx| {
                restore(&from, window, cx);
                cx.new(|cx| Blank {
                    kept,
                    _watching: watch(window, cx, |blank: &mut Blank, window, _| {
                        keep(&mut blank.kept.borrow_mut(), window);
                    }),
                })
            })
        });
        let (window, _) = opening.await.unwrap();
        settle(cx).await;
        let native = window.update(cx, |_, window, _| handle(window).unwrap());
        Self {
            window,
            native: native.unwrap(),
        }
    }

    async fn close(self, cx: &mut AsyncApp) {
        let _ = self
            .window
            .update(cx, |_, window, _| window.remove_window());
        settle(cx).await;
    }
}

async fn settle(cx: &mut AsyncApp) {
    cx.background_executor().timer(SETTLING).await;
}

fn do_something(window: HWND, random: &mut StdRng) -> String {
    let screen = placement(window).unwrap().screen.usable;
    let (wide, high) = (screen.right - screen.left, screen.bottom - screen.top);
    let is_maximized = unsafe { IsZoomed(window) }.as_bool();
    match random.random_range(0..6) {
        0 | 1 if !is_maximized => {
            let left = screen.left + random.random_range(-300..wide - 200);
            let top = screen.top + random.random_range(0..high - 100);
            let to = Area {
                left,
                top,
                right: left + random.random_range(600..wide),
                bottom: top + random.random_range(450..high),
            };
            if unsafe { IsWindowArranged(window) }.as_bool() {
                let _ = unsafe { ShowWindow(window, SW_RESTORE) };
            }
            move_to(window, to).unwrap();
            format!("moved to {to:?}")
        }
        2 | 3 if !is_maximized => {
            let parts = random.random_range(2..4);
            let part = random.random_range(0..parts);
            let to = Area {
                left: screen.left + wide * part / parts - INVISIBLE_BORDER,
                top: screen.top,
                right: screen.left + wide * (part + 1) / parts + INVISIBLE_BORDER,
                bottom: screen.bottom + INVISIBLE_BORDER,
            };
            snap_to(window, to).unwrap();
            format!("snapped to {to:?}")
        }
        4 => {
            let _ = unsafe { ShowWindow(window, SW_MAXIMIZE) };
            "maximized".into()
        }
        _ => {
            let _ = unsafe { ShowWindow(window, SW_RESTORE) };
            "restored".into()
        }
    }
}

fn is_the_same(closed: Placement, opened: Placement) -> bool {
    let (normal, usable) = (closed.normal, closed.screen.usable);
    let hangs_over = normal.left < usable.left
        || normal.right > usable.right
        || normal.top < usable.top
        || normal.bottom > usable.bottom;
    let windows_pulls_it_in = matches!(closed.shown, Shown::Snapped(_)) && hangs_over;
    opened.shown == closed.shown
        && opened.screen == closed.screen
        && (opened.normal == closed.normal || windows_pulls_it_in)
}

async fn go_round(seed: u64, kept: &Kept, cx: &mut AsyncApp) -> Result<Placement, String> {
    let random = &mut StdRng::seed_from_u64(seed);
    let window = Opened::new(kept, cx).await;
    let mut did = Vec::new();
    for _ in 0..random.random_range(1..5) {
        did.push(do_something(window.native, random));
        settle(cx).await;
    }
    let closed = placement(window.native).unwrap();
    if random.random_bool(0.3) {
        did.push("minimized".into());
        let _ = unsafe { ShowWindow(window.native, SW_MINIMIZE) };
        settle(cx).await;
    }
    window.close(cx).await;
    let was_kept = kept.borrow().placement;

    let window = Opened::new(kept, cx).await;
    let opened = placement(window.native).unwrap();
    window.close(cx).await;
    if is_the_same(closed, opened) {
        return Ok(closed);
    }
    Err(format!(
        "seed {seed}: {did:?}\n  closed {closed:?}\n  kept {was_kept:?}\n  opened {opened:?}"
    ))
}

#[test]
#[ignore = "needs Windows: scripts/windows.sh --test"]
fn a_window_opens_exactly_where_it_was_closed() {
    hide_from_the_user();
    let done = Rc::new(RefCell::new(Vec::new()));
    let doing = done.clone();
    gpui_kit::platform::application().run(move |cx| {
        cx.set_quit_mode(QuitMode::Explicit);
        cx.spawn(async move |cx| {
            let keeps_the_next_from_waiting = Opened::new(&Kept::default(), cx).await;
            let kept = Kept::default();
            for seed in 0..ROUNDS {
                let round = go_round(seed, &kept, cx).await;
                doing.borrow_mut().push(round);
            }
            keeps_the_next_from_waiting.close(cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let done = done.take();
    assert_eq!(done.len() as u64, ROUNDS, "it didn't get to the end");
    let closed_as = |wanted: fn(&Shown) -> bool| {
        let all = done.iter().flatten();
        all.filter(|closed| wanted(&closed.shown)).count()
    };
    println!(
        "{} normal, {} snapped, {} maximized",
        closed_as(|shown| matches!(shown, Shown::Normal)),
        closed_as(|shown| matches!(shown, Shown::Snapped(_))),
        closed_as(|shown| matches!(shown, Shown::Maximized)),
    );
    let wrong: Vec<_> = done.into_iter().filter_map(Result::err).collect();
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}
