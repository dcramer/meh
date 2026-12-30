use crate::motion;
use gpui_kit::*;

pub const STEP: f32 = 4.;
pub const LINE: f32 = 1.2;
const PITCH: f32 = 2.;
const HATCH: f32 = 0.7;
const EDGE: f32 = 1.;
const NARROWEST: f32 = 2.;
const SEGMENT_GAP: f32 = 1.;
const TONES: usize = 6;

type Line = ([f32; 2], [f32; 2]);

#[derive(Clone, Copy, Debug)]
pub struct TimelineSlice {
    pub share: f32,
    pub colour: Rgba,
    pub priority: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TimelineSpan {
    left: f32,
    right: f32,
    colour: Rgba,
    is_active: bool,
}

fn chance(i: f32, j: f32) -> f32 {
    let n = (i * 12.9898 + j * 78.233).sin() * 43_758.547;
    n - n.floor()
}

fn faded(colour: Rgba, alpha: f32) -> Rgba {
    Rgba {
        a: colour.a * alpha,
        ..colour
    }
}

#[derive(Default)]
struct Hatching {
    tones: [Vec<Line>; TONES],
}

impl Hatching {
    fn push(&mut self, from: [f32; 2], to: [f32; 2], alpha: f32) {
        let tone = (alpha * TONES as f32).ceil().clamp(1., TONES as f32) as usize - 1;
        match self.tones[tone].last_mut() {
            Some(last) if last.1 == from => last.1 = to,
            _ => self.tones[tone].push((from, to)),
        }
    }

    fn paint(&self, origin: Point<Pixels>, colour: Rgba, window: &mut Window) {
        for (tone, lines) in self.tones.iter().enumerate() {
            if lines.is_empty() {
                continue;
            }
            let mut path = PathBuilder::stroke(px(HATCH));
            for &([x, y], [u, v]) in lines {
                path.move_to(origin + point(px(x), px(y)));
                path.line_to(origin + point(px(u), px(v)));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, faded(colour, (tone + 1) as f32 / TONES as f32));
            }
        }
    }

    fn paint_in(
        &self,
        bounds: Bounds<Pixels>,
        origin: Point<Pixels>,
        colour: Rgba,
        window: &mut Window,
    ) {
        let bounds = bounds.intersect(&window.content_mask().bounds);
        if !bounds.is_empty() {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                self.paint(origin, colour, window);
            });
        }
    }
}

fn hatch_rect(
    [left, right]: [f32; 2],
    [top, bottom]: [f32; 2],
    mut line: impl FnMut(i32, [f32; 2], [f32; 2]),
) {
    let first = ((left - bottom * 0.5) / PITCH).ceil() as i32;
    let last = ((right - top * 0.5) / PITCH).floor() as i32;
    for index in first..=last {
        let offset = index as f32 * PITCH;
        let from = ((left - offset) * 2.).max(top);
        let to = ((right - offset) * 2.).min(bottom);
        if to > from {
            line(index, [offset + from * 0.5, from], [offset + to * 0.5, to]);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Lit,
    Shaded,
}

fn shade_below(points: &[Option<[f32; 2]>], bottom: f32) -> Hatching {
    let mut hatching = Hatching::default();
    let segments: Vec<_> = points
        .windows(2)
        .filter_map(|pair| Some((pair[0]?, pair[1]?)))
        .filter(|(a, b)| b[0] > a[0])
        .collect();
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return hatching;
    };
    let top = segments
        .iter()
        .fold(bottom, |top, (a, b)| top.min(a[1]).min(b[1]));
    let from = ((first.0[0] - bottom * 0.5) / PITCH).ceil() as i32;
    let to = ((last.1[0] - top * 0.5) / PITCH).floor() as i32;
    let rows = ((bottom - top) / PITCH).ceil() as i32;
    for index in from..=to {
        let roll = chance(index as f32, 1.);
        let mut side = None;
        let mut previous = None;
        for row in 0..=rows {
            let y = (top + row as f32 * PITCH).min(bottom);
            let x = index as f32 * PITCH + y * 0.5;
            let at = segments.partition_point(|(_, b)| b[0] < x);
            let ridge = segments.get(at).filter(|(a, _)| a[0] <= x);
            let ridge = ridge.map(|(a, b)| {
                let y = a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0]);
                (y, (b[1] - a[1]) / (b[0] - a[0]))
            });
            let Some((ridge, slope)) = ridge.filter(|(ridge, _)| *ridge <= y) else {
                side = None;
                previous = None;
                continue;
            };
            let is_steeper_than_hatch = slope >= 2.;
            if is_steeper_than_hatch || (side.is_none() && slope > 0.) {
                side = Some(Side::Shaded);
            }
            let (reach, ink) = match side.get_or_insert(Side::Lit) {
                Side::Shaded => (0.62 + 0.3 * roll, 0.85),
                Side::Lit if index.rem_euclid(3) == 0 => (0.16 + 0.16 * roll, 0.6),
                Side::Lit => (0., 0.),
            };
            let depth = (y - ridge) / (bottom - ridge).max(0.001);
            if depth > reach || ink == 0. {
                previous = None;
                continue;
            }
            if let Some(previous) = previous {
                hatching.push(previous, [x, y], ink * (1. - 0.7 * depth));
            }
            previous = Some([x, y]);
        }
    }
    hatching
}

pub fn shade(
    origin: Point<Pixels>,
    points: &[Option<[f32; 2]>],
    bottom: f32,
    colour: Rgba,
    window: &mut Window,
) {
    shade_below(points, bottom).paint(origin, colour, window);
}

fn rect(origin: Point<Pixels>, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(origin, size(px(width), px(height)))
}

pub fn paint_horizontal_bar_anchored(
    anchor_x: Pixels,
    bounds: Bounds<Pixels>,
    colour: Rgba,
    window: &mut Window,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 0. || h <= 0. {
        return;
    }
    let left = f32::from(bounds.origin.x - anchor_x);
    let is_tall = h >= 12.;
    let mut hatching = Hatching::default();
    hatch_rect([left, left + w], [0., h], |index, a, b| {
        let reach = if is_tall && index.rem_euclid(2) == 0 {
            h * (0.45 + 0.4 * chance(index as f32, 2.))
        } else {
            h
        };
        let end = b[1].min(reach);
        if end > a[1] {
            hatching.push(a, [a[0] + (end - a[1]) * 0.5, end], 0.75);
        }
    });
    hatching.paint_in(bounds, point(anchor_x, bounds.origin.y), colour, window);
    let edge = w.min(EDGE);
    window.paint_quad(fill(rect(bounds.origin, w, h.min(EDGE)), colour));
    window.paint_quad(fill(
        rect(bounds.origin + point(px(w - edge), px(0.)), edge, h),
        colour,
    ));
}

fn paint_vertical_bar(bounds: Bounds<Pixels>, colour: Rgba, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 0. || h <= 0. {
        return;
    }
    let x = f32::from(bounds.origin.x);
    let mut hatching = Hatching::default();
    hatch_rect([x, x + w], [-h, 0.], |index, a, b| {
        let ink = if index.rem_euclid(3) == 0 { 0.6 } else { 1. };
        hatching.push(a, b, ink * (1. - 0.62 * (a[1] + h) / h));
    });
    let origin = point(px(0.), bounds.origin.y + bounds.size.height);
    hatching.paint_in(bounds, origin, colour, window);
    let edge = w.min(EDGE);
    window.paint_quad(fill(rect(bounds.origin, w, h.min(EDGE)), colour));
    window.paint_quad(fill(
        rect(bounds.origin + point(px(w - edge), px(0.)), edge, h),
        faded(colour, 0.9),
    ));
}

fn paint_baseline(bounds: Bounds<Pixels>, colour: Rgba, window: &mut Window) {
    let y = bounds.size.height - px(EDGE);
    window.paint_quad(fill(
        rect(
            bounds.origin + point(px(0.), y),
            f32::from(bounds.size.width),
            EDGE,
        ),
        faded(colour, 0.5),
    ));
}

fn paint_water(anchor_x: Pixels, bounds: Bounds<Pixels>, colour: Rgba, window: &mut Window) {
    let left = f32::from(bounds.origin.x - anchor_x);
    let right = left + f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    let mut hatching = Hatching::default();
    for row in 0..((height - 2.5) / 3.).ceil().max(0.) as i32 {
        let y = 2.5 + row as f32 * 3.;
        let row = row as f32;
        let mut x = -12. * chance(row, 1.);
        let mut at = 0.;
        while x < right {
            let long = 6. + 17. * chance(row, at);
            if x + long > left {
                let alpha = 0.25 + 0.25 * chance(at, row).round();
                hatching.push([x, y], [x + long, y], alpha);
            }
            x += long + 3. + 7. * chance(at, row + 9.);
            at += 1.;
        }
    }
    hatching.paint_in(bounds, point(anchor_x, bounds.origin.y), colour, window);
}

pub fn vertical_bar(colour: Rgba) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint_vertical_bar(bounds, colour, window),
        )
        .size_full(),
    )
}

pub fn horizontal_bar(colour: Rgba) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                paint_horizontal_bar_anchored(bounds.origin.x, bounds, colour, window);
            },
        )
        .size_full(),
    )
}

fn meter_width(width: f32, share: f32) -> f32 {
    if share > 0. {
        (width * share).max(NARROWEST).min(width)
    } else {
        0.
    }
}

fn meter_canvas(share: f32, colour: Rgba) -> Canvas<()> {
    let share = share.clamp(0., 1.);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            paint_baseline(bounds, colour, window);
            let mut level = bounds;
            level.size.width = px(meter_width(f32::from(bounds.size.width), share));
            paint_horizontal_bar_anchored(level.origin.x, level, colour, window);
        },
    )
}

pub fn meter(share: f32, colour: Rgba, rows: usize, cx: &App) -> Div {
    let share = share.clamp(0., 1.);
    let height = rows.max(1) as f32 * STEP;
    let drawn = motion::follow(
        div().size_full(),
        "level",
        share,
        move |slot, share| slot.child(meter_canvas(share, colour).size_full()),
        cx,
    );
    div().w_full().h(px(height)).child(drawn)
}

pub fn meter_static(share: f32, colour: Rgba, rows: usize) -> Div {
    let height = rows.max(1) as f32 * STEP;
    div()
        .w_full()
        .h(px(height))
        .child(meter_canvas(share, colour).size_full())
}

pub fn meter_vertical_static(share: f32, colour: Rgba) -> Div {
    let share = share.clamp(0., 1.);
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let width = f32::from(bounds.size.width);
                let height = f32::from(bounds.size.height);
                let rail = rect(
                    bounds.origin + point(px((width - EDGE).max(0.)), px(0.)),
                    EDGE,
                    height,
                );
                window.paint_quad(fill(rail, faded(colour, 0.5)));
                let level = meter_width(height, share);
                let origin = bounds.origin + point(px(0.), px(height - level));
                paint_vertical_bar(rect(origin, width, level), colour, window);
            },
        )
        .size_full(),
    )
}

fn allocate_timeline_widths(entries: &[(f32, u8, Rgba)], width: f32) -> (f32, Vec<f32>) {
    let active_count = entries.iter().filter(|e| e.1 > 0).count();
    let active_gaps = entries
        .windows(2)
        .filter(|pair| pair[0].1 > 0 && pair[1].1 > 0)
        .count();
    let gap = if active_count as f32 * NARROWEST + active_gaps as f32 * SEGMENT_GAP <= width {
        SEGMENT_GAP
    } else {
        0.
    };
    let available = (width - active_gaps as f32 * gap).max(0.);
    if available <= 0. {
        return (gap, Vec::new());
    }

    let mut priorities: Vec<u8> = entries.iter().map(|e| e.1).collect();
    priorities.sort_unstable();
    priorities.dedup();

    let floors: Vec<f32> = entries
        .iter()
        .map(|&(_, prio, _)| {
            if prio == 0 {
                return 0.;
            }
            let higher = entries.iter().filter(|e| e.1 > prio).count() as f32;
            let same = entries.iter().filter(|e| e.1 == prio).count() as f32;
            if (higher + same) * NARROWEST <= available {
                NARROWEST
            } else {
                let rem = (available - higher * NARROWEST).max(0.);
                (rem / same).min(NARROWEST)
            }
        })
        .collect();

    let mut widths: Vec<f32> = entries
        .iter()
        .zip(&floors)
        .map(|(&(share, _, _), &floor)| (share * available).max(floor))
        .collect();

    let mut excess = widths.iter().sum::<f32>() - available;
    for prio in priorities {
        if excess <= 1e-4 {
            break;
        }
        let spare: f32 = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.1 == prio)
            .map(|(i, _)| (widths[i] - floors[i]).max(0.))
            .sum();
        if spare <= 0. {
            continue;
        }
        let take = excess.min(spare);
        let ratio = take / spare;
        for (i, e) in entries.iter().enumerate() {
            if e.1 == prio {
                widths[i] -= (widths[i] - floors[i]).max(0.) * ratio;
            }
        }
        excess -= take;
    }

    (gap, widths)
}

fn layout_timeline_spans(slices: &[TimelineSlice], width: f32, track: Rgba) -> Vec<TimelineSpan> {
    if !width.is_finite() || width <= 0. {
        return Vec::new();
    }
    let total: f32 = slices
        .iter()
        .filter(|s| s.share.is_finite() && s.share > 0.)
        .map(|s| s.share)
        .sum();
    if !total.is_finite() || total <= 0. {
        return vec![TimelineSpan {
            left: 0.,
            right: width,
            colour: track,
            is_active: false,
        }];
    }
    let mut entries: Vec<(f32, u8, Rgba)> = slices
        .iter()
        .filter_map(|s| {
            (s.share.is_finite() && s.share > 0.).then_some((s.share / total, s.priority, s.colour))
        })
        .collect();
    if entries.is_empty() {
        return vec![TimelineSpan {
            left: 0.,
            right: width,
            colour: track,
            is_active: false,
        }];
    }

    let (mut gap, mut widths) = allocate_timeline_widths(&entries, width);
    if widths.is_empty() {
        return Vec::new();
    }

    let squeezed_track = entries
        .iter()
        .zip(&widths)
        .any(|(&(_, prio, _), &w)| prio == 0 && w <= 1e-4);
    if squeezed_track {
        entries = entries
            .into_iter()
            .zip(&widths)
            .filter_map(|(entry, &w)| (!(entry.1 == 0 && w <= 1e-4)).then_some(entry))
            .collect();
        let remaining_total: f32 = entries.iter().map(|e| e.0).sum();
        if remaining_total > 0. {
            for entry in &mut entries {
                entry.0 /= remaining_total;
            }
        }
        (gap, widths) = allocate_timeline_widths(&entries, width);
        if widths.is_empty() {
            return Vec::new();
        }
    }

    let mut spans = Vec::with_capacity(entries.len());
    let mut cursor = 0.;
    for (i, (&(_, prio, colour), &w)) in entries.iter().zip(&widths).enumerate() {
        if i > 0 && entries[i - 1].1 > 0 && prio > 0 {
            cursor = (cursor + gap).min(width);
        }
        if w <= 1e-4 {
            continue;
        }
        let left = cursor;
        let right = (cursor + w).min(width);
        if right > left {
            spans.push(TimelineSpan {
                left,
                right,
                colour,
                is_active: prio > 0,
            });
        }
        cursor = right;
    }
    spans
}

pub fn timeline(slices: Vec<TimelineSlice>, track: Rgba) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let width = f32::from(bounds.size.width);
                let height = f32::from(bounds.size.height);
                if width <= 0. || height <= 0. {
                    return;
                }
                let spans = layout_timeline_spans(&slices, width, track);
                for span in spans {
                    let rect = Bounds::new(
                        bounds.origin + point(px(span.left), px(0.)),
                        size(px(span.right - span.left), bounds.size.height),
                    );
                    if span.is_active {
                        paint_horizontal_bar_anchored(bounds.origin.x, rect, span.colour, window);
                    } else {
                        paint_water(bounds.origin.x, rect, span.colour, window);
                        paint_baseline(rect, span.colour, window);
                    }
                }
            },
        )
        .size_full(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn shading(points: &[Option<[f32; 2]>]) -> Vec<Line> {
        shade_below(points, 60.).tones.concat()
    }

    fn length(lines: &[Line]) -> f32 {
        lines.iter().map(|(a, b)| b[1] - a[1]).sum()
    }

    #[test]
    fn shading_stays_between_the_line_and_baseline() {
        for end in [0., 20., 40., 56.] {
            let lines = shading(&[Some([3., 20.]), Some([43., end])]);
            assert!(!lines.is_empty());
            for [x, y] in lines.into_iter().flat_map(|(a, b)| [a, b]) {
                assert!((2.999..=43.001).contains(&x));
                assert!(y <= 60. && y >= 20. + (x - 3.) * (end - 20.) / 40. - 0.001);
            }
        }
    }

    #[test]
    fn a_falling_line_is_darker_than_a_rising_one() {
        let rising = shading(&[Some([0., 50.]), Some([60., 10.])]);
        let falling = shading(&[Some([0., 10.]), Some([60., 50.])]);
        assert!(length(&falling) > 3. * length(&rising));
        let spike = shading(&[Some([0., 58.]), Some([10., 2.]), Some([20., 58.])]);
        let (right, left): (Vec<_>, Vec<_>) = spike.iter().partition(|(a, _)| a[0] >= 10.);
        assert!(length(&right) > length(&left));
    }

    #[test]
    fn shading_leaves_gaps_in_the_line_empty() {
        let points = [
            Some([0., 10.]),
            Some([20., 20.]),
            None,
            Some([60., 10.]),
            Some([80., 20.]),
        ];
        let lines = shading(&points);
        assert!(lines.iter().any(|(_, b)| b[0] <= 20.));
        assert!(lines.iter().any(|(a, _)| a[0] >= 60.));
        for [x, _] in lines.into_iter().flat_map(|(a, b)| [a, b]) {
            assert!(!(20.001..59.999).contains(&x));
        }
        assert!(shading(&[Some([0., 10.]), None]).is_empty());
    }

    #[test]
    fn only_empty_meters_have_no_level() {
        assert_eq!(meter_width(120., 0.), 0.);
        assert_eq!(meter_width(120., 0.002), 2.);
        assert_eq!(meter_width(120., 0.5), 60.);
        assert_eq!(meter_width(1., 1.), 1.);
    }

    #[test]
    fn neighbouring_columns_share_the_same_diagonals() {
        let mut ends = Vec::new();
        let mut starts = Vec::new();
        hatch_rect([0., 3.], [-32., 0.], |_, _, b| {
            if b[0] == 3. {
                ends.push(b);
            }
        });
        hatch_rect([3., 6.], [-32., 0.], |_, a, _| {
            if a[0] == 3. {
                starts.push(a);
            }
        });
        assert_eq!(starts, ends);
        assert!(ends.len() >= 7);
    }

    fn colour(v: f32) -> Rgba {
        Rgba {
            r: v,
            g: v,
            b: v,
            a: 1.,
        }
    }

    #[test]
    fn narrow_work_and_waiting_slices_stay_visible_when_downsampled() {
        let track = colour(0.1);
        let work = colour(0.5);
        let amber = colour(0.9);
        for at in 0..66 {
            let mut slices = vec![
                TimelineSlice {
                    share: 1. / 66.,
                    colour: track,
                    priority: 0,
                };
                66
            ];
            slices[at] = TimelineSlice {
                share: 1. / 66.,
                colour: work,
                priority: 1,
            };
            let spans = layout_timeline_spans(&slices, 132., track);
            let shown = spans.iter().find(|s| s.colour == work);
            assert!(shown.is_some(), "work slice {at} vanished");
            let span = shown.unwrap();
            assert!(span.is_active);
            assert!(span.right - span.left >= NARROWEST - 0.01);
        }
        let mut slices = vec![
            TimelineSlice {
                share: 1. / 200.,
                colour: track,
                priority: 0,
            };
            200
        ];
        slices[199] = TimelineSlice {
            share: 1. / 200.,
            colour: amber,
            priority: 2,
        };
        let spans = layout_timeline_spans(&slices, 300., track);
        let last = spans.last().expect("trailing slice");
        assert_eq!(last.colour, amber);
        assert!(last.is_active);
        assert!((last.right - 300.).abs() < 0.01);
        assert!(last.right - last.left >= NARROWEST - 0.01);
    }

    #[test]
    fn tiny_token_segment_stays_visible_with_a_gap() {
        let track = colour(0.1);
        let cache = colour(0.4);
        let input = colour(0.8);
        let slices = vec![
            TimelineSlice {
                share: 0.998,
                colour: cache,
                priority: 1,
            },
            TimelineSlice {
                share: 0.002,
                colour: input,
                priority: 1,
            },
        ];
        let spans = layout_timeline_spans(&slices, 320., track);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].colour, cache);
        assert_eq!(spans[1].colour, input);
        assert!((spans[1].left - spans[0].right - SEGMENT_GAP).abs() < 0.01);
        assert!(spans[1].right - spans[1].left >= NARROWEST - 0.01);
        assert!((spans[1].right - 320.).abs() < 0.01);
    }

    #[test]
    fn squeezed_inactive_slice_still_leaves_gap_between_active_spans() {
        let track = colour(0.1);
        let work = colour(0.5);
        let amber = colour(0.9);
        let slices = vec![
            TimelineSlice {
                share: 0.01,
                colour: work,
                priority: 1,
            },
            TimelineSlice {
                share: 0.0001,
                colour: track,
                priority: 0,
            },
            TimelineSlice {
                share: 0.9899,
                colour: amber,
                priority: 2,
            },
        ];
        let spans = layout_timeline_spans(&slices, 100., track);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].colour, work);
        assert_eq!(spans[1].colour, amber);
        assert!((spans[1].left - spans[0].right - SEGMENT_GAP).abs() < 0.01);
        assert!((spans[1].right - 100.).abs() < 0.01);
    }

    #[test]
    fn non_finite_timeline_inputs_do_not_produce_nan_spans() {
        let track = colour(0.1);
        let work = colour(0.5);
        assert!(layout_timeline_spans(&[], f32::NAN, track).is_empty());
        let slices = vec![
            TimelineSlice {
                share: f32::INFINITY,
                colour: work,
                priority: 1,
            },
            TimelineSlice {
                share: f32::NAN,
                colour: track,
                priority: 0,
            },
        ];
        let spans = layout_timeline_spans(&slices, 100., track);
        assert_eq!(spans.len(), 1);
        assert!(!spans[0].is_active);
        assert_eq!(spans[0].left, 0.);
        assert_eq!(spans[0].right, 100.);
    }
}
