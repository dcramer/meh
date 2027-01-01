use crate::{
    landscape::{Landscape, NewThreadHorizon, Scenery},
    mascot::Eyes,
    mascot_renderer::{FINE, MascotRenderer, Sky},
    theme::{AppTheme, look, mix},
    ui,
};
use gpui_kit::*;
use std::{cell::RefCell, rc::Rc};

const HORIZON_HEIGHT: f32 = 144.;
const STAR_CELL: f32 = 24.;

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn unit(seed: u32) -> f32 {
    (hash_u32(seed) & 0x00ff_ffff) as f32 / 16_777_216.
}

#[derive(Default)]
struct Kept {
    scenery: Option<Scenery>,
    light: Option<MascotRenderer>,
}

#[derive(Clone, Default)]
pub struct Horizon(Rc<RefCell<Kept>>);

pub fn render_stars(look: AppTheme) -> AnyElement {
    if !look.dark {
        return Empty.into_any_element();
    }
    let ink = look.text;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if w <= 0. || h <= 0. {
                return;
            }
            let cols = (w / STAR_CELL).ceil() as u32;
            let rows = (h / STAR_CELL).ceil() as u32;
            for row in 0..rows {
                let base_y = row as f32 * STAR_CELL;
                for col in 0..cols {
                    let seed = row.wrapping_mul(73_856_093) ^ col.wrapping_mul(19_349_663);
                    let jx = unit(seed ^ 0x1357_9bdf);
                    let jy = unit(seed ^ 0x2468_ace0);
                    let x = col as f32 * STAR_CELL + jx * (STAR_CELL - 2.);
                    let y = base_y + jy * (STAR_CELL - 2.);
                    let y_ratio = (y / h).clamp(0., 1.);
                    let bottom_pull = y_ratio * y_ratio;
                    if unit(seed ^ 0x9e37_79b9) > 0.26 + 0.56 * bottom_pull {
                        continue;
                    }
                    let size_roll = unit(seed ^ 0x517c_c1b7);
                    let diameter = if size_roll > 0.88 {
                        1.8
                    } else if size_roll > 0.45 {
                        1.3
                    } else {
                        1.0
                    };
                    let brightness = unit(seed ^ 0x6a09_e667);
                    let alpha = (0.06 + 0.14 * bottom_pull) * (0.65 + 0.6 * brightness);
                    let colour = Rgba {
                        a: alpha.min(0.32),
                        ..ink
                    };
                    let origin = bounds.origin + point(px(x), px(y));
                    let quad = Bounds::new(origin, size(px(diameter), px(diameter)));
                    window.paint_quad(fill(quad, colour).corner_radii(px(diameter / 2.)));
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

impl Horizon {
    pub fn render(&self, needs_you: bool, is_new_thread: bool, cx: &App) -> AnyElement {
        let look = look(cx);
        let kept = self.0.clone();
        let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
            let kept = &mut *kept.borrow_mut();
            let continues = is_new_thread && continue_new_thread(kept, bounds, &look, window);
            if !continues {
                paint_own(kept, needs_you, bounds, &look, window);
            }
        };
        div()
            .id("sidebar-horizon")
            .flex_none()
            .mr(px(ui::OUTLINE))
            .h(px(HORIZON_HEIGHT))
            .overflow_hidden()
            .child(canvas(|_, _, _| (), paint).size_full())
            .into_any_element()
    }
}

fn continue_new_thread(
    kept: &mut Kept,
    bounds: Bounds<Pixels>,
    look: &AppTheme,
    window: &mut Window,
) -> bool {
    let viewport = window.viewport_size();
    let pane = Bounds::from_corners(
        point(bounds.right() + px(ui::OUTLINE), px(0.)),
        point(viewport.width, viewport.height),
    );
    let Some(horizon) = NewThreadHorizon::within(pane, viewport, look.dark) else {
        return false;
    };
    let sky = Sky {
        ground: look.rail,
        ink: mix(look.rail, look.text, 0.22),
    };
    let scenery = Scenery::keep(
        &mut kept.scenery,
        horizon.landscape(sky, [0., bounds.right().into()]),
        window,
    );
    scenery.behind_light.paint_paths([0.; 2], window);
    scenery.before_light.paint_picture([0.; 2], window);
    true
}

fn paint_own(
    kept: &mut Kept,
    needs_you: bool,
    bounds: Bounds<Pixels>,
    look: &AppTheme,
    window: &mut Window,
) {
    let size = [bounds.size.width, bounds.size.height].map(f32::from);
    let [width, height] = size;
    if width < 100. || height < 80. {
        return;
    }
    let is_moon = look.dark;
    let sky = Sky {
        ground: look.rail,
        ink: mix(look.rail, look.text, if is_moon { 0.60 } else { 0.56 }),
    };
    let radius = if is_moon { 38. } else { 29. };
    let (eyes, up) = if needs_you {
        let awake = Eyes {
            gaze: [0.05, -0.03],
            lids_open: 0.4,
        };
        (awake, radius + if is_moon { 26. } else { 34. })
    } else {
        let asleep = Eyes {
            gaze: [0., 0.03],
            lids_open: -1.0,
        };
        (asleep, radius * 1.16)
    };
    let origin = [bounds.left(), bounds.top()].map(f32::from);
    let landscape = Landscape {
        shown: [0., width],
        size,
        water: 27.,
        light_at: (width * 0.67).round(),
        light_radius: radius,
        tall: 36.,
        apart: 52.,
        seed: 4.,
        stars: if is_moon { 26 } else { 0 },
        stars_from: 0.,
        sky,
    };
    let level = landscape.level();
    let center = [origin[0] + landscape.light_at, origin[1] + level - up];
    let scenery = Scenery::keep(&mut kept.scenery, landscape, window);
    let differs = |light: &mut MascotRenderer| light.is_moon != is_moon || light.sky != sky;
    if let Some(mut before) = kept.light.take_if(differs) {
        before.release(window);
    }
    let light = kept.light.take();
    let mut light =
        light.unwrap_or_else(|| MascotRenderer::new(is_moon, sky, center, radius, FINE, None));
    light.center = center;
    light.redraw_eyes(eyes);

    scenery.behind_light.paint_paths(origin, window);
    let above = Bounds::new(bounds.origin, gpui_kit::size(bounds.size.width, px(level)));
    window.with_content_mask(Some(ContentMask { bounds: above }), |window| {
        light.paint(window);
    });
    kept.light = Some(light);
    scenery.before_light.paint_picture(origin, window);
}
