use crate::{
    theme::look,
    ui::{self, Holes, Ring as _, rows::panel},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

const NARROW: f32 = 560.;
const SMALL: Pixels = ui::text::NOTE;
const CHEVRON: Pixels = px(16.);
const ICON: Pixels = px(18.);
const ICON_GAP: Pixels = px(12.);

#[derive(Clone, Copy)]
enum Layout {
    Wrap,
    SingleLine,
    TwoLines,
}

#[derive(Clone, Copy)]
pub struct Table {
    gap: Pixels,
    layout: Layout,
    pub is_wide: bool,
}

pub struct TableRow {
    pub id: SharedString,
    pub name: String,
    pub icon: Svg,
    pub beside: Vec<AnyElement>,
    pub cells: Vec<AnyElement>,
    pub chevron: Option<&'static str>,
    pub is_nested: bool,
    pub is_faint: bool,
}

impl Table {
    pub fn for_width(width: f32) -> Self {
        let is_wide = width >= NARROW;
        let gap = if is_wide { px(20.) } else { px(10.) };
        Self {
            gap,
            is_wide,
            layout: Layout::Wrap,
        }
    }

    pub fn single_line(self) -> Self {
        Self {
            layout: Layout::SingleLine,
            ..self
        }
    }

    pub fn two_lines(self) -> Self {
        Self {
            layout: Layout::TwoLines,
            ..self
        }
    }

    pub fn titles(self, first: Option<Div>, titles: impl IntoIterator<Item = Div>) -> Div {
        div()
            .w_full()
            .flex()
            .pl(px(16.))
            .pr(px(14.))
            .gap_x(self.gap)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(first.map(|title| title.pl(ICON + ICON_GAP).truncate())),
            )
            .children(titles)
            .children(self.is_wide.then(|| div().flex_none().w(CHEVRON)))
    }

    pub fn label(self, title: &str, cx: &App) -> Stateful<Div> {
        let title = title.to_owned();
        let colour = look(cx).panel;
        panel(cx)
            .id(SharedString::from(format!("label-{title}")))
            .bg(Rgba { a: 0.6, ..colour })
            .h(px(28.))
            .py(px(0.))
            .child(ui::label(title, cx))
    }

    pub fn row(self, row: TableRow, holes: &Holes, cx: &App) -> Stateful<Div> {
        let look = look(cx);
        let name = div()
            .id(SharedString::from(format!("name-{}", row.id)))
            .min_w_0()
            .truncate()
            .tooltip(ui::tip(row.name.clone(), holes))
            .text_size(ui::text::CONTROL)
            .font_weight(match row.is_nested {
                true => FontWeight::MEDIUM,
                false => FontWeight::SEMIBOLD,
            })
            .when(row.is_faint, |name| name.text_color(look.quiet))
            .child(row.name.clone());
        let words = div().flex_1().min_w_0().flex();
        let words = match self.layout {
            Layout::TwoLines => words
                .flex_col()
                .child(name.line_height(relative(1.25)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(20.))
                        .children(row.beside),
                ),
            Layout::Wrap | Layout::SingleLine => words
                .min_w(px(40.))
                .when(matches!(self.layout, Layout::Wrap), |words| {
                    words.flex_wrap()
                })
                .items_center()
                .gap_x(px(8.))
                .child(name)
                .children(row.beside),
        };
        let icon = div()
            .flex()
            .flex_none()
            .w(ICON)
            .justify_center()
            .child(row.icon);
        let first = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(ICON_GAP)
            .child(icon)
            .child(words);
        let chevron = row
            .chevron
            .filter(|_| self.is_wide)
            .map(|icon| ui::icon(icon).text_color(look.faint));
        panel(cx)
            .id(row.id)
            .named(row.name)
            .relative()
            .flex_nowrap()
            .min_h(px(40.))
            .when(matches!(self.layout, Layout::TwoLines), |row| {
                row.h(px(56.)).flex_none()
            })
            .py(px(6.))
            .pr(px(14.))
            .gap_x(self.gap)
            .when(row.is_nested, |row| row.pl(px(34.)))
            .when(row.chevron.is_some(), |row| {
                row.tab_index(0)
                    .cursor_pointer()
                    .hover(|style| style.bg(look.raise_2))
                    .ring(look.focus)
            })
            .child(first)
            .children(row.cells)
            .children(chevron)
    }
}

pub fn title(words: impl Into<SharedString>, width: Pixels, cx: &App) -> Div {
    small(words, cx).flex_none().whitespace_nowrap().w(width)
}

pub fn small(words: impl Into<SharedString>, cx: &App) -> Div {
    ui::quiet(words, cx).text_size(SMALL)
}
