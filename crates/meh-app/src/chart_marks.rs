use crate::motion;
use gpui_kit::*;

pub const STEP: f32 = 4.;
const DOT: f32 = 2.6;

#[derive(Clone, Copy, Debug)]
pub struct TimelineSlice {
    pub share: f32,
    pub colour: Rgba,
    pub priority: u8,
}

fn dot_grid(bounds: Bounds<Pixels>) -> Option<(f32, f32, f32, usize, usize)> {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let d = w.min(h).min(DOT);
    if d < 1. {
        return None;
    }
    let cols = if w < STEP {
        1
    } else {
        ((w + (STEP - d)) / STEP).floor().max(1.) as usize
    };
    let rows = if h < STEP {
        1
    } else {
        ((h + (STEP - d)) / STEP).floor().max(1.) as usize
    };
    let grid_h = (rows as f32 - 1.) * STEP + d;
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y) + ((h - grid_h) * 0.5).max(0.);
    Some((ox, oy, d, cols, rows))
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
    const BANDS: usize = 10;
    const BAND: f32 = 76. / BANDS as f32;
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
            for (i, lines) in bands.iter_mut().enumerate().skip((low / BAND) as usize) {
                let limit = (i + 1) as f32 * BAND;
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

fn paint_bar(bounds: Bounds<Pixels>, colour: Rgba, vertical: bool, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 0. || h <= 0. {
        return;
    }
    let mut lines = Vec::new();
    let origin = if vertical {
        let x = f32::from(bounds.origin.x);
        hatch_strip([x, -h], [x + w, -h], 0., |a, b| lines.push((a, b)));
        point(px(0.), bounds.origin.y + bounds.size.height)
    } else {
        hatch_strip([0., 0.], [w, 0.], h, |a, b| lines.push((a, b)));
        bounds.origin
    };
    stroke(origin, &lines, colour, window);
    let mut cap = bounds;
    if vertical {
        cap.size.height = px(h.min(2.));
    } else {
        cap.size.width = px(w.min(2.));
        cap.origin.x += bounds.size.width - cap.size.width;
    }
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

fn assign_timeline_columns(slices: &[TimelineSlice], cols: usize, track: Rgba) -> Vec<Rgba> {
    if cols == 0 {
        return Vec::new();
    }
    let total: f32 = slices.iter().map(|s| s.share.max(0.)).sum();
    if total <= 0. {
        return vec![track; cols];
    }
    let mut intervals: Vec<(f32, f32, usize, TimelineSlice)> = Vec::with_capacity(slices.len());
    let mut cursor = 0.;
    for (idx, &slice) in slices.iter().enumerate() {
        let width = slice.share.max(0.) / total;
        if width <= 0. {
            continue;
        }
        let next = (cursor + width).min(1.);
        intervals.push((cursor, next, idx, slice));
        cursor = next;
    }

    let mut owner: Vec<Option<usize>> = vec![None; cols];
    let mut priority: Vec<u8> = vec![0; cols];
    let mut colours: Vec<Rgba> = vec![track; cols];
    let inv_cols = 1. / cols as f32;

    for col in 0..cols {
        let c0 = col as f32 * inv_cols;
        let c1 = (col + 1) as f32 * inv_cols;
        let mut best: Option<(u8, f32, usize, Rgba)> = None;
        for &(s0, s1, idx, slice) in &intervals {
            if s1 <= c0 {
                continue;
            }
            if s0 >= c1 {
                break;
            }
            let overlap = s1.min(c1) - s0.max(c0);
            if overlap <= 0. {
                continue;
            }
            let better = match best {
                None => true,
                Some((best_prio, best_overlap, _, _)) => {
                    slice.priority > best_prio
                        || (slice.priority == best_prio && overlap > best_overlap)
                }
            };
            if better {
                best = Some((slice.priority, overlap, idx, slice.colour));
            }
        }
        if let Some((prio, _, idx, colour)) = best {
            owner[col] = Some(idx);
            priority[col] = prio;
            colours[col] = colour;
        }
    }

    let active_count = intervals
        .iter()
        .filter(|(_, _, _, s)| s.priority > 0)
        .count();
    if active_count <= cols {
        let mut counts = vec![0usize; slices.len()];
        for idx in owner.iter().flatten() {
            counts[*idx] += 1;
        }
        for &(s0, s1, idx, slice) in &intervals {
            if slice.priority == 0 || counts[idx] > 0 {
                continue;
            }
            let center = (((s0 + s1) * 0.5) * cols as f32)
                .floor()
                .clamp(0., (cols - 1) as f32) as usize;
            let chosen = (0..cols)
                .filter(|&col| {
                    if priority[col] > slice.priority {
                        return false;
                    }
                    match owner[col] {
                        None => true,
                        Some(other) => priority[col] < slice.priority || counts[other] > 1,
                    }
                })
                .min_by_key(|&col| col.abs_diff(center));
            if let Some(col) = chosen {
                if let Some(prev) = owner[col] {
                    counts[prev] = counts[prev].saturating_sub(1);
                }
                owner[col] = Some(idx);
                priority[col] = slice.priority;
                colours[col] = slice.colour;
                counts[idx] += 1;
            }
        }
    }

    colours
}

pub fn timeline(slices: Vec<TimelineSlice>, track: Rgba) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let Some((ox, oy, d, cols, rows)) = dot_grid(bounds) else {
                    return;
                };
                let column_colours = assign_timeline_columns(&slices, cols, track);
                let radius = px(d / 2.);
                for (col, colour) in column_colours.into_iter().enumerate() {
                    let x = ox + col as f32 * STEP;
                    for row in 0..rows {
                        let y = oy + row as f32 * STEP;
                        let dot = Bounds::new(point(px(x), px(y)), size(px(d), px(d)));
                        window.paint_quad(fill(dot, colour).corner_radii(radius));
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
            let cols = assign_timeline_columns(&slices, 33, track);
            assert!(cols.contains(&work), "work slice {at} vanished");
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
        let cols = assign_timeline_columns(&slices, 75, track);
        assert_eq!(cols.last(), Some(&amber));
    }

    #[test]
    fn tiny_token_segment_claims_a_column() {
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
        let cols = assign_timeline_columns(&slices, 80, track);
        assert!(cols.contains(&input));
        assert!(cols.contains(&cache));
    }
}
