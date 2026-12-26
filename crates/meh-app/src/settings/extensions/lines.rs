use crate::{
    look::look,
    names::Named as _,
    rows::{CORNER, panel},
    ui::{self, Ring as _},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_link::api::extensions::shown::{Line, Question, Source};

const COLUMN: Pixels = px(220.);

fn command(runs: &str, cx: &App) -> Div {
    ui::mono(runs.to_owned())
        .line_height(px(18.))
        .text_color(look(cx).quiet)
}

fn line(it: &Line, runs: Option<&str>, cx: &App) -> Div {
    let icon = ui::icon(&it.icon).text_color(look(cx).quiet);
    let words = div()
        .flex_1()
        .min_w_0()
        .line_height(px(20.))
        .child(it.words.clone())
        .children(
            it.more
                .clone()
                .map(|more| ui::quiet(more, cx).text_size(px(12.)).line_height(px(18.))),
        )
        .when(it.is_program, |line| {
            line.children(runs.map(|runs| command(runs, cx)))
        });
    div()
        .flex()
        .gap(px(10.))
        .child(icon.mt(px(2.)))
        .child(words)
        .children(it.is_new.then(|| ui::tag("New", false, cx)))
}

fn group(title: &'static str, all: &[Line], runs: Option<&str>, cx: &App) -> Div {
    let none =
        (all.is_empty() && runs.is_none()).then(|| ui::quiet("None", cx).line_height(px(20.)));
    let separate = runs.filter(|_| !all.iter().any(|line| line.is_program));
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(ui::quiet(title, cx).text_size(px(12.)).line_height(px(16.)))
        .children(all.iter().map(|it| line(it, runs, cx)))
        .children(separate.map(|runs| command(runs, cx).ml(px(26.))))
        .children(none)
}

fn groups(
    brings: &[Line],
    may: &[Line],
    runs: Option<&str>,
    cx: &App,
) -> impl Iterator<Item = Div> {
    let brings = (!brings.is_empty()).then(|| group("You get", brings, None, cx));
    brings
        .into_iter()
        .chain([group("Permissions", may, runs, cx)])
}

pub fn side_by_side(brings: &[Line], may: &[Line], runs: Option<&str>, cx: &App) -> Div {
    let columns = groups(brings, may, runs, cx).map(|all| all.flex_1().min_w(COLUMN));
    panel(cx)
        .items_start()
        .gap(px(24.))
        .py(px(16.))
        .rounded(CORNER)
        .children(columns)
}

pub(super) fn source_link(source: &Source, on_page: bool, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    let name = if source.repository.is_empty() {
        &source.words
    } else {
        &source.repository
    };
    let icon = if on_page { "folder-git-2" } else { "github" };
    let url = source.url.clone();
    let words = div()
        .flex_1()
        .min_w_0()
        .line_height(px(20.))
        .child(
            div()
                .when(on_page, |name| name.font_weight(FontWeight::SEMIBOLD))
                .child(name.clone()),
        )
        .when(!source.detail.is_empty(), |words| {
            words.child(
                ui::quiet(source.detail.clone(), cx).when(!on_page, |text| text.text_size(px(12.))),
            )
        });
    div()
        .id("extension-source")
        .role(Role::Link)
        .named(format!("Open {} on GitHub", source.words))
        .tab_index(0)
        .flex()
        .gap(px(10.))
        .when(on_page, |row| {
            row.bg(look.panel)
                .px(px(16.))
                .py(px(10.))
                .min_h(px(62.))
                .gap(px(16.))
                .items_center()
        })
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
        .child(
            ui::icon(icon)
                .text_color(look.quiet)
                .when(!on_page, |icon| icon.mt(px(2.))),
        )
        .child(words)
        .child(
            ui::icon("external-link")
                .text_color(look.quiet)
                .when(!on_page, |icon| icon.mt(px(2.))),
        )
        .on_click(move |_, _, cx| cx.open_url(&url))
}

pub fn asked(question: &Question, cx: &App) -> Vec<AnyElement> {
    let all = &question.extensions;
    let each = all.iter().map(|it| {
        let name = (all.len() > 1).then(|| {
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(it.name.clone())
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(18.))
            .pt(px(10.))
            .pb(px(6.))
            .children(name)
            .children(groups(&it.brings, &it.may, it.runs.as_deref(), cx))
            .into_any_element()
    });
    let source = question.source.as_ref().map(|source| {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .pt(px(12.))
            .pb(px(20.))
            .child(
                ui::quiet("From", cx)
                    .text_size(px(12.))
                    .line_height(px(16.)),
            )
            .child(source_link(source, false, cx))
            .into_any_element()
    });
    each.chain(source).collect()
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
