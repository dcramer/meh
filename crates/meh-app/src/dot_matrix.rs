use crate::motion;
use gpui_kit::*;

pub const STEP: f32 = 4.;
pub const DOT: f32 = 2.6;

#[derive(Clone, Copy, Debug)]
pub struct TimelineSlice {
    pub share: f32,
    pub colour: Rgba,
    pub priority: u8,
}

fn dot_grid(
    bounds: Bounds<Pixels>,
    align_left: bool,
    align_bottom: bool,
) -> Option<(f32, f32, f32, usize, usize)> {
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
    let grid_w = (cols as f32 - 1.) * STEP + d;
    let grid_h = (rows as f32 - 1.) * STEP + d;
    let ox = if align_left {
        f32::from(bounds.origin.x)
    } else {
        f32::from(bounds.origin.x) + ((w - grid_w) * 0.5).max(0.)
    };
    let oy = if align_bottom {
        f32::from(bounds.origin.y) + (h - grid_h).max(0.)
    } else {
        f32::from(bounds.origin.y) + ((h - grid_h) * 0.5).max(0.)
    };
    Some((ox, oy, d, cols, rows))
}

fn paint_dots(
    bounds: Bounds<Pixels>,
    colour: Rgba,
    align_left: bool,
    align_bottom: bool,
    window: &mut Window,
) {
    let Some((ox, oy, d, cols, rows)) = dot_grid(bounds, align_left, align_bottom) else {
        return;
    };
    let radius = px(d / 2.);
    for row in 0..rows {
        let y = oy + row as f32 * STEP;
        for col in 0..cols {
            let x = ox + col as f32 * STEP;
            let dot = Bounds::new(point(px(x), px(y)), size(px(d), px(d)));
            window.paint_quad(fill(dot, colour).corner_radii(radius));
        }
    }
}

pub fn vertical_bar(colour: Rgba) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint_dots(bounds, colour, false, true, window),
        )
        .size_full(),
    )
}

pub fn horizontal_bar(colour: Rgba) -> Div {
    div().size_full().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| paint_dots(bounds, colour, true, false, window),
        )
        .size_full(),
    )
}

fn meter_canvas(share: f32, filled: Rgba, track: Rgba) -> Canvas<()> {
    let share = share.clamp(0., 1.);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let Some((ox, oy, d, cols, grid_rows)) = dot_grid(bounds, true, false) else {
                return;
            };
            let filled_cols = if share <= 0. {
                0
            } else {
                (share * cols as f32).round().max(1.) as usize
            };
            let radius = px(d / 2.);
            for row in 0..grid_rows {
                let y = oy + row as f32 * STEP;
                for col in 0..cols {
                    let x = ox + col as f32 * STEP;
                    let colour = if col < filled_cols { filled } else { track };
                    let dot = Bounds::new(point(px(x), px(y)), size(px(d), px(d)));
                    window.paint_quad(fill(dot, colour).corner_radii(radius));
                }
            }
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
                let Some((ox, oy, d, cols, rows)) = dot_grid(bounds, true, false) else {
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
