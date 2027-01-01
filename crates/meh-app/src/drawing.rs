use gpui_kit::*;
use image::{Frame, RgbaImage};
use resvg::tiny_skia;
use std::sync::Arc;

const WIDEST_PIECE: u32 = 1024;

pub type Shape = Vec<[f32; 2]>;

enum Mark {
    Fill(Vec<Shape>),
    Line {
        points: Shape,
        closed: bool,
        width: f32,
    },
}

#[derive(Default)]
pub struct Drawing {
    marks: Vec<(Mark, Rgba)>,
    between: Option<[f32; 2]>,
    paths: Option<PlacedPaths>,
    picture: Option<Picture>,
}

struct PlacedPaths {
    origin: [f32; 2],
    paths: Vec<(Path, Rgba)>,
}

struct Picture {
    scale: f32,
    pieces: Vec<Piece>,
}

struct Piece {
    at: [f32; 2],
    size: [f32; 2],
    image: Arc<RenderImage>,
}

impl Drawing {
    pub fn fill(&mut self, shapes: Vec<Shape>, colour: Rgba) {
        self.marks.push((Mark::Fill(shapes), colour));
    }

    pub fn stroke(&mut self, points: Shape, colour: Rgba, width: f32) {
        self.line(points, false, colour, width);
    }

    pub fn outline(&mut self, points: Shape, colour: Rgba, width: f32) {
        self.line(points, true, colour, width);
    }

    fn line(&mut self, points: Shape, closed: bool, colour: Rgba, width: f32) {
        if points.len() > 1 {
            let mark = Mark::Line {
                points,
                closed,
                width,
            };
            self.marks.push((mark, colour));
        }
    }

    pub fn between(mut self, left: f32, right: f32) -> Self {
        let is_inside = |shape: &Shape| {
            let (first, last) = shape
                .iter()
                .fold((f32::MAX, f32::MIN), |(first, last), [x, _]| {
                    (first.min(*x), last.max(*x))
                });
            first < right && last > left
        };
        for (mark, _) in &mut self.marks {
            if let Mark::Fill(shapes) = mark {
                shapes.retain(is_inside);
            }
        }
        self.between = Some([left, right]);
        self
    }

    pub fn paint_paths(&mut self, origin: [f32; 2], window: &mut Window) {
        let is_there = self.paths.as_ref().is_some_and(|it| it.origin == origin);
        if !is_there {
            let marks = self.marks.iter();
            let paths = marks.filter_map(|(mark, colour)| Some((mark.path_at(origin)?, *colour)));
            self.paths = Some(PlacedPaths {
                origin,
                paths: paths.collect(),
            });
        }
        for (path, colour) in self.paths.iter().flat_map(|it| &it.paths) {
            window.paint_path(path.clone(), *colour);
        }
    }

    pub fn paint_picture(&mut self, [x, y]: [f32; 2], window: &mut Window) {
        let scale = window.scale_factor();
        if self.picture.as_ref().is_none_or(|it| it.scale != scale) {
            self.release(window);
            self.picture = Some(Picture::of(&self.marks, self.between, scale));
        }
        for piece in self.picture.iter().flat_map(|it| &it.pieces) {
            let [left, top] = [x + piece.at[0], y + piece.at[1]];
            let [width, height] = piece.size;
            let bounds = Bounds::new(point(px(left), px(top)), size(px(width), px(height)));
            let image = piece.image.clone();
            let painted = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
            if let Err(error) = painted {
                tracing::warn!("a drawing wasn't painted: {error:#}");
            }
        }
    }

    pub fn release(&mut self, window: &mut Window) {
        for piece in self.picture.take().into_iter().flat_map(|it| it.pieces) {
            let _ = window.drop_image(piece.image);
        }
    }
}

impl Mark {
    fn shapes(&self) -> &[Shape] {
        match self {
            Self::Fill(shapes) => shapes,
            Self::Line { points, .. } => std::slice::from_ref(points),
        }
    }

    fn reaches_out(&self) -> f32 {
        match self {
            Self::Fill(_) => 0.,
            Self::Line { width, .. } => width / 2.,
        }
    }

    fn path_at(&self, origin: [f32; 2]) -> Option<Path> {
        let on = |shape: &Shape| -> Vec<Point<Pixels>> {
            let at = |[x, y]: &[f32; 2]| point(px(origin[0] + x), px(origin[1] + y));
            shape.iter().map(at).collect()
        };
        let path = match self {
            Self::Fill(shapes) => {
                let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
                    fill_rule: FillRule::NonZero,
                }));
                for shape in shapes.iter().filter(|shape| shape.len() > 2) {
                    path.add_polygon(&on(shape), true);
                }
                path
            }
            Self::Line {
                points,
                closed,
                width,
            } => {
                let style = StrokeOptions {
                    line_width: *width,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Default::default()
                };
                let mut path = PathBuilder::stroke(px(*width)).with_style(PathStyle::Stroke(style));
                path.add_polygon(&on(points), *closed);
                path
            }
        };
        path.build().ok()
    }

    fn draw_on(&self, pixmap: &mut tiny_skia::Pixmap, colour: Rgba, at: tiny_skia::Transform) {
        let closes = !matches!(self, Self::Line { closed: false, .. });
        let mut path = tiny_skia::PathBuilder::new();
        for shape in self.shapes() {
            for (i, [x, y]) in shape.iter().enumerate() {
                if i == 0 {
                    path.move_to(*x, *y);
                } else {
                    path.line_to(*x, *y);
                }
            }
            if closes {
                path.close();
            }
        }
        let Some(path) = path.finish() else { return };
        let [r, g, b, a] = [colour.r, colour.g, colour.b, colour.a].map(|n| n.clamp(0., 1.));
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(tiny_skia::Color::from_rgba(r, g, b, a).unwrap_or(tiny_skia::Color::BLACK));
        match self {
            Self::Fill(_) => {
                pixmap.fill_path(&path, &paint, tiny_skia::FillRule::Winding, at, None);
            }
            Self::Line { width, .. } => {
                let stroke = tiny_skia::Stroke {
                    width: *width,
                    line_cap: tiny_skia::LineCap::Round,
                    line_join: tiny_skia::LineJoin::Round,
                    ..Default::default()
                };
                pixmap.stroke_path(&path, &paint, &stroke, at, None);
            }
        }
    }
}

impl Picture {
    fn of(marks: &[(Mark, Rgba)], between: Option<[f32; 2]>, scale: f32) -> Self {
        let Some([mut left, top, mut right, bottom]) = edges(marks) else {
            return Self {
                scale,
                pieces: vec![],
            };
        };
        if let Some([from, to]) = between {
            (left, right) = (left.max(from), right.min(to).max(left.max(from)));
        }
        let [left, top] = [left, top].map(|edge| (edge * scale).floor() - 1.);
        let wide = ((right * scale).ceil() + 1. - left) as u32;
        let tall = ((bottom * scale).ceil() + 1. - top) as u32;
        let piece = |from: u32| {
            let width = WIDEST_PIECE.min(wide - from);
            let mut pixmap = tiny_skia::Pixmap::new(width, tall)?;
            let corner = [left + from as f32, top];
            let at = tiny_skia::Transform::from_scale(scale, scale)
                .post_translate(-corner[0], -corner[1]);
            for (mark, colour) in marks {
                mark.draw_on(&mut pixmap, *colour, at);
            }
            let pixels = pixmap.pixels().iter().flat_map(|pixel| {
                let colour = pixel.demultiply();
                [colour.blue(), colour.green(), colour.red(), colour.alpha()]
            });
            let pixels = RgbaImage::from_raw(width, tall, pixels.collect())?;
            Some(Piece {
                at: corner.map(|n| n / scale),
                size: [width as f32 / scale, tall as f32 / scale],
                image: Arc::new(RenderImage::new([Frame::new(pixels)])),
            })
        };
        Self {
            scale,
            pieces: (0..wide)
                .step_by(WIDEST_PIECE as usize)
                .filter_map(piece)
                .collect(),
        }
    }
}

fn edges(marks: &[(Mark, Rgba)]) -> Option<[f32; 4]> {
    let of_marks = marks.iter().flat_map(|(mark, _)| {
        let out = mark.reaches_out();
        let points = mark.shapes().iter().flatten();
        points.map(move |[x, y]| [x - out, y - out, x + out, y + out])
    });
    of_marks.reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}
