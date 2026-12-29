use crate::{
    app_state::{AppState, hub},
    linux::screen::{Ends, runs_on, screen},
    setup::{Setup, Step},
    shell::{At, Shell},
    theme,
    zoom::{self, Zoom},
};
use futures_channel::oneshot;
use gpui_kit::{base::Root, *};
use meh_app_web::web;
use meh_client::{access_revoked::AccessRevoked, link::Told};
use meh_client_mock::{Mock, Pacing, Scenario};
use meh_desktop::{device_role::DeviceRole, setup::standing_here};
use meh_link::{
    api::{Index, News},
    client::Paired,
    keys::DeviceKey,
};
use meh_proto::id::DeviceId;
use meh_testing::{TestDir, blocks_until};
use serde_json::json;
use std::{
    path::PathBuf,
    prelude::v1::test,
    process::ExitStatus,
    time::{Duration, Instant},
};

const ITS_NAME: &str =
    "setup::access_tests::first_pairing_reaches_project_and_removal_never_auto_pairs";
const IS_ON_ITS_SCREEN: &str = "MEH_TEST_ON_ITS_SCREEN";
const IS_STUCK: Duration = Duration::from_secs(20);

#[test]
fn first_pairing_reaches_project_and_removal_never_auto_pairs() {
    if std::env::var_os(IS_ON_ITS_SCREEN).is_some() {
        return Zoom::default().application().run(on_the_screen);
    }
    let home = TestDir::new();
    let app_home = home.join("app");
    let mehd_home = home.join("mehd");
    std::fs::create_dir_all(&app_home).unwrap();
    std::fs::create_dir_all(&mehd_home).unwrap();
    let (_screen, display) = screen();
    let its = runs_on(&display, ITS_NAME)
        .env(IS_ON_ITS_SCREEN, "")
        .env("HOME", &*home)
        .env("MEH_APP_HOME", &app_home)
        .env("MEH_HOME", &mehd_home)
        .env_remove("WAYLAND_DISPLAY")
        .spawn();
    let mut its = Ends(its.unwrap());
    let ended = blocks_until(|| its.0.try_wait().unwrap(), Option::is_some);
    assert!(ended.as_ref().is_some_and(ExitStatus::success), "{ended:?}");
}

fn on_the_screen(cx: &mut App) {
    gpui_kit::init(cx);
    theme::load_fonts(cx).unwrap();
    web::start(cx).unwrap();
    let hub = AppState::start(cx).unwrap();
    theme::apply(hub.read(cx).theme(), cx);
    zoom::start(Zoom::default(), None, cx);
    cx.spawn(async |cx| {
        verify_flows(cx).await;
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
        cx.background_executor()
            .timer(Duration::from_millis(5))
            .await;
    }
}

async fn draws(times: usize, window: AnyWindowHandle, cx: &mut AsyncApp) {
    for _ in 0..times {
        let (tell, told) = oneshot::channel();
        window
            .update(cx, |_, window, _| {
                window.refresh();
                window.on_next_frame(|_, _| tell.send(()).unwrap());
            })
            .unwrap();
        told.await.unwrap();
    }
}

fn shell_of(window: AnyWindowHandle, cx: &mut AsyncApp) -> Entity<Shell> {
    let root = window.downcast::<Root>().unwrap();
    let view = root.read_with(cx, |root, _| root.view().clone()).unwrap();
    view.downcast().unwrap()
}

fn paired(device: u64, gateway: u64, name: &str) -> Paired {
    let mock = Mock::new(Scenario::Empty, Pacing::Instant);
    let mut paired = mock.paired().clone();
    paired.device = DeviceId::made_at(device);
    paired.gateway = DeviceId::made_at(gateway);
    paired.gateway_name = name.into();
    paired.addresses = vec!["127.0.0.1:1".into()];
    paired
}

async fn verify_flows(cx: &mut AsyncApp) {
    cx.update(|cx| Shell::open(None, cx));
    let w1 = until(cx, "first window", |cx| cx.windows().first().copied()).await;
    let s1 = shell_of(w1, cx);

    let first_paired = paired(10, 1, "atlas");
    w1.update(cx, |_, window, cx| {
        s1.update(cx, |shell, cx| {
            let mut setup = Setup::first(&hub(cx), window, cx);
            setup.step = Step::Choose;
            setup.picked = Some(crate::setup::Pick::Here);
            setup.waiting = true;
            shell.setup = Some(setup);
            shell.switch_to(first_paired.clone(), DeviceKey::generate(), None, cx);
        });
    })
    .unwrap();
    cx.update(|cx| {
        hub(cx).update(cx, |hub, cx| {
            hub.told(Told::Reached, cx);
            hub.told(
                Told::News(News::All {
                    index: Box::new(Index::default()),
                }),
                cx,
            );
        });
    });
    draws(3, w1, cx).await;

    let (at_project, is_settling) = s1.read_with(cx, |shell, _| {
        (
            matches!(
                shell.setup.as_ref().map(|setup| &setup.step),
                Some(Step::Project { .. })
            ),
            shell.settling.is_some(),
        )
    });
    assert!(at_project, "first pairing must advance to Which project?");
    assert!(is_settling, "first pairing must stay settling accounts");

    cx.update(|cx| Shell::open(None, cx));
    let w2 = until(cx, "second window", |cx| cx.windows().get(1).copied()).await;
    let s2 = shell_of(w2, cx);

    let other_paired = paired(20, 2, "other");
    w1.update(cx, |_, window, cx| {
        s1.update(cx, |shell, cx| {
            shell.done_unseen("Kept across switch", cx);
            shell.use_another_gateway(window, cx);
            shell.switch_to(other_paired.clone(), DeviceKey::generate(), None, cx);
        });
    })
    .unwrap();
    draws(3, w1, cx).await;
    draws(2, w2, cx).await;

    let (w1_keeps_setup, w1_keeps_toast) = s1.read_with(cx, |shell, _| {
        (shell.setup.is_some(), !shell.toasts.is_empty())
    });
    let (w2_cleared_setup, w2_at_nothing) = s2.read_with(cx, |shell, _| {
        (shell.setup.is_none(), shell.at == At::Nothing)
    });
    assert!(
        w1_keeps_setup,
        "initiating window keeps its setup on switch"
    );
    assert!(
        w1_keeps_toast,
        "initiating window keeps its toasts on switch"
    );
    assert!(w2_cleared_setup, "other windows clear setup on switch");
    assert!(w2_at_nothing, "other windows clear open state on switch");

    let mehd_home = PathBuf::from(std::env::var_os("MEH_HOME").unwrap());
    let config = json!({
        "device": DeviceId::made_at(1),
        "name": "atlas",
        "role": {"role": "gateway", "listen": [], "port": 7433},
    });
    std::fs::write(
        mehd_home.join("meh.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    assert_eq!(standing_here(), Some(DeviceRole::Gateway));

    cx.update(|cx| {
        hub(cx).update(cx, |hub, cx| {
            hub.told(Told::Refused("this device was removed".into()), cx);
        });
    });
    draws(3, w1, cx).await;

    w1.update(cx, |_, _, cx| {
        s1.update(cx, |shell, cx| {
            shell.meet(cx);
            shell.back_to_the_start(cx);
        });
    })
    .unwrap();
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    draws(2, w1, cx).await;

    let shut_out = cx.update(|cx| hub(cx).read(cx).shut_out());
    let (step_is_choose, is_waiting) = s1.read_with(cx, |shell, _| {
        (
            matches!(
                shell.setup.as_ref().map(|setup| &setup.step),
                Some(Step::Choose)
            ),
            shell.setup.as_ref().is_some_and(|setup| setup.waiting),
        )
    });
    assert_eq!(shut_out, Some(AccessRevoked::Removed));
    assert!(
        step_is_choose,
        "removed desktop app must stay on pairing choices"
    );
    assert!(
        !is_waiting,
        "removed desktop app must never auto-pair with a local gateway"
    );
}
