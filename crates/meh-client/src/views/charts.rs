use meh_proto::ui::{ChartMarker, ChartSeries, ChartUnit, Point, RowTiming, Tone};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimingBar {
    pub left: f32,
    pub width: f32,
}

pub fn waterfall_bar(timing: &RowTiming, total_ms: f64) -> Option<TimingBar> {
    if !total_ms.is_finite() || total_ms <= 0.0 {
        return None;
    }
    if !timing.start_ms.is_finite() || !timing.duration_ms.is_finite() {
        return None;
    }
    let start = timing.start_ms.max(0.0);
    let duration = timing.duration_ms.max(0.0);
    let left = (start / total_ms).clamp(0.0, 1.0);
    let end = ((start + duration) / total_ms).clamp(left, 1.0);
    let width = (end - left).clamp(0.0, 1.0 - left);
    Some(TimingBar {
        left: left as f32,
        width: width as f32,
    })
}

pub fn waterfall_ticks(total_ms: f64) -> [String; 5] {
    let total = if total_ms.is_finite() && total_ms > 0.0 {
        total_ms
    } else {
        0.0
    };
    let mid = |fraction: f64| {
        let value = total * fraction;
        if total >= 1000.0 && (1.0..1000.0).contains(&value) {
            format!("{}", value.round() as u64)
        } else {
            format_chart_value(value, Some(ChartUnit::Ms))
        }
    };
    [
        "0 ms".to_owned(),
        mid(0.25),
        mid(0.50),
        mid(0.75),
        format_chart_value(total, Some(ChartUnit::Ms)),
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartSeriesLayout {
    pub label: String,
    pub tone: Option<Tone>,
    pub points: Vec<Option<f32>>,
    pub values: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartXTick {
    pub index: usize,
    pub position: f32,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChartLayout {
    pub ceiling: f64,
    pub y_ticks: [String; 3],
    pub x_ticks: Vec<ChartXTick>,
    pub series: Vec<ChartSeriesLayout>,
    pub last: usize,
}

pub fn placed(values: impl IntoIterator<Item = Option<f64>>) -> Vec<Option<f32>> {
    let values: Vec<_> = values.into_iter().collect();
    let most = values.iter().copied().flatten().fold(0., f64::max);
    let most = most.max(f64::MIN_POSITIVE);
    let place = |value: Option<f64>| Some((value? / most).clamp(0., 1.) as f32);
    values.into_iter().map(place).collect()
}

pub fn last_said(trend: &[Point]) -> usize {
    let last = trend.iter().rposition(|point| point.value.is_some());
    last.unwrap_or(trend.len().saturating_sub(1))
}

fn trim_zeros(formatted: String) -> String {
    if !formatted.contains('.') {
        return formatted;
    }
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    trimmed.to_owned()
}

fn trim_decimal(value: f64) -> String {
    trim_zeros(format!("{value:.1}"))
}

fn format_small(value: f64) -> String {
    if value < 0.0001 {
        return format!("{value:.2e}");
    }
    if value < 0.01 {
        return trim_zeros(format!("{value:.4}"));
    }
    if value < 1.0 {
        return trim_zeros(format!("{value:.3}"));
    }
    trim_zeros(format!("{value:.2}"))
}

fn format_compact(value: f64) -> String {
    if value >= 1e12 {
        return format!("{value:.1e}");
    }
    if value >= 1_000_000_000.0 {
        return format!("{}B", trim_decimal(value / 1_000_000_000.0));
    }
    if value >= 1_000_000.0 {
        return format!("{}M", trim_decimal(value / 1_000_000.0));
    }
    if value >= 1_000.0 {
        return format!("{}k", trim_decimal(value / 1_000.0));
    }
    if value < 1.0 || (value < 10.0 && (value.round() - value).abs() > 1e-9) {
        return format_small(value);
    }
    format!("{}", value.round() as u64)
}

pub fn nice_ceiling(max_value: f64, unit: Option<ChartUnit>) -> f64 {
    if !max_value.is_finite() || max_value <= 0.0 {
        return 2.0;
    }
    let exp = max_value.log10().floor();
    let base = 10_f64.powf(exp);
    if !base.is_finite() || base <= 0.0 {
        return max_value;
    }
    let frac = max_value / base;
    let nice = if frac <= 1.0 {
        1.0
    } else if frac <= 2.0 {
        2.0
    } else if frac <= 2.5 {
        2.5
    } else if frac <= 5.0 {
        5.0
    } else {
        10.0
    };
    let ceiling = nice * base;
    if !ceiling.is_finite() || ceiling < max_value {
        return max_value;
    }
    if matches!(unit, Some(ChartUnit::Percent)) && max_value <= 100.0 && ceiling > 100.0 {
        return 100.0;
    }
    ceiling
}

pub fn format_chart_value(value: f64, unit: Option<ChartUnit>) -> String {
    let value = if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    };
    match unit {
        Some(ChartUnit::Ms) => {
            if value == 0.0 {
                "0 ms".to_owned()
            } else if value >= 1e12 {
                format!("{:.1e} s", value / 1000.0)
            } else if value >= 1000.0 {
                format!("{} s", trim_decimal(value / 1000.0))
            } else if value < 1.0 || (value < 10.0 && (value.round() - value).abs() > 1e-9) {
                format!("{} ms", format_small(value))
            } else {
                format!("{} ms", value.round() as u64)
            }
        }
        Some(ChartUnit::Percent) => {
            if value == 0.0 {
                "0%".to_owned()
            } else if value >= 1e12 {
                format!("{value:.1e}%")
            } else if value < 1.0 || (value < 10.0 && (value.round() - value).abs() > 1e-9) {
                format!("{}%", format_small(value))
            } else {
                format!("{}%", value.round() as u64)
            }
        }
        Some(ChartUnit::Usd) => {
            if value == 0.0 {
                "$0".to_owned()
            } else if value >= 1_000.0 {
                format!("${}", format_compact(value))
            } else if value < 0.01 {
                format!("${}", format_small(value))
            } else if (value.round() - value).abs() > 0.005 {
                format!("${value:.2}")
            } else {
                format!("${}", value.round() as u64)
            }
        }
        Some(ChartUnit::Count | ChartUnit::Unknown) | None => {
            if value == 0.0 {
                "0".to_owned()
            } else {
                format_compact(value)
            }
        }
    }
}

pub fn x_tick_indices(len: usize) -> Vec<usize> {
    if len == 0 {
        return vec![];
    }
    if len <= 5 {
        return (0..len).collect();
    }
    (0..5).map(|i| (i * (len - 1) + 2) / 4).collect()
}

pub fn x_ticks(labels: &[String]) -> Vec<ChartXTick> {
    let count = labels.len();
    if count == 0 {
        return vec![];
    }
    x_tick_indices(count)
        .into_iter()
        .map(|index| ChartXTick {
            index,
            position: (index as f32 + 0.5) / count as f32,
            label: labels[index].clone(),
        })
        .collect()
}

pub fn chart_layout(
    labels: &[String],
    series: &[ChartSeries],
    unit: Option<ChartUnit>,
) -> ChartLayout {
    let max_value = series
        .iter()
        .flat_map(|its| its.values.iter().copied().flatten())
        .filter(|value| value.is_finite() && *value >= 0.0)
        .fold(0.0_f64, f64::max);
    let ceiling = nice_ceiling(max_value, unit);
    let y_ticks = [
        format_chart_value(0.0, unit),
        format_chart_value(ceiling / 2.0, unit),
        format_chart_value(ceiling, unit),
    ];
    let x_ticks = x_ticks(labels);
    let series_layout: Vec<_> = series
        .iter()
        .map(|its| {
            let points = its
                .values
                .iter()
                .map(|value| {
                    let value = (*value)?;
                    if !value.is_finite() {
                        return None;
                    }
                    Some((value.max(0.0) / ceiling).clamp(0.0, 1.0) as f32)
                })
                .collect();
            let values = its
                .values
                .iter()
                .map(|value| match value.filter(|value| value.is_finite()) {
                    Some(value) => format_chart_value(value, unit),
                    None => "–".to_owned(),
                })
                .collect();
            ChartSeriesLayout {
                label: its.label.clone(),
                tone: its.tone,
                points,
                values,
            }
        })
        .collect();
    let last = (0..labels.len())
        .rev()
        .find(|&at| {
            series_layout
                .iter()
                .any(|its| its.points.get(at).is_some_and(Option::is_some))
        })
        .unwrap_or(labels.len().saturating_sub(1));
    ChartLayout {
        ceiling,
        y_ticks,
        x_ticks,
        series: series_layout,
        last,
    }
}

pub fn chart_bucket_tooltip(
    labels: &[String],
    layout: &ChartLayout,
    markers: &[ChartMarker],
    at: usize,
) -> String {
    let mut lines = Vec::new();
    if let Some(bucket) = labels.get(at)
        && !bucket.is_empty()
    {
        lines.push(bucket.clone());
    }
    for its in &layout.series {
        if let Some(value) = its.values.get(at) {
            if its.label.is_empty() {
                lines.push(value.clone());
            } else {
                lines.push(format!("{}: {value}", its.label));
            }
        }
    }
    for marker in markers.iter().filter(|marker| marker.at == at) {
        if marker.detail.is_empty() {
            lines.push(marker.label.clone());
        } else {
            lines.push(format!("{} — {}", marker.label, marker.detail));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_starts_from_zero_and_leaves_a_gap_where_nothing_was() {
        let all = [Some(2.), None, Some(4.), Some(0.)];
        assert_eq!(placed(all), [Some(0.5), None, Some(1.), Some(0.)]);
        assert_eq!(placed([Some(0.), Some(-1.)]), [Some(0.), Some(0.)]);
        assert!(placed([]).is_empty());
    }

    #[test]
    fn the_last_one_with_a_value_is_what_it_says_first() {
        let trend = |all: &[Option<f64>]| -> Vec<Point> {
            let all = all.iter().map(|&value| Point {
                value,
                says: String::new(),
            });
            all.collect()
        };
        assert_eq!(last_said(&trend(&[Some(1.), Some(2.), None])), 1);
        assert_eq!(last_said(&trend(&[None, None])), 1);
        assert_eq!(last_said(&[]), 0);
    }

    #[test]
    fn chart_layout_picks_nice_ceiling_ticks_and_normalized_points() {
        let labels: Vec<String> = (0..12).map(|i| format!("{i:02}:00")).collect();
        let series = vec![
            ChartSeries {
                label: "p95".into(),
                values: vec![
                    Some(120.0),
                    Some(180.0),
                    None,
                    Some(340.0),
                    Some(210.0),
                    Some(190.0),
                    Some(160.0),
                    Some(250.0),
                    Some(410.0),
                    Some(380.0),
                    Some(290.0),
                    None,
                ],
                tone: Some(Tone::Warn),
            },
            ChartSeries {
                label: "p50".into(),
                values: vec![
                    Some(40.0),
                    Some(50.0),
                    Some(45.0),
                    Some(60.0),
                    Some(55.0),
                    Some(48.0),
                    Some(42.0),
                    Some(52.0),
                    Some(70.0),
                    Some(64.0),
                    Some(58.0),
                    None,
                ],
                tone: None,
            },
        ];
        let layout = chart_layout(&labels, &series, Some(ChartUnit::Ms));
        assert_eq!(layout.ceiling, 500.0);
        assert_eq!(layout.y_ticks, ["0 ms", "250 ms", "500 ms"]);
        let indices: Vec<_> = layout.x_ticks.iter().map(|t| t.index).collect();
        assert_eq!(indices, [0, 3, 6, 8, 11]);
        assert!((layout.x_ticks[0].position - 0.5 / 12.0).abs() < 1e-6);
        assert!((layout.x_ticks[4].position - 11.5 / 12.0).abs() < 1e-6);
        assert_eq!(layout.last, 10);
        assert_eq!(layout.series[0].points[2], None);
        assert_eq!(layout.series[0].points[8], Some(0.82));
        assert_eq!(layout.series[0].values[2], "–");
        assert_eq!(layout.series[0].values[8], "410 ms");

        let markers = vec![ChartMarker {
            at: 8,
            label: "v2.4".into(),
            detail: "Deployed".into(),
        }];
        assert_eq!(
            chart_bucket_tooltip(&labels, &layout, &markers, 8),
            "08:00\np95: 410 ms\np50: 70 ms\nv2.4 — Deployed"
        );
    }

    #[test]
    fn chart_layout_handles_zero_and_all_units() {
        assert_eq!(format_chart_value(1450.0, Some(ChartUnit::Ms)), "1.4 s");
        assert_eq!(format_chart_value(2000.0, Some(ChartUnit::Ms)), "2 s");
        assert_eq!(format_chart_value(2.5, Some(ChartUnit::Percent)), "2.5%");
        assert_eq!(format_chart_value(99.0, Some(ChartUnit::Percent)), "99%");
        assert_eq!(format_chart_value(12.5, Some(ChartUnit::Usd)), "$12.50");
        assert_eq!(format_chart_value(1500.0, Some(ChartUnit::Usd)), "$1.5k");
        assert_eq!(format_chart_value(2500.0, Some(ChartUnit::Count)), "2.5k");
        assert_eq!(nice_ceiling(0.0, Some(ChartUnit::Count)), 2.0);
        assert_eq!(nice_ceiling(92.0, Some(ChartUnit::Percent)), 100.0);
        assert_eq!(x_tick_indices(3), [0, 1, 2]);
        assert_eq!(x_tick_indices(24), [0, 6, 12, 17, 23]);
    }

    #[test]
    fn chart_layout_handles_tiny_percent_huge_values_and_x_tick_positions() {
        let small = chart_layout(
            &["a".into(), "b".into()],
            &[ChartSeries {
                label: "err".into(),
                values: vec![Some(0.01), Some(0.02)],
                tone: None,
            }],
            Some(ChartUnit::Percent),
        );
        assert_eq!(small.y_ticks, ["0%", "0.01%", "0.02%"]);
        assert_eq!(small.series[0].values, ["0.01%", "0.02%"]);
        assert!((small.x_ticks[0].position - 0.25).abs() < 1e-6);
        assert!((small.x_ticks[1].position - 0.75).abs() < 1e-6);

        let tiny = chart_layout(
            &["a".into(), "b".into()],
            &[ChartSeries {
                label: "err".into(),
                values: vec![Some(1e-10), Some(2e-10)],
                tone: None,
            }],
            Some(ChartUnit::Percent),
        );
        assert_ne!(tiny.y_ticks[1], "0%");
        assert_ne!(tiny.y_ticks[2], "0%");
        assert_ne!(tiny.series[0].values[0], "0%");
        assert_ne!(tiny.series[0].values[1], "0%");

        let huge = chart_layout(
            &["a".into(), "b".into()],
            &[ChartSeries {
                label: "big".into(),
                values: vec![Some(7.5e307), Some(1.5e308)],
                tone: None,
            }],
            Some(ChartUnit::Count),
        );
        assert!(huge.ceiling.is_finite() && huge.ceiling >= 1.5e308);
        assert_eq!(huge.series[0].points[0], Some(0.5));
        assert_eq!(huge.series[0].points[1], Some(1.0));

        let labels6: Vec<String> = (0..6).map(|i| format!("{i}")).collect();
        let ticks6 = x_ticks(&labels6);
        assert_eq!(
            ticks6.iter().map(|t| t.index).collect::<Vec<_>>(),
            [0, 1, 3, 4, 5]
        );
        assert!((ticks6[0].position - 0.5 / 6.0).abs() < 1e-6);
        assert!((ticks6[2].position - 3.5 / 6.0).abs() < 1e-6);
        assert!((ticks6[4].position - 5.5 / 6.0).abs() < 1e-6);

        let labels42: Vec<String> = (0..42).map(|i| format!("{i}")).collect();
        let ticks42 = x_ticks(&labels42);
        assert_eq!(ticks42.len(), 5);
        assert_eq!(ticks42[0].index, 0);
        assert_eq!(ticks42[4].index, 41);
        assert!((ticks42[0].position - 0.5 / 42.0).abs() < 1e-6);
        assert!((ticks42[4].position - 41.5 / 42.0).abs() < 1e-6);
    }

    #[test]
    fn waterfall_bar_clamps_clock_skew_and_zero_duration() {
        let bar = waterfall_bar(
            &RowTiming {
                start_ms: 280.0,
                duration_ms: 840.0,
            },
            1200.0,
        )
        .unwrap();
        assert!((bar.left - (280.0 / 1200.0) as f32).abs() < 1e-6);
        assert!((bar.width - 0.7).abs() < 1e-6);

        let skewed_end = waterfall_bar(
            &RowTiming {
                start_ms: 800.0,
                duration_ms: 600.0,
            },
            1000.0,
        )
        .unwrap();
        assert!((skewed_end.left - 0.8).abs() < 1e-6);
        assert!((skewed_end.width - 0.2).abs() < 1e-6);
        assert!(skewed_end.left + skewed_end.width <= 1.0 + 1e-6);

        let skewed_start = waterfall_bar(
            &RowTiming {
                start_ms: 1400.0,
                duration_ms: 100.0,
            },
            1000.0,
        )
        .unwrap();
        assert_eq!(skewed_start.left, 1.0);
        assert_eq!(skewed_start.width, 0.0);

        let zero_dur = waterfall_bar(
            &RowTiming {
                start_ms: 250.0,
                duration_ms: 0.0,
            },
            1000.0,
        )
        .unwrap();
        assert_eq!(zero_dur.left, 0.25);
        assert_eq!(zero_dur.width, 0.0);

        assert!(
            waterfall_bar(
                &RowTiming {
                    start_ms: 0.0,
                    duration_ms: 10.0,
                },
                0.0
            )
            .is_none()
        );
        assert!(
            waterfall_bar(
                &RowTiming {
                    start_ms: f64::NAN,
                    duration_ms: 10.0,
                },
                100.0
            )
            .is_none()
        );

        assert_eq!(
            waterfall_ticks(1200.0),
            ["0 ms", "300", "600", "900", "1.2 s"]
        );
        assert_eq!(
            waterfall_ticks(400.0),
            ["0 ms", "100 ms", "200 ms", "300 ms", "400 ms"]
        );
    }
}
