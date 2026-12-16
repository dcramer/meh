//! The desktop app. It draws, and leaves the thinking to `meh-client`.

// Or Windows opens a terminal along with it. While working on meh that's where its log is.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod composer;
#[cfg(debug_assertions)]
mod gallery;
mod handoff;
mod hub;
mod jump;
mod large;
mod look;
mod motion;
mod names;
mod over;
mod page;
mod panel;
mod pickers;
mod places;
mod preview;
mod profile;
mod settings;
mod setup;
mod shell;
mod sidebar;
mod terminal;
mod tunnel;
mod ui;
mod usage;
mod web;

use base64::prelude::*;
use gpui_kit::*;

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
        CloseWindow,
        Quit,
        Up,
        Down,
        Confirm
    ]
);

/// Agents and tools write base64 with and without padding.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    BASE64_STANDARD_NO_PAD.decode(text).ok()
}

fn bindings() -> Vec<KeyBinding> {
    // Text fields have uses of their own for some of these, so they're bound there too.
    let mut all = vec![];
    // ⌘ on a Mac, Ctrl everywhere else.
    macro_rules! bind {
        ($($key:literal => $action:expr),* $(,)?) => {$(
            let key = if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) };
            all.push(KeyBinding::new(key, $action, Some("Shell")));
            all.push(KeyBinding::new(key, $action, Some("Shell > Input")));
        )*};
    }
    bind! {
        "n" => NewThread,
        "k" => Jump,
        "," => OpenSettings,
        "\\" => ToggleSidebar,
        "[" => Back,
        "]" => Forward,
        "w" => CloseWindow,
        "q" => Quit,
        "shift-n" => NextWaiting,
    }
    all.push(KeyBinding::new("escape", Dismiss, Some("Shell")));
    for context in ["List", "List > Input"] {
        all.push(KeyBinding::new("up", Up, Some(context)));
        all.push(KeyBinding::new("down", Down, Some(context)));
        all.push(KeyBinding::new("enter", Confirm, Some(context)));
    }
    all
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
            item("Next thread that needs you", Box::new(NextWaiting)),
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
            item("Back", Box::new(Back)),
            item("Forward", Box::new(Forward)),
        ]),
    ]
}

fn start(cx: &mut App) -> anyhow::Result<()> {
    gpui_kit::init(cx);
    look::load_fonts(cx)?;
    // For working on how meh looks and moves: docs/motion.md.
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
    cx.bind_keys(bindings());
    let hub = hub::Hub::start(cx)?;
    look::apply(hub.read(cx).prefs.look, cx);
    let prefs = hub.read(cx).prefs.clone();
    motion::apply(&prefs, cx);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.set_menus(menus());
    let last = hub.clone();
    cx.on_app_quit(move |cx| {
        last.update(cx, |hub, cx| hub.save(cx));
        async {}
    })
    .detach();
    shell::Shell::open(None, cx);
    cx.activate(true);
    Ok(())
}

#[cfg(target_os = "linux")]
fn in_wsl() -> bool {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    kernel.to_lowercase().contains("microsoft")
}

fn main() {
    // SAFETY: nothing else is running yet.
    let environment = unsafe { meh_telemetry::Environment::take() };
    // The conversation is a web view inside this window, which on Linux only X11 can
    // do. Wayland desktops run it through XWayland.
    #[cfg(target_os = "linux")]
    // SAFETY: nothing else reads or changes the environment yet.
    unsafe {
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::set_var("GDK_BACKEND", "x11");
        // WebKit would draw on the PC's graphics card through WSL, whose driver fails
        // now and then. After that the page never changes on screen again.
        if in_wsl() && std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
            std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        }
    }
    // Or the web view keeps its files next to the program, and they'd stay when it's removed.
    #[cfg(windows)]
    // SAFETY: nothing else reads or changes the environment yet.
    if let Some(data) = std::env::var_os("LOCALAPPDATA") {
        let data = std::path::Path::new(&data).join("meh/web");
        unsafe { std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", data) };
    }
    // Last, because it starts a thread, and the environment mustn't change after that.
    let telemetry = meh_telemetry::start("meh-app", &environment, None);
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            if let Err(error) = start(cx) {
                tracing::error!("exception.message" = format!("{error:#}"), "couldn't start");
                cx.quit();
            }
        });
    drop(telemetry);
}
