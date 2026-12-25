use crate::{
    hub::{Hub, MockLaunch, hub},
    linux::screen::{Ends, runs_on, screen},
    look, names,
    shell::{At, Shell},
    web,
    zoom::{self, Zoom},
};
use futures_channel::oneshot;
use gpui_kit::{base::Root, *};
use meh_client::mock::{Pacing, Scenario, pages};
use meh_link::api::views::{Looked, Saw};
use meh_testing::{Folder, blocks_until};
use serde_json::{Value, json};
use std::{
    prelude::v1::test,
    process::ExitStatus,
    time::{Duration, Instant},
};

const ITS_NAME: &str = "panel::parts::every_part_is_drawn_usual_long_empty_and_failed";
const IS_ON_ITS_SCREEN: &str = "MEH_TEST_ON_ITS_SCREEN";
const EVERY_PART: &str = "own:every-part";
const LEAST_ROOM: Pixels = px(90.);
const IS_STUCK: Duration = Duration::from_secs(20);

#[test]
fn every_part_is_drawn_usual_long_empty_and_failed() {
    if std::env::var_os(IS_ON_ITS_SCREEN).is_some() {
        return Zoom::default().application().run(on_the_screen);
    }
    let home = Folder::new();
    let (_screen, display) = screen();
    let its = runs_on(&display, ITS_NAME)
        .env(IS_ON_ITS_SCREEN, "")
        .env("HOME", &*home)
        .env_remove("WAYLAND_DISPLAY")
        .spawn();
    let mut its = Ends(its.unwrap());
    let ended = blocks_until(|| its.0.try_wait().unwrap(), Option::is_some);
    assert!(ended.as_ref().is_some_and(ExitStatus::success), "{ended:?}");
}

fn on_the_screen(cx: &mut App) {
    gpui_kit::init(cx);
    look::load_fonts(cx).unwrap();
    web::start(cx).unwrap();
    let launch = MockLaunch {
        scenario: Scenario::Parts,
        pacing: Pacing::Instant,
        theme: None,
        size: Some([900., 600.]),
    };
    let hub = Hub::start_mock(launch, cx).unwrap();
    look::apply(hub.read(cx).theme(), cx);
    zoom::start(Zoom::default(), None, cx);
    cx.spawn(async |cx| {
        opens_each(cx).await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}

async fn until<T>(cx: &mut AsyncApp, what: &str, mut look: impl FnMut(&mut App) -> Option<T>) -> T {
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

async fn draws(times: usize, window: AnyWindowHandle, cx: &mut AsyncApp) {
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

async fn opens_each(cx: &mut AsyncApp) {
    let first = |cx: &mut App| hub(cx).read(cx).index.threads.keys().next().copied();
    let thread = until(cx, "a thread", first).await;
    cx.update(|cx| Shell::open(Some(At::Thread(thread)), cx));
    let window = until(cx, "the window", |cx| cx.windows().first().copied()).await;
    let shell = window.downcast::<Root>().unwrap();
    let shell = shell.read_with(cx, |root, _| root.view().clone()).unwrap();
    let shell: Entity<Shell> = shell.downcast().unwrap();
    for page in pages() {
        let looked = json!({"view": page.view, "as_of": "", "from": ""});
        let looked: Looked = serde_json::from_value(looked).unwrap();
        let Saw::View(its) = looked.is else {
            panic!("{} failed", page.name);
        };
        for at in [Value::Null, json!({"part": page.name})] {
            names::ROOM.with_borrow_mut(Vec::clear);
            let is_the_list = at.is_null();
            let opens = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| shell.open_tool(EVERY_PART, at, window, cx));
            });
            opens.unwrap();
            let is_there = |cx: &mut App| {
                let view = shell.read(cx).side.view();
                let is_its = view == Some(&*its);
                (view.is_some() && is_its != is_the_list).then_some(())
            };
            until(cx, &page.name, is_there).await;
            draws(if is_the_list { 2 } else { 1 }, window, cx).await;
        }
        for words in &page.has_room {
            let drawn = names::ROOM.with_borrow(Clone::clone).into_iter();
            let its = drawn.filter(|(name, _)| name == words).map(|(_, at)| at);
            let its: Vec<_> = its.collect();
            let is_seen = |[whole, seen]: &[Bounds<Pixels>; 2]| {
                let is_inside = whole.left() >= seen.left() && whole.right() <= seen.right();
                is_inside && whole.size.width >= LEAST_ROOM
            };
            let has_room = !its.is_empty() && its.iter().all(is_seen);
            assert!(has_room, "“{words}” on {}: {its:?}", page.name);
        }
        let drawn = names::ROOM.with_borrow(Clone::clone).into_iter();
        let beside = drawn.filter(|(name, _)| page.in_one_line.iter().any(|its| name == its));
        let beside: Vec<_> = beside.map(|(_, [whole, _])| whole.top()).collect();
        assert!(beside.len() >= page.in_one_line.len(), "{beside:?}");
        assert!(beside.windows(2).all(|two| two[0] == two[1]), "{beside:?}");
    }
}
