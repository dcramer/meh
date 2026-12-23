use crate::{
    ActualSize, Back, CloseWindow, Complete, Confirm, Dismiss, Down, Forward, GoIn, GoOut, Jump,
    NewThread, NextThread, NextWaiting, OpenSettings, Pick, PreviousThread, Quit, ShowKeys, Talk,
    ToggleSidebar, ToggleTerminal, Up, ZoomIn, ZoomOut,
};
use gpui_kit::*;

pub struct Shortcut {
    pub name: &'static str,
    pub keys: &'static str,
    pub action: Box<dyn Action>,
}

const IS_MAC: bool = cfg!(target_os = "macos");
const PICKS: &str = "123456789abcdefghijklmnopqrstuvwxyz";

macro_rules! pressed {
    (main $key:literal) => {
        if IS_MAC {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
    (anywhere $key:literal) => {
        pressed!(main $key)
    };
    (ctrl $key:literal) => {
        concat!("ctrl-", $key)
    };
    (alone $key:literal) => {
        $key
    };
}

const ALSO_ZOOM_IN: [&str; 4] = [
    pressed!(main "="),
    pressed!(main "shift-="),
    pressed!(main "shift-+"),
    pressed!(main "add"),
];
const ALSO_ZOOM_OUT: &str = pressed!(main "subtract");

fn more_ways_to_zoom() -> Vec<KeyBinding> {
    let mut all = vec![];
    for context in ["Shell", "Shell > Input"] {
        all.extend(ALSO_ZOOM_IN.map(|keys| KeyBinding::new(keys, ZoomIn, Some(context))));
        all.push(KeyBinding::new(ALSO_ZOOM_OUT, ZoomOut, Some(context)));
    }
    all
}

macro_rules! shortcuts {
    ($($with:ident $key:literal => $action:expr, $name:literal;)*) => {
        pub fn shortcuts() -> Vec<Shortcut> {
            vec![$(Shortcut {
                name: $name,
                keys: pressed!($with $key),
                action: Box::new($action),
            }),*]
        }

        pub fn bindings() -> Vec<KeyBinding> {
            let mut all = more_ways_to_zoom();
            #[cfg(target_os = "macos")]
            all.extend([
                KeyBinding::new("cmd-h", crate::Hide, None),
                KeyBinding::new("cmd-alt-h", crate::HideOthers, None),
                KeyBinding::new("cmd-m", crate::Minimize, None),
            ]);
            $(
                let keys = pressed!($with $key);
                all.push(KeyBinding::new(keys, $action, Some("Shell")));
                if stringify!($with) != "alone" {
                    all.push(KeyBinding::new(keys, $action, Some("Shell > Input")));
                }
                if stringify!($with) == "alone" || stringify!($with) == "main" && !IS_MAC {
                    all.push(KeyBinding::new(keys, NoAction, Some("Terminal")));
                }
            )*
            for keys in ["tab", "shift-tab", "ctrl-c"] {
                all.push(KeyBinding::new(keys, NoAction, Some("Terminal")));
            }
            for context in ["List", "List > Input"] {
                all.push(KeyBinding::new("up", Up, Some(context)));
                all.push(KeyBinding::new("down", Down, Some(context)));
                all.push(KeyBinding::new("enter", Confirm, Some(context)));
            }
            all.push(KeyBinding::new("tab", Complete, Some("Naming > Input")));
            for context in ["Menu", "Searched > Input"] {
                all.push(KeyBinding::new("right", GoIn, Some(context)));
                all.push(KeyBinding::new("left", GoOut, Some(context)));
            }
            for (at, key) in PICKS.char_indices() {
                all.push(KeyBinding::new(&PICKS[at..=at], Pick(key), Some("Menu")));
            }
            all
        }
    };
}

shortcuts! {
    main "n" => NewThread, "New thread";
    main "k" => Jump, "Jump to anything";
    main "i" => Talk, "Talk. Hold, or press to start and stop";
    main "shift-n" => NextWaiting, "Next thread that needs you, or is unread";
    ctrl "tab" => NextThread, "Next thread";
    ctrl "shift-tab" => PreviousThread, "Previous thread";
    alone "escape" => Dismiss, "Close whatever's open. Press twice to stop the agent";
    ctrl "`" => ToggleTerminal, "Show or hide the terminal";
    main "b" => ToggleSidebar, "Show or hide the sidebar";
    main "[" => Back, "Back";
    main "]" => Forward, "Forward";
    anywhere "+" => ZoomIn, "Zoom in";
    anywhere "-" => ZoomOut, "Zoom out";
    anywhere "0" => ActualSize, "Actual size";
    main "," => OpenSettings, "Settings";
    main "/" => ShowKeys, "Keyboard shortcuts";
    main "w" => CloseWindow, "Close window";
    main "q" => Quit, "Quit";
}

#[cfg(target_os = "linux")]
pub fn pressed_outside(pressed: &Keystroke) -> Option<Box<dyn Action>> {
    let mut keymap = Keymap::default();
    keymap.add_bindings(bindings());
    let shell = KeyContext::parse("Shell").ok()?;
    let (found, _) = keymap.bindings_for_input(std::slice::from_ref(pressed), &[shell]);
    let found = found.first().filter(|_| pressed.modifiers.control);
    found.map(|binding| binding.action().boxed_clone())
}

pub fn shown(keys: &str) -> String {
    let last = keys[..keys.len() - 1].rfind('-').map_or(0, |at| at + 1);
    let (held, key) = keys.split_at(last);
    let names = held
        .split_terminator('-')
        .chain([key])
        .map(|key| match (key, IS_MAC) {
            ("cmd", _) => "⌘".to_owned(),
            ("ctrl", true) => "⌃".to_owned(),
            ("shift", true) => "⇧".to_owned(),
            ("escape", _) => "Esc".to_owned(),
            (key, _) => key[..1].to_uppercase() + &key[1..],
        });
    names
        .collect::<Vec<_>>()
        .join(if IS_MAC { "" } else { "+" })
}

pub fn that(does: &dyn Action) -> String {
    let all = shortcuts();
    let mut all = all.iter();
    let found = all.find(|shortcut| shortcut.action.partial_eq(does));
    found.map_or_else(String::new, |shortcut| shown(shortcut.keys))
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_gives_back_only_shortcuts() {
        let runs = |key| {
            let action = pressed_outside(&Keystroke::parse(key).unwrap());
            action.map(|it| it.name().to_owned())
        };
        assert_eq!(runs("ctrl-k").unwrap(), Jump.name());
        assert_eq!(runs("ctrl-shift-tab").unwrap(), PreviousThread.name());
        for its_own in ["escape", "ctrl-c", "ctrl-alt-k", "tab", "k"] {
            assert_eq!(runs(its_own), None, "{its_own}");
        }
    }

    #[test]
    fn a_terminal_gets_the_keys_a_shell_uses() {
        let terminal = ["Root", "Shell", "Terminal"];
        for key in [
            "ctrl-w", "ctrl-n", "ctrl-k", "ctrl-b", "ctrl-[", "ctrl-/", "escape", "tab", "ctrl-c",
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

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_window_shortcuts_work_without_a_shell_or_with_typing_focus() {
        let places: [&[&str]; 5] = [
            &[],
            &["Root"],
            &["Root", "Shell"],
            &["Root", "Shell", "Input"],
            &["Root", "Shell", "Terminal"],
        ];
        for inside in places {
            for (keys, action) in [
                ("cmd-h", "meh::Hide"),
                ("cmd-alt-h", "meh::HideOthers"),
                ("cmd-m", "meh::Minimize"),
            ] {
                assert_eq!(runs(keys, inside), [action], "{keys} {inside:?}");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_window_commands_are_in_the_native_menus() {
        let menus = crate::menus();
        for (menu, label, action) in [
            ("meh", "Hide meh", "meh::Hide"),
            ("meh", "Hide others", "meh::HideOthers"),
            ("meh", "Show all", "meh::ShowAll"),
            ("Window", "Minimize", "meh::Minimize"),
        ] {
            let menu = menus.iter().find(|item| item.name == menu).unwrap();
            assert!(menu.items.iter().any(|item| {
                matches!(item, MenuItem::Action { name, action: does, disabled: false, .. }
                    if name == label && does.name() == action)
            }));
        }
    }

    #[test]
    fn numbers_letters_and_arrows_only_pick_where_nobody_types() {
        let menu = ["Root", "Shell", "List Menu"];
        let search = ["Root", "Shell", "List", "Input"];
        for (key, does) in [
            ("3", "meh::Pick"),
            ("a", "meh::Pick"),
            ("right", "meh::GoIn"),
        ] {
            assert_eq!(runs(key, &menu), [does]);
            assert_eq!(runs(key, &search), [""; 0]);
        }
        assert_eq!(runs("down", &menu), ["meh::Down"]);
        let searched = ["Root", "Shell", "List Searched", "Input"];
        assert_eq!(runs("right", &searched), ["meh::GoIn"]);
        assert_eq!(runs("3", &searched), [""; 0]);
    }

    #[test]
    fn a_list_takes_only_the_keys_it_needs_from_whoever_types() {
        let typing = ["Root", "Shell", "List Naming", "Input"];
        for (key, does) in [
            ("up", "meh::Up"),
            ("down", "meh::Down"),
            ("enter", "meh::Confirm"),
            ("tab", "meh::Complete"),
        ] {
            assert_eq!(runs(key, &typing)[0], does);
        }
        for key in ["left", "right", "3", "a"] {
            assert_eq!(runs(key, &typing), [""; 0], "{key}");
        }
    }

    #[test]
    fn a_terminal_can_still_be_left_by_key() {
        let terminal = ["Root", "Shell", "Terminal"];
        assert_eq!(runs("ctrl-`", &terminal), ["meh::ToggleTerminal"]);
        assert_eq!(runs("ctrl-tab", &terminal), ["meh::NextThread"]);
        assert_eq!(runs("ctrl-shift-tab", &terminal), ["meh::PreviousThread"]);
    }

    #[test]
    fn it_zooms_from_anywhere_however_plus_is_typed() {
        let places: [&[&str]; 3] = [
            &["Root", "Shell"],
            &["Root", "Shell", "Input"],
            &["Root", "Shell", "Terminal"],
        ];
        for inside in places {
            for keys in ALSO_ZOOM_IN.into_iter().chain([pressed!(main "+")]) {
                assert_eq!(runs(keys, inside)[0], "meh::ZoomIn", "{keys} {inside:?}");
            }
            for keys in [pressed!(main "-"), ALSO_ZOOM_OUT] {
                assert_eq!(runs(keys, inside)[0], "meh::ZoomOut", "{keys} {inside:?}");
            }
            let usual = runs(pressed!(main "0"), inside);
            assert_eq!(usual[0], "meh::ActualSize", "{inside:?}");
        }
    }

    #[test]
    fn every_shortcut_does_what_the_list_says() {
        for shortcut in shortcuts() {
            let does = runs(shortcut.keys, &["Root", "Shell"]);
            assert_eq!(does, [shortcut.action.name()], "{}", shortcut.keys);
        }
    }

    #[test]
    fn keys_are_written_as_this_system_does() {
        let written = if IS_MAC {
            "⌃⇧Tab"
        } else {
            "Ctrl+Shift+Tab"
        };
        assert_eq!(shown("ctrl-shift-tab"), written);
        assert_eq!(shown("escape"), "Esc");
        assert_eq!(shown("ctrl--"), if IS_MAC { "⌃-" } else { "Ctrl+-" });
        assert_eq!(shown("ctrl-+"), if IS_MAC { "⌃+" } else { "Ctrl++" });
    }
}
