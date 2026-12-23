use crate::{
    look::look,
    rows::{CORNER, panel},
    ui,
};
use gpui_kit::*;
use meh_link::api::extensions::shown::{Asked, Line};

const COLUMN: Pixels = px(220.);

fn line(it: &Line, cx: &App) -> Div {
    let icon = ui::icon(&it.icon).text_color(look(cx).quiet);
    let more = it.more.clone();
    let words = div()
        .flex_1()
        .min_w_0()
        .line_height(px(20.))
        .child(it.words.clone())
        .children(more.map(|more| ui::quiet(more, cx).text_size(px(12.))));
    div()
        .flex()
        .gap(px(10.))
        .child(icon.mt(px(2.)))
        .child(words)
        .children(it.is_new.then(|| ui::tag("New", false, cx)))
}

fn group(title: &'static str, all: &[Line], cx: &App) -> Div {
    let none = all
        .is_empty()
        .then(|| ui::quiet("None", cx).line_height(px(20.)));
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(ui::quiet(title, cx).text_size(px(12.)))
        .children(all.iter().map(|it| line(it, cx)))
        .children(none)
}

fn groups(brings: &[Line], may: &[Line], cx: &App) -> impl Iterator<Item = Div> {
    let brings = (!brings.is_empty()).then(|| group("You get", brings, cx));
    brings.into_iter().chain([group("Permissions", may, cx)])
}

pub fn side_by_side(brings: &[Line], may: &[Line], cx: &App) -> Div {
    let columns = groups(brings, may, cx).map(|all| all.flex_1().min_w(COLUMN));
    panel(cx)
        .items_start()
        .gap(px(24.))
        .py(px(16.))
        .rounded(CORNER)
        .children(columns)
}

pub fn asked(all: &[Asked], cx: &App) -> Vec<AnyElement> {
    let is_one = all.len() == 1;
    let each = all.iter().map(|it| {
        let name = (!is_one).then(|| {
            let name = it.name.clone();
            div().font_weight(FontWeight::SEMIBOLD).child(name)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(18.))
            .py(px(6.))
            .children(name)
            .children(groups(&it.brings, &it.may, cx))
            .into_any_element()
    });
    each.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::extensions::shown::ICONS;
    use std::prelude::v1::test;

    #[test]
    fn it_can_draw_each_icon_of_a_line() {
        for icon in ICONS {
            assert!(ui::has_icon(icon), "{icon}");
        }
    }
}
