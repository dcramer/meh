use super::screen::{Ends, runs_on, screen};
use crate::{
    app_state::{AppState, MockLaunch, hub},
    keys,
    shell::{At, Shell},
    theme,
    zoom::{self, Zoom},
};
use futures_channel::oneshot;
use gpui_kit::{base::Root, *};
use gtk::prelude::GtkSettingsExt as _;
use meh_app_web::web;
use meh_client_mock::{Pacing, Scenario};
use meh_testing::{TestDir, blocks_until};
use std::{
    process::ExitStatus,
    time::{Duration, Instant},
};

const IS_ON_ITS_SCREEN: &str = "MEH_TEST_ON_ITS_SCREEN";
const IS_STUCK: Duration = Duration::from_secs(20);

unsafe extern "C" {
    #[link_name = "_exit"]
    safe fn exit_without_handlers(status: std::ffi::c_int) -> !;
}

pub fn runs_in_a_window(
    name: &str,
    scenario: Scenario,
    test: impl AsyncFnOnce(Entity<Shell>, AnyWindowHandle, &mut AsyncApp) + 'static,
) {
    if std::env::var_os(IS_ON_ITS_SCREEN).is_some() {
        return Zoom::default().application().run(move |cx| {
            starts(scenario, cx);
            cx.spawn(async move |cx| {
                let (shell, window) = opens(cx).await;
                test(shell, window, cx).await;
                exit_without_handlers(0);
            })
            .detach();
        });
    }
    let home = TestDir::new();
    let (_screen, display) = screen();
    let its = runs_on(&display, name)
        .env(IS_ON_ITS_SCREEN, "")
        .env("HOME", &*home)
        .env_remove("WAYLAND_DISPLAY")
        .spawn();
    let mut its = Ends(its.unwrap());
    let ended = blocks_until(|| its.0.try_wait().unwrap(), Option::is_some);
    assert!(ended.as_ref().is_some_and(ExitStatus::success), "{ended:?}");
}

fn starts(scenario: Scenario, cx: &mut App) {
    gpui_kit::init(cx);
    theme::load_fonts(cx).unwrap();
    web::start(cx).unwrap();
    cx.bind_keys(keys::bindings());
    let launch = MockLaunch {
        scenario,
        pacing: Pacing::Instant,
        theme: None,
        size: Some([900., 600.]),
    };
    let hub = AppState::start_mock(launch, cx).unwrap();
    theme::apply(hub.read(cx).theme(), cx);
    zoom::start(Zoom::default(), None, cx);
}

async fn opens(cx: &mut AsyncApp) -> (Entity<Shell>, AnyWindowHandle) {
    let first = |cx: &mut App| {
        let threads = &hub(cx).read(cx).index.threads;
        let mut open = threads.iter().filter(|(_, its)| !its.summary.has_expired());
        open.next().map(|(thread, _)| *thread)
    };
    let thread = until(cx, "a thread", first).await;
    cx.update(|cx| Shell::open(Some(At::Thread(thread)), cx));
    let window = until(cx, "the window", |cx| cx.windows().first().copied()).await;
    let root = window.downcast::<Root>().unwrap();
    let shell = root.read_with(cx, |root, _| root.view().clone()).unwrap();
    (shell.downcast().unwrap(), window)
}

pub fn stops_motion(cx: &mut App) {
    cx.set_reduce_motion(true);
    let system = gtk::Settings::default().unwrap();
    system.set_gtk_enable_animations(false);
}

pub async fn until<T>(
    cx: &mut AsyncApp,
    what: &str,
    mut look: impl FnMut(&mut App) -> Option<T>,
) -> T {
    let began = Instant::now();
    loop {
        if let Some(found) = cx.update(&mut look) {
            return found;
        }
        assert!(began.elapsed() < IS_STUCK, "{what} never came");
        let next = Duration::from_millis(5);
        cx.background_executor().timer(next).await;
    }
}

pub async fn draws(times: usize, window: AnyWindowHandle, cx: &mut AsyncApp) {
    for _ in 0..times {
        let (tell, told) = oneshot::channel();
        let asks = window.update(cx, |_, window, _| {
            window.refresh();
            window.on_next_frame(|_, _| tell.send(()).unwrap());
        });
        asks.unwrap();
        told.await.unwrap();
    }
}
