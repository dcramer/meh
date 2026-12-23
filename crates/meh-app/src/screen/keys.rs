use gpui_kit::*;
use meh_link::api::{self, Held, Input};

pub fn held(modifiers: Modifiers) -> Held {
    Held {
        alt: modifiers.alt,
        ctrl: modifiers.control,
        meta: modifiers.platform,
        shift: modifiers.shift,
    }
}

pub fn button(button: MouseButton) -> Option<api::MouseButton> {
    match button {
        MouseButton::Left => Some(api::MouseButton::Left),
        MouseButton::Middle => Some(api::MouseButton::Middle),
        MouseButton::Right => Some(api::MouseButton::Right),
        MouseButton::Navigate(_) => None,
    }
}

pub fn pressed(keystroke: &Keystroke) -> Input {
    let modifiers = keystroke.modifiers;
    let named = match keystroke.key.as_str() {
        "enter" => Some("Enter"),
        "tab" => Some("Tab"),
        "backspace" => Some("Backspace"),
        "delete" => Some("Delete"),
        "insert" => Some("Insert"),
        "escape" => Some("Escape"),
        "up" => Some("ArrowUp"),
        "down" => Some("ArrowDown"),
        "left" => Some("ArrowLeft"),
        "right" => Some("ArrowRight"),
        "home" => Some("Home"),
        "end" => Some("End"),
        "pageup" => Some("PageUp"),
        "pagedown" => Some("PageDown"),
        "space" => Some(" "),
        _ => None,
    };
    let types = !modifiers.control && !modifiers.platform;
    let typed = match named {
        Some(" ") => Some(" ".to_owned()),
        Some("Enter") => Some("\r".to_owned()),
        Some(_) => None,
        None => keystroke.key_char.clone(),
    };
    let key = named.map(str::to_owned).or_else(|| typed.clone());
    Input::Key {
        key: key.unwrap_or_else(|| keystroke.key.clone()),
        text: typed.filter(|_| types),
        held: held(modifiers),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn keys_are_named_as_a_page_names_them() {
        let press = |key: &'static str| {
            let keystroke = Keystroke::parse(key).unwrap().with_simulated_ime();
            let Input::Key { key, text, held } = pressed(&keystroke) else {
                panic!("{key}")
            };
            (key, text, held.ctrl, held.shift)
        };
        let typed = |key: &str, text: &str| (key.to_owned(), Some(text.to_owned()), false, false);
        assert_eq!(press("a"), typed("a", "a"));
        assert_eq!(press("space"), typed(" ", " "));
        assert_eq!(press("enter"), typed("Enter", "\r"));
        assert_eq!(press("left"), ("ArrowLeft".into(), None, false, false));
        assert_eq!(press("shift-tab"), ("Tab".into(), None, false, true));
        assert_eq!(press("ctrl-a"), ("a".into(), None, true, false));
    }
}
