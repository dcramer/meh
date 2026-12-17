#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod about;
mod add_device;
mod bring;
mod chips;
mod clones;
mod composer;
mod connectors;
mod devices;
mod engraving;
mod face;
mod first_run;
#[cfg(debug_assertions)]
mod gallery;
mod general;
mod groups;
mod handoff;
mod hub;
mod jump;
mod large;
mod licenses;
mod logos;
mod look;
mod motion;
mod names;
mod over;
mod page;
mod panel;
mod peek;
mod pickers;
mod places;
mod preview;
mod profile;
mod profiles;
mod projects;
mod reach;
mod relief;
mod rows;
mod settings;
mod setup;
mod shell;
mod sidebar;
mod terminal;
mod tunnel;
mod ui;
mod updates;
mod usage;
mod web;
mod welcome;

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

pub fn decode(text: &str) -> Option<Vec<u8>> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    BASE64_STANDARD_NO_PAD.decode(text).ok()
}

fn bindings() -> Vec<KeyBinding> {
    let mut all = vec![];
    macro_rules! bind {
        ($($key:literal => $action:expr),* $(,)?) => {$(
            let key = if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) };
            all.push(KeyBinding::new(key, $action, Some("Shell")));
            all.push(KeyBinding::new(key, $action, Some("Shell > Input")));
            if !cfg!(target_os = "macos") {
                all.push(KeyBinding::new(key, NoAction, Some("Terminal")));
            }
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
    for key in ["escape", "tab", "shift-tab", "ctrl-c"] {
        all.push(KeyBinding::new(key, NoAction, Some("Terminal")));
    }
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
    cx.set_reduce_motion(prefs.system_less_motion);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.set_menus(menus());
    let last = hub.clone();
    cx.on_app_quit(move |cx| {
        last.update(cx, |hub, cx| {
            hub.save(cx);
            hub.update_while_quitting();
        });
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
    if let Some(answered) = meh_client::ssh::answer_ssh() {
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
    if let Some(data) = std::env::var_os("LOCALAPPDATA") {
        let data = std::path::Path::new(&data).join("meh/web");
        unsafe { std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", data) };
    }
    #[cfg(windows)]
    if let Some(home) = std::env::home_dir() {
        let _ = std::env::set_current_dir(home);
    }
    let telemetry = meh_telemetry::start("meh-app");
    gpui_kit::application()
        .with_assets(logos::Assets)
        .run(|cx| {
            if let Err(error) = start(cx) {
                tracing::error!("exception.message" = format!("{error:#}"), "couldn't start");
                cx.quit();
            }
        });
    drop(telemetry);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn runs(key: &'static str, inside: &[&str]) -> Vec<String> {
        let mut keymap = Keymap::default();
        keymap.add_bindings([
            KeyBinding::new("tab", Down, Some("Root")),
            KeyBinding::new("ctrl-c", Down, Some("Root")),
        ]);
        keymap.add_bindings(bindings());
        let stack: Vec<_> = inside
            .iter()
            .map(|name| KeyContext::parse(name).unwrap())
            .collect();
        let (found, _) = keymap.bindings_for_input(&[Keystroke::parse(key).unwrap()], &stack);
        found
            .iter()
            .map(|binding| binding.action().name().to_owned())
            .collect()
    }

    #[test]
    fn a_terminal_gets_the_keys_a_shell_uses() {
        let terminal = ["Root", "Shell", "Terminal"];
        for key in [
            "ctrl-w", "ctrl-n", "ctrl-k", "ctrl-q", "ctrl-[", "ctrl-]", "escape", "tab", "ctrl-c",
        ] {
            assert_eq!(runs(key, &terminal), [""; 0], "{key}");
        }
    }

    #[test]
    fn the_rest_of_the_app_keeps_them() {
        let (close, jump) = if cfg!(target_os = "macos") {
            ("cmd-w", "cmd-k")
        } else {
            ("ctrl-w", "ctrl-k")
        };
        assert_eq!(runs(close, &["Root", "Shell"]), ["meh::CloseWindow"]);
        assert_eq!(runs(jump, &["Root", "Shell", "Input"])[0], "meh::Jump");
        assert_eq!(runs("escape", &["Root", "Shell"]), ["meh::Dismiss"]);
    }
}
