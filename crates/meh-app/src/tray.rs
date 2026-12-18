use crate::{
    hub::{Hub, hub},
    leaving,
    shell::come_back,
};
use gpui_kit::*;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

#[cfg_attr(target_os = "linux", path = "tray/linux.rs")]
#[cfg_attr(windows, path = "tray/windows.rs")]
mod icon;

use icon::Icon;

const OPEN: &str = "Open meh";
const QUIT: &str = "Quit meh";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picked {
    Open,
    Quit,
}

pub struct Tray {
    icon: Option<Icon>,
    picks: UnboundedSender<Picked>,
    showing: Option<Task<()>>,
}

impl Global for Tray {}

pub fn start(hub: &Entity<Hub>, cx: &mut App) {
    let (picks, mut picked) = unbounded_channel();
    cx.set_global(Tray {
        icon: None,
        picks,
        showing: None,
    });
    cx.spawn(async move |cx| {
        while let Some(picked) = picked.recv().await {
            cx.update(|cx| match picked {
                Picked::Open => come_back(None, cx),
                Picked::Quit => leaving::quit(cx),
            });
        }
    })
    .detach();
    cx.set_quit_mode(QuitMode::Explicit);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            last_window_closed(cx);
        }
    })
    .detach();
    cx.observe(hub, |_, cx| follow_setting(cx)).detach();
    follow_setting(cx);
}

pub fn is_there(cx: &App) -> bool {
    let tray = cx.try_global::<Tray>();
    tray.is_some_and(|tray| tray.icon.as_ref().is_some_and(Icon::is_there))
}

fn follow_setting(cx: &mut App) {
    let wanted = !hub(cx).read(cx).prefs.quits_with_window;
    let tray = cx.global::<Tray>();
    if wanted == tray.showing.is_some() {
        return;
    }
    if !wanted {
        let tray = cx.global_mut::<Tray>();
        (tray.icon, tray.showing) = (None, None);
        return;
    }
    let icon = Icon::show(tray.picks.clone(), cx);
    let showing = cx.spawn(async move |cx| {
        let icon = icon.await;
        cx.update(|cx| match icon {
            Ok(icon) => {
                cx.global_mut::<Tray>().icon = Some(icon);
                cx.refresh_windows();
            }
            Err(error) => {
                tracing::info!("exception.message" = %error, "there's no tray to be in");
            }
        });
    });
    cx.global_mut::<Tray>().showing = Some(showing);
}

fn last_window_closed(cx: &mut App) {
    if !is_there(cx) {
        return cx.quit();
    }
    tracing::info!("closed to the tray");
    let hub = hub(cx);
    if hub.read(cx).prefs.knows_tray {
        return;
    }
    hub.update(cx, |hub, cx| {
        hub.remember(cx, |prefs| prefs.knows_tray = true);
    });
    cx.show_system_notification(SystemNotification {
        tag: "tray".into(),
        title: "meh is still running".into(),
        body: "It's in the tray. Quit it there if you meant it.".into(),
        actions: vec![],
    });
}
