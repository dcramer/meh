use crate::motion;
use gpui_kit::*;

pub const STEP: f32 = 4.;
const CAP: f32 = 2.;
const SEGMENT_GAP: f32 = 1.;
const SHADE_DEPTH: f32 = 76.;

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

fn hatch_strip(
    [left, top]: [f32; 2],
    [right, end]: [f32; 2],
    bottom: f32,
    mut segment: impl FnMut([f32; 2], [f32; 2]),
) {
    if right <= left {
        return;
    }
    let min = left - bottom * 0.5;
    let max = right - top.min(end) * 0.5;
    let slope = (end - top) / (right - left);
    for index in (min / STEP).ceil() as i32..=(max / STEP).floor() as i32 {
        let offset = index as f32 * STEP;
        let mut from = ((left - offset) * 2.).max(top.min(end));
        let mut to = ((right - offset) * 2.).min(bottom);
        let intercept = top + (offset - left) * slope;
        let factor = 1. - slope * 0.5;
        if factor > 0. {
            from = from.max(intercept / factor);
        } else if factor < 0. {
            to = to.min(intercept / factor);
        } else if intercept > 0. {
            continue;
        }
        if to > from {
            segment([offset + from * 0.5, from], [offset + to * 0.5, to]);
        }
    }
}

fn stroke(
    origin: Point<Pixels>,
    lines: &[([f32; 2], [f32; 2])],
    colour: Rgba,
    window: &mut Window,
) {
    if lines.is_empty() {
        return;
    }
    let mut path = PathBuilder::stroke(px(1.15));
    for &([x, y], [u, v]) in lines {
        path.move_to(origin + point(px(x), px(y)));
        path.line_to(origin + point(px(u), px(v)));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

pub fn shade(
    origin: Point<Pixels>,
    points: &[Option<[f32; 2]>],
    bottom: f32,
    colour: Rgba,
    window: &mut Window,
) {
    shade_depth(origin, points, bottom, SHADE_DEPTH, colour, window);
}

pub fn shade_depth(
    origin: Point<Pixels>,
    points: &[Option<[f32; 2]>],
    bottom: f32,
    depth_px: f32,
    colour: Rgba,
    window: &mut Window,
) {
    if depth_px <= 0. {
        return;
    }
    const BANDS: usize = 10;
    let band = depth_px / BANDS as f32;
    let mut bands: [Vec<_>; BANDS] = Default::default();
    for pair in points.windows(2) {
        let [Some(a), Some(b)] = pair else { continue };
        let depth = |[x, y]: [f32; 2]| y - a[1] - (x - a[0]) * (b[1] - a[1]) / (b[0] - a[0]);
        hatch_strip(*a, *b, bottom, |mut start, mut end| {
            if depth(start) > depth(end) {
                std::mem::swap(&mut start, &mut end);
            }
            let low = depth(start);
            let high = depth(end);
            let mut last = start;
            for (i, lines) in bands.iter_mut().enumerate().skip((low / band) as usize) {
                let limit = (i + 1) as f32 * band;
                if high <= limit {
                    lines.push((last, end));
                    break;
                }
                let t = (limit - low) / (high - low);
                let next = std::array::from_fn(|j| start[j] + (end[j] - start[j]) * t);
                lines.push((last, next));
                last = next;
            }
        });
    }
    for (i, lines) in bands.iter().enumerate() {
        let alpha = 0.65 * (1. - (i as f32 + 0.5) / BANDS as f32);
        stroke(
            origin,
            lines,
            Rgba {
                a: colour.a * alpha,
                ..colour
            },
            window,
        );
    }
}

fn stroke_clipped(
    clip_bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    lines: &[([f32; 2], [f32; 2])],
    colour: Rgba,
    window: &mut Window,
) {
    if lines.is_empty() {
        return;
    }
    let clip = clip_bounds.intersect(&window.content_mask().bounds);
    if clip.is_empty() {
        return;
    }
    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
        stroke(origin, lines, colour, window);
    });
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
    let cap_w = w.min(CAP);
    if w > cap_w {
        let left = f32::from(bounds.origin.x - anchor_x);
        let mut lines = Vec::new();
        hatch_strip([left, 0.], [left + w - cap_w, 0.], h, |a, b| {
            lines.push((a, b))
        });
        let body = Bounds::new(bounds.origin, size(px(w - cap_w), bounds.size.height));
        stroke_clipped(
            body,
            point(anchor_x, bounds.origin.y),
            &lines,
            colour,
            window,
        );
    }
    let mut cap = bounds;
    cap.size.width = px(cap_w);
    cap.origin.x += bounds.size.width - cap.size.width;
    window.paint_quad(fill(cap, colour));
}

fn paint_bar(bounds: Bounds<Pixels>, colour: Rgba, vertical: bool, window: &mut Window) {
    if !vertical {
        paint_horizontal_bar_anchored(bounds.origin.x, bounds, colour, window);
        return;
    }
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 0. || h <= 0. {
        return;
    }
    let cap_h = h.min(CAP);
    if h > cap_h {
        let x = f32::from(bounds.origin.x);
        let mut lines = Vec::new();
        hatch_strip([x, -(h - cap_h)], [x + w, -(h - cap_h)], 0., |a, b| {
            lines.push((a, b))
        });
        let body = Bounds::new(
            bounds.origin + point(px(0.), px(cap_h)),
            size(bounds.size.width, px(h - cap_h)),
        );
        stroke_clipped(
            body,
            point(px(0.), bounds.origin.y + bounds.size.height),
            &lines,
            colour,
            window,
        );
    }
    let mut cap = bounds;
    cap.size.height = px(cap_h);
    window.paint_quad(fill(cap, colour));
}

pub fn vertical_bar(colour: Rgba) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint_bar(bounds, colour, true, window),
        )
        .size_full(),
    )
}

pub fn horizontal_bar(colour: Rgba) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint_bar(bounds, colour, false, window),
        )
        .size_full(),
    )
}

fn meter_width(width: f32, share: f32) -> f32 {
    if share > 0. {
        (width * share).max(2.).min(width)
    } else {
        0.
    }
}

fn meter_canvas(share: f32, filled: Rgba, track: Rgba) -> Canvas<()> {
    let share = share.clamp(0., 1.);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let mut level = bounds;
            level.size.width = px(meter_width(f32::from(bounds.size.width), share));
            let mut rest = bounds;
            rest.origin.x += level.size.width;
            rest.size.width -= level.size.width;
            window.paint_quad(fill(rest, track));
            paint_bar(level, filled, false, window);
        },
    )
}

pub fn meter(share: f32, filled: Rgba, track: Rgba, rows: usize, cx: &App) -> Div {
    let share = share.clamp(0., 1.);
    let height = rows.max(1) as f32 * STEP;
    let drawn = motion::follow(
        div().size_full(),
        "level",
        share,
        move |slot, share| slot.child(meter_canvas(share, filled, track).size_full()),
        cx,
    );
    div().w_full().h(px(height)).child(drawn)
}

pub fn meter_static(share: f32, filled: Rgba, track: Rgba, rows: usize) -> Div {
    let height = rows.max(1) as f32 * STEP;
    div()
        .w_full()
        .h(px(height))
        .child(meter_canvas(share, filled, track).size_full())
}

pub fn meter_vertical_static(share: f32, filled: Rgba, track: Rgba) -> Div {
    let share = share.clamp(0., 1.);
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let filled_h = meter_width(f32::from(bounds.size.height), share);
                let rest_h = (f32::from(bounds.size.height) - filled_h).max(0.);
                if rest_h > 0. {
                    let mut rest = bounds;
                    rest.size.height = px(rest_h);
                    window.paint_quad(fill(rest, track));
                }
                if filled_h > 0. {
                    let mut level = bounds;
                    level.origin.y += px(rest_h);
                    level.size.height = px(filled_h);
                    paint_bar(level, filled, true, window);
                }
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
    let gap = if active_count as f32 * CAP + active_gaps as f32 * SEGMENT_GAP <= width {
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
            if (higher + same) * CAP <= available {
                CAP
            } else {
                let rem = (available - higher * CAP).max(0.);
                (rem / same).min(CAP)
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
                        window.paint_quad(fill(rect, span.colour));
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

    #[test]
    fn hatching_stays_between_the_line_and_baseline() {
        for end in [0., 20., 40., 56.] {
            let mut count = 0;
            hatch_strip([3., 20.], [13., end], 60., |a, b| {
                count += 1;
                for [x, y] in [a, b] {
                    assert!((2.999..=13.001).contains(&x));
                    assert!(y <= 60. && y >= 20. + (x - 3.) * (end - 20.) / 10. - 0.001);
                }
                assert!((b[1] - a[1] - 2. * (b[0] - a[0])).abs() < 0.001);
            });
            assert!(count > 0);
        }
    }

    #[test]
    fn only_empty_meters_lose_the_cap() {
        assert_eq!(meter_width(120., 0.), 0.);
        assert_eq!(meter_width(120., 0.002), 2.);
        assert_eq!(meter_width(120., 0.5), 60.);
        assert_eq!(meter_width(1., 1.), 1.);
    }

    #[test]
    fn neighbouring_columns_share_the_same_diagonals() {
        let mut ends = Vec::new();
        let mut starts = Vec::new();
        hatch_strip([0., -32.], [3., -32.], 0., |_, b| ends.push(b));
        hatch_strip([3., -32.], [6., -32.], 0., |a, _| {
            if a[0] == 3. {
                starts.push(a);
            }
        });
        assert_eq!(starts, ends);
        assert_eq!(ends.len(), 4);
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
            assert!(span.right - span.left >= CAP - 0.01);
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
        assert!(last.right - last.left >= CAP - 0.01);
    }

    #[test]
    fn tiny_token_segment_claims_a_cap_with_a_gap() {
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
        assert!(spans[1].right - spans[1].left >= CAP - 0.01);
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
