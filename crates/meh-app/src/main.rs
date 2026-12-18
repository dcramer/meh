#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod archive;
mod archiving;
mod asking;
mod chips;
mod composer;
mod edge;
mod engraving;
mod escape;
mod face;
mod fence;
#[cfg(debug_assertions)]
mod gallery;
mod groups;
mod hub;
mod jump;
mod keys;
mod large;
mod leaving;
mod logos;
mod look;
mod motion;
mod names;
mod notifications;
mod opening;
mod over;
mod page;
mod panel;
mod peek;
mod pickers;
mod places;
mod preview;
mod relief;
mod rows;
mod settings;
mod setup;
mod shell;
mod sidebar;
mod speech;
mod terminal;
mod tips;
mod toasts;
#[cfg(not(target_os = "macos"))]
mod tray;
mod tunnel;
mod ui;
mod unsent;
mod updates;
mod web;
mod zoom;

use base64::prelude::*;
use gpui_kit::*;
use meh_desktop::{claim::Openings, prefs::Folder};

actions!(
    meh,
    [
        NewThread,
        Jump,
        OpenSettings,
        ToggleSidebar,
        Back,
        Forward,
        Dismiss,
        NextWaiting,
        NextThread,
        PreviousThread,
        ToggleTerminal,
        ShowKeys,
        ZoomIn,
        ZoomOut,
        ActualSize,
        CloseWindow,
        Quit,
        Up,
        Down,
        GoIn,
        GoOut,
        Confirm,
        Talk
    ]
);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = meh, no_json)]
pub struct Pick(pub char);

pub fn decode(text: &str) -> Option<Vec<u8>> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    BASE64_STANDARD_NO_PAD.decode(text).ok()
}

fn menus() -> Vec<Menu> {
    let item = |name: &'static str, action: Box<dyn Action>| MenuItem::Action {
        name: name.into(),
        action,
        os_action: None,
        checked: false,
        disabled: false,
    };
    let edit = |name: &'static str, action: Box<dyn Action>, os| MenuItem::Action {
        name: name.into(),
        action,
        os_action: Some(os),
        checked: false,
        disabled: false,
    };
    use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    vec![
        Menu::new("meh").items([
            item("Settings…", Box::new(OpenSettings)),
            MenuItem::Separator,
            item("Quit meh", Box::new(Quit)),
        ]),
        Menu::new("Thread").items([
            item("New thread", Box::new(NewThread)),
            item("Jump to anything", Box::new(Jump)),
            item(
                "Next thread that needs you, or is unread",
                Box::new(NextWaiting),
            ),
            item("Next thread", Box::new(NextThread)),
            item("Previous thread", Box::new(PreviousThread)),
            MenuItem::Separator,
            item("Close window", Box::new(CloseWindow)),
        ]),
        Menu::new("Edit").items([
            edit("Undo", Box::new(Undo), OsAction::Undo),
            edit("Redo", Box::new(Redo), OsAction::Redo),
            MenuItem::Separator,
            edit("Cut", Box::new(Cut), OsAction::Cut),
            edit("Copy", Box::new(Copy), OsAction::Copy),
            edit("Paste", Box::new(Paste), OsAction::Paste),
            edit("Select all", Box::new(SelectAll), OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            item("Show or hide the sidebar", Box::new(ToggleSidebar)),
            item("Show or hide the terminal", Box::new(ToggleTerminal)),
            MenuItem::Separator,
            item("Zoom in", Box::new(ZoomIn)),
            item("Zoom out", Box::new(ZoomOut)),
            item("Actual size", Box::new(ActualSize)),
            MenuItem::Separator,
            item("Back", Box::new(Back)),
            item("Forward", Box::new(Forward)),
            MenuItem::Separator,
            item("Keyboard shortcuts", Box::new(ShowKeys)),
        ]),
    ]
}

fn start(
    openings: Option<Openings>,
    zoom: zoom::Zoom,
    launching: opening::Launching,
    cx: &mut App,
) -> anyhow::Result<()> {
    gpui_kit::init(cx);
    look::load_fonts(cx)?;
    #[cfg(debug_assertions)]
    {
        let asked = |flag: &str| std::env::args().any(|argument| argument == flag);
        if asked("--slow") {
            cx.set_global(motion::Pace(motion::SLOWER));
        }
        if asked("--gallery") {
            gallery::open(cx);
            cx.activate(true);
            return Ok(());
        }
    }
    web::start(cx)?;
    cx.bind_keys(keys::bindings());
    let hub = hub::Hub::start(cx)?;
    look::apply(hub.read(cx).prefs.look, cx);
    let prefs = hub.read(cx).prefs.clone();
    zoom::start(zoom, prefs.zoom, cx);
    cx.set_reduce_motion(prefs.system_less_motion);
    cx.on_action(|_: &Quit, cx| leaving::quit(cx));
    cx.set_menus(menus());
    cx.on_system_notification_response(|response, cx| {
        shell::come_back(
            notifications::Tag::read(&response.tag).map(notifications::Tag::opens),
            cx,
        );
    });
    follow_openings(openings, cx);
    #[cfg(not(target_os = "macos"))]
    tray::start(&hub, cx);
    let last = hub.clone();
    cx.on_app_quit(move |cx| {
        last.update(cx, |hub, cx| {
            hub.save(cx);
            hub.finish_keeping();
            hub.update_while_quitting();
        });
        async {}
    })
    .detach();
    cx.set_global(shell::Launch(Some(launching)));
    shell::Shell::open(None, cx);
    cx.activate(true);
    Ok(())
}

fn follow_openings(openings: Option<Openings>, cx: &mut App) {
    let Some(mut openings) = openings else {
        return;
    };
    cx.spawn(async move |cx| {
        while let Some(opening) = openings.next().await {
            cx.update(|cx| shell::come_back(None, cx));
            opening.answer();
        }
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn only_one() -> Option<Option<Openings>> {
    Some(None)
}

#[cfg(not(target_os = "macos"))]
fn only_one() -> Option<Option<Openings>> {
    use meh_desktop::claim::{Claim, claim};
    #[cfg(debug_assertions)]
    if std::env::args().any(|argument| argument == "--gallery") {
        return Some(None);
    }
    #[cfg(windows)]
    let_another_come_to_the_front();
    match claim(&Folder::usual()) {
        Ok(Claim::First(openings)) => Some(Some(openings)),
        Ok(Claim::AlreadyOpen) => None,
        Err(error) => {
            tracing::warn!("exception.message" = %error, "couldn't tell if meh is open already");
            Some(None)
        }
    }
}

#[cfg(windows)]
fn let_another_come_to_the_front() {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

#[cfg(target_os = "linux")]
fn in_wsl() -> bool {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    kernel.to_lowercase().contains("microsoft")
}

fn main() {
    if let Some(answered) = meh_desktop::ssh::answer_ssh() {
        std::process::exit(i32::from(!answered));
    }
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("meh {}", meh_link::release::VERSION);
        return;
    }
    #[cfg(target_os = "linux")]
    unsafe {
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::set_var("GDK_BACKEND", "x11");
        if in_wsl() && std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
            std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        }
    }
    #[cfg(windows)]
    fence::folder::tidy();
    #[cfg(windows)]
    if let Some(home) = std::env::home_dir() {
        let _ = std::env::set_current_dir(home);
    }
    let telemetry = meh_telemetry::start("meh-app");
    let Some(openings) = only_one() else {
        eprintln!("meh is open already. Quit it first to run this one.");
        return;
    };
    if let Ok(prefs) = Folder::usual().load() {
        prefs.diagnostics.apply(prefs.install);
    }
    let launching = opening::Launching::start();
    let zoom = zoom::Zoom::default();
    let app = zoom.application().with_assets(logos::Assets);
    app.on_reopen(|cx| shell::come_back(None, cx));
    app.run(|cx| {
        if let Err(error) = start(openings, zoom, launching, cx) {
            let _kind = meh_telemetry::kind_of(error.root_cause());
            tracing::error!("exception.message" = format!("{error:#}"), "couldn't start");
            cx.quit();
        }
    });
    drop(telemetry);
}
