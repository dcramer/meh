use crate::{
    overlays::{Kind, Line},
    shell::Shell,
    theme::{AppTheme, look},
    ui::{self, rows::Row},
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::theme::Theme;

pub const WIDTH: Pixels = px(340.);
const CORNER: Pixels = ui::corner::SMALL;

impl Shell {
    pub fn theme_row(&self, cx: &mut Context<Self>) -> Row {
        let look = look(cx);
        let theme = self.hub.read(cx).theme();
        let shown = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(picture(theme, cx).w(px(74.)).h(px(44.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(theme.name()),
            )
            .child(dots(theme, look.raise_2, cx));
        let pick = ui::select("theme", Some(shown.into_any_element()), "", &self.spots, cx)
            .named(format!("Theme: {}", theme.name()))
            .w(WIDTH)
            .h(px(56.))
            .pl(px(6.))
            .pr(px(12.))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.show_list(Kind::Themes, window, cx);
            }));
        Row::new("Theme").control(pick)
    }

    pub fn theme_lines(&self, cx: &App) -> Vec<Line> {
        let now = self.hub.read(cx).theme();
        let group = |theme: Theme| match theme {
            Theme::System => "",
            _ if worn(theme, cx).dark => "Dark",
            _ => "Light",
        };
        let line = |theme: Theme| Line {
            theme: Some(theme),
            also: group(theme).to_owned(),
            on: theme == now,
            ..Line::new(theme.name(), move |shell, _, cx| {
                shell.hub.update(cx, |hub, cx| hub.set_theme(theme, cx));
            })
        };
        Theme::ALL
            .chunk_by(|one, next| group(*one) == group(*next))
            .flat_map(|themes| {
                let title = group(themes[0]);
                let heading = (!title.is_empty()).then(|| Line::heading(title));
                heading.into_iter().chain(themes.iter().copied().map(line))
            })
            .collect()
    }
}

fn worn(theme: Theme, cx: &App) -> AppTheme {
    AppTheme::from(meh_client::theme::ThemePalette::of(theme, look(cx).dark))
}

pub fn dots(theme: Theme, ground: Rgba, cx: &App) -> Div {
    let its = worn(theme, cx);
    let colours = [
        its.failed,
        its.needs_you,
        its.open,
        its.news,
        its.added,
        its.merged,
    ];
    let dot = |colour: Rgba| {
        div()
            .size(px(15.))
            .ml(px(-5.))
            .rounded_full()
            .border_2()
            .border_color(ground)
            .bg(colour)
    };
    div()
        .flex()
        .flex_none()
        .pl(px(5.))
        .children(colours.map(dot))
}

pub fn picture(theme: Theme, cx: &App) -> Div {
    let look_of = |is_dark| AppTheme::from(meh_client::theme::ThemePalette::of(theme, is_dark));
    div().flex().flex_none().map(|picture| match theme {
        Theme::System => picture
            .child(small_window(&look_of(true)).rounded_l(CORNER))
            .child(small_window(&look_of(false)).rounded_r(CORNER)),
        _ => picture.child(small_window(&worn(theme, cx)).rounded(CORNER)),
    })
}

fn small_window(look: &AppTheme) -> Div {
    let line =
        |colour: Rgba, wide: f32| div().h(px(3.)).w(relative(wide)).rounded(px(2.)).bg(colour);
    let sidebar = div()
        .flex_none()
        .w(relative(0.28))
        .flex()
        .justify_center()
        .pt(px(5.))
        .child(
            ui::icon(meh_client::icons::MEH)
                .size(px(10.))
                .text_color(look.text),
        );
    let page = div()
        .flex_1()
        .min_w_0()
        .my(px(2.))
        .mr(px(2.))
        .p(px(5.))
        .rounded(px(3.))
        .bg(look.ink)
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(line(look.text, 0.55))
        .child(line(look.quiet, 0.85))
        .child(line(look.needs_you, 0.4));
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .bg(look.rail)
        .child(sidebar)
        .child(page)
}
