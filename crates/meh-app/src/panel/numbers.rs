use crate::{
    look::look,
    motion,
    rows::CORNER,
    ui::{self, Holes},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_proto::ui::{Point as Told, Share};

const TREND: Size<Pixels> = size(px(180.), px(36.));
const THICK: f32 = 2.;
const DOT: f32 = 7.;
const LABEL: f32 = 132.;
const SAYS: f32 = 64.;
const BAR: f32 = 12.;
const NARROWEST: f32 = 2.;
const OTHER_COLUMNS: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    x: f32,
    y: f32,
}

fn placed(trend: &[Told]) -> Vec<Option<Placed>> {
    let values = trend.iter().filter_map(|point| point.value);
    let most = values.fold(0., f64::max).max(f64::MIN_POSITIVE);
    let edge = DOT / 2.;
    let (wide, tall) = (f32::from(TREND.width), f32::from(TREND.height));
    let each = wide / trend.len().max(1) as f32;
    let place = |(at, point): (usize, &Told)| {
        let share = (point.value? / most).clamp(0., 1.) as f32;
        Some(Placed {
            x: each * (at as f32 + 0.5),
            y: tall - edge - share * (tall - DOT),
        })
    };
    trend.iter().enumerate().map(place).collect()
}

fn alone(all: &[Option<Placed>]) -> Vec<Placed> {
    let parts = all.split(Option::is_none);
    parts
        .filter_map(|part| match part {
            [only] => *only,
            _ => None,
        })
        .collect()
}

fn dot(at: Placed, wide: f32, colour: Rgba) -> Div {
    div()
        .absolute()
        .left(px(at.x - wide / 2.))
        .top(px(at.y - wide / 2.))
        .size(px(wide))
        .rounded_full()
        .bg(colour)
}

pub fn trend(trend: &[Told], key: &str, holes: &Holes, cx: &App) -> AnyElement {
    let look = look(cx);
    let all = placed(trend);
    let last = all.iter().rev().flatten().next().copied();
    let each = f32::from(TREND.width) / trend.len().max(1) as f32;
    let days = trend.iter().zip(&all).enumerate().map(|(at, (told, is))| {
        let name = SharedString::from(format!("day-{key}.{at}"));
        let is = is.map(|is| Placed { x: each / 2., ..is });
        div()
            .id(name.clone())
            .group(name.clone())
            .relative()
            .flex_1()
            .h_full()
            .when(!told.says.is_empty(), |day| {
                day.tooltip(ui::tip(told.says.clone(), holes))
            })
            .children(is.map(|is| {
                dot(is, DOT, look.text)
                    .invisible()
                    .group_hover(name, |dot| dot.visible())
            }))
    });
    let days: Vec<_> = days.collect();
    let alone = alone(&all);
    let line = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for part in all.split(Option::is_none) {
                let mut path = PathBuilder::stroke(px(THICK));
                let part = part.iter().flatten().enumerate();
                for (at, Placed { x, y }) in part {
                    let to = bounds.origin + point(px(*x), px(*y));
                    match at {
                        0 => path.move_to(to),
                        _ => path.line_to(to),
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, look.quiet);
                }
            }
        },
    );
    div()
        .relative()
        .flex_none()
        .w(TREND.width)
        .h(TREND.height)
        .child(line.absolute().inset_0())
        .children(alone.into_iter().map(|at| dot(at, THICK, look.quiet)))
        .children(last.map(|at| dot(at, DOT, look.quiet)))
        .child(div().absolute().inset_0().flex().children(days))
        .into_any_element()
}

fn card(cx: &App) -> Div {
    div()
        .w_full()
        .py(px(9.))
        .flex()
        .flex_col()
        .bg(look(cx).panel)
        .rounded(CORNER)
        .text_size(ui::CONTROL)
}

pub fn shares(shares: &[Share], cx: &App) -> AnyElement {
    let look = look(cx);
    let most = shares.iter().map(|share| share.value);
    let most = most.fold(0., f64::max).max(f64::MIN_POSITIVE);
    let bars = shares.iter().map(|it| {
        let share = (it.value / most).clamp(0., 1.) as f32;
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(7.))
            .child(
                div()
                    .flex_none()
                    .w(px(LABEL))
                    .truncate()
                    .child(it.label.clone()),
            )
            .child(
                div().flex_1().min_w_0().child(
                    div()
                        .h(px(BAR))
                        .w(relative(share))
                        .min_w(px(NARROWEST))
                        .rounded_r(px(4.))
                        .bg(look.bar),
                ),
            )
            .child(number(it.says.clone()).flex_none().w(px(SAYS)))
    });
    card(cx).children(bars).into_any_element()
}

pub fn number(says: impl Into<SharedString>) -> Div {
    div()
        .text_right()
        .font_features(ui::even_digits())
        .child(says.into())
}

pub fn table(head: &[String], rows: &[Vec<String>], cx: &App) -> AnyElement {
    let others = OTHER_COLUMNS / head.len().saturating_sub(1).max(1) as f32;
    let line = |cells: &[String]| {
        let cells = cells.iter().enumerate().map(|(at, says)| match at {
            0 => div().flex_1().min_w_0().truncate().child(says.clone()),
            _ => number(says.clone()).flex_none().w(relative(others)),
        });
        div()
            .flex()
            .items_end()
            .px(px(16.))
            .py(px(7.))
            .children(cells)
    };
    let head = line(head).text_size(px(12.)).text_color(look(cx).quiet);
    let rows = rows.iter().map(|row| line(row));
    card(cx).child(head).children(rows).into_any_element()
}

pub fn bars(
    label: &str,
    values: &[f64],
    [first, last]: [&str; 2],
    say: impl Fn(usize) -> String,
    holes: &ui::Holes,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let most = values
        .iter()
        .copied()
        .fold(0., f64::max)
        .max(f64::MIN_POSITIVE);
    let latest = values.len().saturating_sub(1);
    let bars = values.iter().enumerate().map(|(at, value)| {
        let share = (value / most).clamp(0., 1.) as f32;
        let colour = if at == latest { look.quiet } else { look.bar };
        div()
            .id(("bar", at))
            .group("bar")
            .flex_1()
            .h_full()
            .flex()
            .items_end()
            .tooltip(ui::tip(say(at), holes))
            .child(
                div()
                    .w_full()
                    .h(relative(share.max(0.02)))
                    .rounded_t(px(3.))
                    .bg(colour)
                    .group_hover("bar", |bar| bar.bg(look.text)),
            )
    });
    div()
        .max_w(px(values.len() as f32 * 50.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(ui::label(label.to_owned(), cx).whitespace_nowrap())
        .child(
            div()
                .h(px(84.))
                .flex()
                .items_end()
                .gap(px(4.))
                .children(bars),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .child(ui::quiet(first.to_owned(), cx).text_size(px(12.)))
                .child(ui::quiet(last.to_owned(), cx).text_size(px(12.))),
        )
        .into_any_element()
}

pub fn meter(id: impl Into<SharedString>, label: &str, percent: f64, cx: &App) -> AnyElement {
    let look = look(cx);
    let share = (percent / 100.).clamp(0., 1.) as f32;
    div()
        .id(id.into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .role(Role::Meter)
        .aria_label(label.to_owned())
        .child(div().text_size(ui::CONTROL).child(label.to_owned()))
        .child(
            div()
                .h(px(6.))
                .rounded_full()
                .bg(look.raise_3)
                .child(motion::follow(
                    div().h_full().rounded_full().bg(look.quiet),
                    "level",
                    share,
                    |level, share| level.w(relative(share)),
                    cx,
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_line_starts_from_zero_and_leaves_a_gap_where_nothing_was() {
        let told = [Some(2.), None, Some(4.), Some(0.)].map(|value| Told {
            value,
            says: String::new(),
        });
        let all = placed(&told);
        let ys: Vec<_> = all.iter().map(|it| it.map(|it| it.y)).collect();
        let (top, bottom) = (DOT / 2., f32::from(TREND.height) - DOT / 2.);
        let middle = (top + bottom) / 2.;
        assert_eq!(ys, [Some(middle), None, Some(top), Some(bottom)]);
        assert_eq!(all[0].map(|it| it.x), Some(22.5));
        assert!(placed(&[]).is_empty());
        assert_eq!(alone(&all), [all[0].unwrap()], "a line needs two");
    }
}
