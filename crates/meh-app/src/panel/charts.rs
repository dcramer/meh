use crate::{
    chart_marks,
    rows::CORNER,
    theme::{AppTheme, MONO, look},
    ui::{self, Holes},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::views::charts::{chart_bucket_tooltip, chart_layout, placed};
use meh_proto::ui::{ChartMarker, ChartSeries, ChartUnit, Point as Told, Share, Stat, Tone};

const TREND: Size<Pixels> = size(px(180.), px(36.));
const ALONE: f32 = 2.;
const DOT: f32 = 7.;
const LABEL: f32 = 132.;
const SAYS: f32 = 64.;
const BAR: f32 = 12.;
const NARROWEST: f32 = 2.;
const OTHER_COLUMNS: f32 = 0.6;
const CHART_HEIGHT: f32 = 152.;
const CHART_PAD_Y: f32 = 6.;
const CHART_Y_AXIS: f32 = 56.;
const CHART_Y_GAP: f32 = 10.;
const STAT_MIN_WIDTH: f32 = 116.;

pub fn tone_colour(tone: Tone, look: &AppTheme) -> Rgba {
    match tone {
        Tone::Good => look.added,
        Tone::Warn => look.needs_you,
        Tone::Bad => look.failed,
        Tone::Unknown => look.quiet,
    }
}

fn series_colour(at: usize, tone: Option<Tone>, look: &AppTheme) -> Rgba {
    if let Some(tone) = tone.filter(|tone| *tone != Tone::Unknown) {
        return tone_colour(tone, look);
    }
    match at {
        0 => look.needs_you,
        1 => look.news,
        2 => look.failed,
        3 => look.added,
        _ => look.quiet,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    x: f32,
    y: f32,
}

fn on_the_line(trend: &[Told]) -> Vec<Option<Placed>> {
    let edge = DOT / 2.;
    let (wide, tall) = (f32::from(TREND.width), f32::from(TREND.height));
    let each = wide / trend.len().max(1) as f32;
    let place = |(at, share): (usize, Option<f32>)| {
        Some(Placed {
            x: each * (at as f32 + 0.5),
            y: tall - edge - share? * (tall - DOT),
        })
    };
    let shares = placed(trend.iter().map(|point| point.value));
    shares.into_iter().enumerate().map(place).collect()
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
    let all = on_the_line(trend);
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
            let bottom = f32::from(TREND.height);
            let points: Vec<_> = all
                .iter()
                .map(|at| at.map(|Placed { x, y }| [x, y]))
                .collect();
            chart_marks::shade(bounds.origin, &points, bottom, look.quiet, window);
            for part in all.split(Option::is_none) {
                let mut path = PathBuilder::stroke(px(chart_marks::LINE));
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
        .children(alone.into_iter().map(|at| dot(at, ALONE, look.quiet)))
        .children(last.map(|at| dot(at, DOT, look.quiet)))
        .child(div().absolute().inset_0().flex().children(days))
        .into_any_element()
}

fn card(ground: Rgba) -> Div {
    div()
        .w_full()
        .py(px(9.))
        .flex()
        .flex_col()
        .bg(ground)
        .rounded(CORNER)
        .text_size(ui::text::CONTROL)
}

pub fn shares(shares: &[Share], ground: Rgba, cx: &App) -> AnyElement {
    let look = look(cx);
    let long = placed(shares.iter().map(|share| Some(share.value)));
    let bars = shares.iter().zip(long).map(|(it, long)| {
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
                        .w(relative(long.unwrap_or_default()))
                        .min_w(px(NARROWEST.max(chart_marks::STEP)))
                        .child(chart_marks::horizontal_bar(look.ring)),
                ),
            )
            .child(number(it.says.clone()).flex_none().w(px(SAYS)))
    });
    card(ground).children(bars).into_any_element()
}

fn stat_colours(stat: &Stat, look: &AppTheme) -> (Rgba, Rgba) {
    let tone = stat.tone.filter(|tone| *tone != Tone::Unknown);
    let value = if stat.detail.is_empty() {
        tone.map_or(look.text, |tone| tone_colour(tone, look))
    } else {
        look.text
    };
    let detail = tone.map_or(look.quiet, |tone| tone_colour(tone, look));
    (value, detail)
}

pub fn stats(stats: &[Stat], ground: Rgba, cx: &App) -> AnyElement {
    let look = look(cx);
    let min_width = if stats.len() == 4 {
        140.
    } else {
        STAT_MIN_WIDTH
    };
    let cells = stats.iter().map(|stat| {
        let (value_colour, detail_colour) = stat_colours(stat, &look);
        div()
            .flex_1()
            .min_w(px(min_width))
            .border_t_1()
            .border_l_1()
            .border_color(look.line)
            .px(px(14.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .text_size(ui::text::NOTE)
                    .text_color(look.quiet)
                    .truncate()
                    .child(stat.label.clone()),
            )
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(relative(1.2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(value_colour)
                    .font_features(ui::even_digits())
                    .truncate()
                    .child(stat.value.clone()),
            )
            .when(!stat.detail.is_empty(), |cell| {
                cell.child(
                    div()
                        .text_size(ui::text::NOTE)
                        .text_color(detail_colour)
                        .font_features(ui::even_digits())
                        .truncate()
                        .child(stat.detail.clone()),
                )
            })
    });
    div()
        .w_full()
        .rounded(CORNER)
        .overflow_hidden()
        .bg(ground)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .mt(px(-1.))
                .ml(px(-1.))
                .children(cells),
        )
        .into_any_element()
}

#[expect(clippy::too_many_arguments, reason = "chart rendering fields")]
pub fn chart(
    label: &str,
    labels: &[String],
    series: &[ChartSeries],
    markers: &[ChartMarker],
    unit: Option<ChartUnit>,
    key: &str,
    ground: Rgba,
    holes: &Holes,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let layout = chart_layout(labels, series, unit);
    let count = labels.len().max(1);
    let y_of = |share: f32| CHART_HEIGHT - CHART_PAD_Y - share * (CHART_HEIGHT - CHART_PAD_Y * 2.);

    let colours: Vec<Rgba> = layout
        .series
        .iter()
        .enumerate()
        .map(|(at, its)| series_colour(at, its.tone, &look))
        .collect();

    let legend: Vec<_> = layout
        .series
        .iter()
        .zip(&colours)
        .filter(|(its, _)| !its.label.is_empty())
        .map(|(its, &colour)| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().w(px(10.)).h(px(2.)).rounded_full().bg(colour))
                .child(
                    div()
                        .text_size(ui::text::NOTE)
                        .text_color(look.quiet)
                        .whitespace_nowrap()
                        .child(its.label.clone()),
                )
        })
        .collect();

    let show_header = !label.is_empty() || !legend.is_empty();
    let header = show_header.then(|| {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(16.))
            .when(!label.is_empty(), |row| {
                row.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(ui::text::CONTROL)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(look.text)
                        .child(label.to_owned()),
                )
            })
            .when(!legend.is_empty(), |row| {
                row.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(12.))
                        .children(legend),
                )
            })
    });

    let paint_series: Vec<(Vec<Option<f32>>, Rgba)> = layout
        .series
        .iter()
        .zip(&colours)
        .map(|(its, &colour)| (its.points.clone(), colour))
        .collect();
    let marker_positions: Vec<usize> = markers
        .iter()
        .filter(|marker| marker.at < labels.len())
        .map(|marker| marker.at)
        .collect();

    let grid_colour = look.line;
    let marker_colour = look.quiet;
    let plot_canvas = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = f32::from(bounds.size.width);
            if width <= 0. {
                return;
            }
            let top = CHART_PAD_Y;
            let bottom = CHART_HEIGHT - CHART_PAD_Y;
            let mid = (top + bottom) / 2.;
            for y in [top, mid, bottom] {
                let mut grid = PathBuilder::stroke(px(1.));
                grid.move_to(bounds.origin + point(px(0.), px(y)));
                grid.line_to(bounds.origin + point(px(width), px(y)));
                if let Ok(path) = grid.build() {
                    window.paint_path(path, grid_colour);
                }
            }

            let step = width / count as f32;
            let x_of = |at: usize| step * (at as f32 + 0.5);

            if let Some((points, colour)) = paint_series.first() {
                let points: Vec<_> = points
                    .iter()
                    .enumerate()
                    .map(|(i, value)| value.map(|v| [x_of(i), y_of(v)]))
                    .collect();
                chart_marks::shade(bounds.origin, &points, bottom, *colour, window);
            }

            for &at in &marker_positions {
                let x = x_of(at);
                let mut dash_y = top + 4.;
                while dash_y < bottom {
                    let end = (dash_y + 3.).min(bottom);
                    let mut dash = PathBuilder::stroke(px(1.));
                    dash.move_to(bounds.origin + point(px(x), px(dash_y)));
                    dash.line_to(bounds.origin + point(px(x), px(end)));
                    if let Ok(path) = dash.build() {
                        window.paint_path(path, marker_colour);
                    }
                    dash_y += 6.;
                }
                let dot_bounds = Bounds::new(
                    bounds.origin + point(px(x - 2.5), px(top - 2.5)),
                    size(px(5.), px(5.)),
                );
                window.paint_quad(fill(dot_bounds, marker_colour).corner_radii(px(2.5)));
            }

            for (points, colour) in &paint_series {
                let placed: Vec<Option<Placed>> = points
                    .iter()
                    .enumerate()
                    .map(|(at, share)| {
                        share.map(|share| Placed {
                            x: x_of(at),
                            y: y_of(share),
                        })
                    })
                    .collect();
                for part in placed.split(Option::is_none) {
                    let mut path = PathBuilder::stroke(px(chart_marks::LINE));
                    let mut drawn = 0;
                    for Placed { x, y } in part.iter().flatten() {
                        let to = bounds.origin + point(px(*x), px(*y));
                        match drawn {
                            0 => path.move_to(to),
                            _ => path.line_to(to),
                        }
                        drawn += 1;
                    }
                    if drawn >= 2
                        && let Ok(path) = path.build()
                    {
                        window.paint_path(path, *colour);
                    }
                }
                for Placed { x, y } in alone(&placed) {
                    let r = chart_marks::LINE + 1.;
                    let dot_bounds = Bounds::new(
                        bounds.origin + point(px(x - r), px(y - r)),
                        size(px(r * 2.), px(r * 2.)),
                    );
                    window.paint_quad(fill(dot_bounds, *colour).corner_radii(px(r)));
                }
            }
        },
    );

    let slices: Vec<_> = (0..labels.len())
        .map(|at| {
            let name = SharedString::from(format!("chart-{key}.{at}"));
            let tooltip = chart_bucket_tooltip(labels, &layout, markers, at);
            let dots: Vec<_> = layout
                .series
                .iter()
                .zip(&colours)
                .filter_map(|(its, &colour)| {
                    let share = (*its.points.get(at)?)?;
                    let y = y_of(share);
                    Some(
                        div()
                            .absolute()
                            .left(relative(0.5))
                            .ml(px(-3.5))
                            .top(px(y - 3.5))
                            .size(px(7.))
                            .rounded_full()
                            .bg(colour)
                            .invisible()
                            .group_hover(name.clone(), |dot| dot.visible()),
                    )
                })
                .collect();
            let guide = div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(0.5))
                .w(px(1.))
                .bg(look.quiet)
                .opacity(0.35)
                .invisible()
                .group_hover(name.clone(), |line| line.visible());
            div()
                .id(name.clone())
                .group(name)
                .relative()
                .flex_1()
                .h_full()
                .when(!tooltip.is_empty(), |slice| {
                    slice.tooltip(ui::tip(tooltip, holes))
                })
                .child(guide)
                .children(dots)
        })
        .collect();

    let y_tick = |text: &str| {
        div()
            .font_family(MONO)
            .text_size(ui::text::FINE)
            .text_color(look.quiet)
            .font_features(ui::even_digits())
            .whitespace_nowrap()
            .child(text.to_owned())
    };
    let y_axis = div()
        .w(px(CHART_Y_AXIS))
        .flex()
        .flex_none()
        .flex_col()
        .justify_between()
        .items_end()
        .child(y_tick(&layout.y_ticks[2]))
        .child(y_tick(&layout.y_ticks[1]))
        .child(y_tick(&layout.y_ticks[0]));

    let plot = div()
        .flex()
        .items_stretch()
        .gap(px(CHART_Y_GAP))
        .px(px(16.))
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(CHART_HEIGHT))
                .child(plot_canvas.absolute().inset_0())
                .child(div().absolute().inset_0().flex().children(slices)),
        )
        .child(y_axis);

    let x_ticks: Vec<_> = layout
        .x_ticks
        .iter()
        .map(|tick| {
            let text = div()
                .font_family(MONO)
                .text_size(ui::text::FINE)
                .text_color(look.quiet)
                .whitespace_nowrap()
                .child(tick.label.clone());
            if tick.position <= 0.08 {
                div()
                    .absolute()
                    .top_0()
                    .left(relative(tick.position))
                    .child(text)
            } else if tick.position >= 0.92 {
                div()
                    .absolute()
                    .top_0()
                    .right(relative(1. - tick.position))
                    .child(text)
            } else {
                div()
                    .absolute()
                    .top_0()
                    .left(relative(tick.position))
                    .w(px(72.))
                    .ml(px(-36.))
                    .flex()
                    .justify_center()
                    .child(text)
            }
        })
        .collect();

    let x_axis = (!x_ticks.is_empty()).then(|| {
        div()
            .pl(px(16.))
            .pr(px(16. + CHART_Y_AXIS + CHART_Y_GAP))
            .child(div().relative().w_full().h(px(16.)).children(x_ticks))
    });

    card(ground)
        .py(px(14.))
        .gap(px(10.))
        .children(header)
        .child(plot)
        .children(x_axis)
        .into_any_element()
}

pub fn number(says: impl Into<SharedString>) -> Div {
    div()
        .text_right()
        .font_features(ui::even_digits())
        .child(says.into())
}

pub fn table(head: &[String], rows: &[Vec<String>], ground: Rgba, cx: &App) -> AnyElement {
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
    let head = line(head)
        .text_size(ui::text::NOTE)
        .text_color(look(cx).quiet);
    let rows = rows.iter().map(|row| line(row));
    card(ground).child(head).children(rows).into_any_element()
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
    let shares = placed(values.iter().copied().map(Some));
    let latest = values.len().saturating_sub(1);
    let bars = shares.into_iter().enumerate().map(|(at, share)| {
        let colour = if at == latest { look.thread } else { look.ring };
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
                    .relative()
                    .w_full()
                    .h(relative(share.unwrap_or_default().max(0.05)))
                    .child(chart_marks::vertical_bar(colour))
                    .child(
                        chart_marks::vertical_bar(look.text)
                            .absolute()
                            .inset_0()
                            .invisible()
                            .group_hover("bar", |bar| bar.visible()),
                    ),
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
                .gap(px(2.))
                .border_b_1()
                .border_color(look.ring)
                .children(bars),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .child(ui::quiet(first.to_owned(), cx).text_size(ui::text::NOTE))
                .child(ui::quiet(last.to_owned(), cx).text_size(ui::text::NOTE)),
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
        .child(div().text_size(ui::text::CONTROL).child(label.to_owned()))
        .child(chart_marks::meter(share, look.quiet, 2, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_dot_fits_at_the_top_and_the_bottom_of_a_trend() {
        let told = [Some(2.), None, Some(4.), Some(0.)].map(|value| Told {
            value,
            says: String::new(),
        });
        let all = on_the_line(&told);
        let ys: Vec<_> = all.iter().map(|it| it.map(|it| it.y)).collect();
        let (top, bottom) = (DOT / 2., f32::from(TREND.height) - DOT / 2.);
        let middle = (top + bottom) / 2.;
        assert_eq!(ys, [Some(middle), None, Some(top), Some(bottom)]);
        assert_eq!(all[0].map(|it| it.x), Some(22.5));
        assert!(on_the_line(&[]).is_empty());
        assert_eq!(alone(&all), [all[0].unwrap()], "a line needs two");
    }

    #[test]
    fn stat_tone_applies_to_value_when_detail_is_empty() {
        let look = AppTheme::from(meh_client::theme::ThemePalette::of(
            meh_client::theme::Theme::default(),
            true,
        ));
        let stat = |detail: &str, tone: Option<Tone>| Stat {
            label: "Status".into(),
            value: "Active".into(),
            detail: detail.into(),
            tone,
        };
        assert_eq!(
            stat_colours(&stat("", Some(Tone::Good)), &look),
            (look.added, look.added)
        );
        assert_eq!(
            stat_colours(&stat("", Some(Tone::Warn)), &look),
            (look.needs_you, look.needs_you)
        );
        assert_eq!(
            stat_colours(&stat("", Some(Tone::Bad)), &look),
            (look.failed, look.failed)
        );
        assert_eq!(
            stat_colours(&stat("", Some(Tone::Unknown)), &look),
            (look.text, look.quiet)
        );
        assert_eq!(
            stat_colours(&stat("", None), &look),
            (look.text, look.quiet)
        );
        assert_eq!(
            stat_colours(&stat("+18%", Some(Tone::Bad)), &look),
            (look.text, look.failed)
        );
    }
}
