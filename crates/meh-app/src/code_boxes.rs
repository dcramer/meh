use crate::{
    theme::{AppTheme, MONO},
    ui,
};
use gpui_kit::{component::input::InputState, prelude::FluentBuilder as _, *};
use meh_link::pairing::{CODE_LEN, Code};

const BOX: Pixels = px(34.);
const BOX_HEIGHT: Pixels = px(40.);

fn readable(typed: &str) -> String {
    let letters = typed.chars().filter(char::is_ascii_alphanumeric);
    letters
        .take(CODE_LEN)
        .collect::<String>()
        .to_ascii_uppercase()
}

pub fn typed(
    field: &Entity<InputState>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<Code, ()>> {
    let typed = field.read(cx).value();
    let code = readable(&typed);
    if code != *typed {
        let shown = code.clone();
        field.update(cx, |field, cx| field.set_value(shown, window, cx));
    }
    (code.len() == CODE_LEN).then(|| code.parse().map_err(drop))
}

pub fn clear(field: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    field.update(cx, |field, cx| {
        field.set_value("", window, cx);
        field.focus(window, cx);
    });
}

pub fn render(
    field: &Entity<InputState>,
    look: &AppTheme,
    is_inverted: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let code = field.read(cx).value().to_string();
    let is_focused = field.read(cx).focus_handle(cx).is_focused(window);
    let paper = look.other_way_round();
    let (fill, next) = match is_inverted {
        true => (paper.raise_3, paper.pick),
        false => (look.raise_2, look.raise_3),
    };
    let caret = if is_inverted { look.ink } else { look.text };
    let boxes = (0..CODE_LEN).map(|at| {
        let is_next = is_focused && at == code.len();
        let caret = div().w(px(1.5)).h(px(18.)).bg(caret);
        div()
            .w(BOX)
            .h(BOX_HEIGHT)
            .flex()
            .items_center()
            .justify_center()
            .rounded(ui::corner::CONTROL)
            .bg(if is_next { next } else { fill })
            .text_size(px(17.))
            .font_family(MONO)
            .font_weight(FontWeight::SEMIBOLD)
            .children(code.get(at..=at).map(str::to_owned))
            .when(is_next, |cell| cell.child(caret))
    });
    let input = ui::input(field).aria_label("Code");
    div()
        .relative()
        .flex()
        .gap(px(6.))
        .children(boxes)
        .child(div().absolute().inset_0().opacity(0.).child(input))
}

#[cfg(test)]
mod tests {
    use super::readable;
    use std::prelude::v1::test;

    #[test]
    fn a_code_is_read_however_its_typed() {
        for typed in ["k7q4m2", "K7Q 4M2", " k7q-4m2", "K7Q4M2 "] {
            assert_eq!(readable(typed), "K7Q4M2");
        }
        assert_eq!(readable("k7"), "K7");
        assert_eq!(readable("é"), "");
    }
}
