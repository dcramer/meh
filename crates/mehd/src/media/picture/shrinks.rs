use image::{RgbaImage, metadata::Orientation};
use meh_proto::content::Size;

#[derive(Clone, Debug, PartialEq)]
pub struct Small {
    pub size: Size,
    pub rgba: Vec<u8>,
}

impl Small {
    pub fn is_see_through(&self) -> bool {
        self.rgba
            .iter()
            .skip(3)
            .step_by(4)
            .any(|alpha| *alpha < 255)
    }

    pub fn shrunk(&self, to: Size) -> Self {
        let mut shrinks = Shrinks::new(self.size, to, Colours::Rgba);
        self.rgba
            .chunks_exact(self.size.width as usize * 4)
            .for_each(|row| shrinks.row(row));
        shrinks.done()
    }

    pub fn turned(self, orientation: Orientation) -> Self {
        let Size { width, height } = self.size;
        let Some(image) = RgbaImage::from_raw(width, height, self.rgba) else {
            unreachable!("it has as many pixels as its size says")
        };
        let mut image = image::DynamicImage::from(image);
        image.apply_orientation(orientation);
        Self {
            size: Size {
                width: image.width(),
                height: image.height(),
            },
            rgba: image.into_rgba8().into_raw(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Colours {
    Grey,
    GreyAlpha,
    Rgb,
    Rgba,
}

impl Colours {
    pub fn of(channels: usize) -> Self {
        match channels {
            1 => Self::Grey,
            2 => Self::GreyAlpha,
            3 => Self::Rgb,
            _ => Self::Rgba,
        }
    }

    fn summed(self) -> usize {
        match self {
            Self::Grey => 1,
            Self::Rgb => 3,
            Self::GreyAlpha | Self::Rgba => 4,
        }
    }
}

struct Span {
    from: usize,
    to: usize,
    first: f32,
    last: f32,
}

pub struct Shrinks {
    to: Size,
    colours: Colours,
    spans: Vec<Span>,
    rows_each: f64,
    seen: f64,
    line: Vec<u8>,
    across: Vec<f32>,
    sums: Vec<f32>,
    weight: f32,
    rgba: Vec<u8>,
}

impl Shrinks {
    pub fn new(from: Size, to: Size, colours: Colours) -> Self {
        let each = f64::from(from.width) / f64::from(to.width);
        let span = |x: u32| {
            let (left, right) = (f64::from(x) * each, f64::from(x + 1) * each);
            let (from, to) = (
                left.floor() as usize,
                (right.ceil() as usize).min(from.width as usize),
            );
            let first = (1. - (left - left.floor())) as f32;
            let last = (right - (right.ceil() - 1.)) as f32;
            Span {
                from,
                to,
                first,
                last,
            }
        };
        let length = to.width as usize * colours.summed();
        Self {
            to,
            colours,
            spans: (0..to.width).map(span).collect(),
            rows_each: f64::from(to.height) / f64::from(from.height),
            seen: 0.,
            line: vec![],
            across: vec![0.; length],
            sums: vec![0.; length],
            weight: 0.,
            rgba: Vec::with_capacity(to.width as usize * to.height as usize * 4),
        }
    }

    pub fn row(&mut self, row: &[u8]) {
        match self.colours {
            Colours::Grey => across::<1>(row, &self.spans, &mut self.across),
            Colours::Rgb => across::<3>(row, &self.spans, &mut self.across),
            Colours::GreyAlpha => {
                let (pixels, _) = row.as_chunks::<2>();
                self.line.clear();
                let faded = pixels.iter().flat_map(|[grey, alpha]| {
                    let grey = faded(*grey, *alpha);
                    [grey, grey, grey, *alpha]
                });
                self.line.extend(faded);
                across::<4>(&self.line, &self.spans, &mut self.across);
            }
            Colours::Rgba => {
                let (pixels, _) = row.as_chunks::<4>();
                self.line.clear();
                let faded = pixels
                    .iter()
                    .flat_map(|[r, g, b, a]| [faded(*r, *a), faded(*g, *a), faded(*b, *a), *a]);
                self.line.extend(faded);
                across::<4>(&self.line, &self.spans, &mut self.across);
            }
        }
        let (start, end) = (self.seen, self.seen + self.rows_each);
        self.seen = end;
        let line = start.floor() + 1.;
        if end < line {
            return self.add(self.rows_each as f32);
        }
        self.add((line - start) as f32);
        self.ends_a_row();
        self.add((end - line) as f32);
    }

    fn add(&mut self, weight: f32) {
        self.weight += weight;
        for (sum, one) in self.sums.iter_mut().zip(&self.across) {
            *sum += one * weight;
        }
    }

    fn ends_a_row(&mut self) {
        if self.is_full() || self.weight <= 0. {
            return;
        }
        let weight = self.weight;
        let whole = |sum: f32| (sum / weight).round().clamp(0., 255.) as u8;
        match self.colours {
            Colours::Grey => {
                let pixels = self.sums.iter().flat_map(|grey| {
                    let grey = whole(*grey);
                    [grey, grey, grey, 255]
                });
                self.rgba.extend(pixels);
            }
            Colours::Rgb => {
                let (pixels, _) = self.sums.as_chunks::<3>();
                let pixels = pixels
                    .iter()
                    .flat_map(|[r, g, b]| [whole(*r), whole(*g), whole(*b), 255]);
                self.rgba.extend(pixels);
            }
            Colours::GreyAlpha | Colours::Rgba => {
                let (pixels, _) = self.sums.as_chunks::<4>();
                let pixels = pixels.iter().flat_map(|[r, g, b, a]| {
                    let alpha = a / weight;
                    let back = |sum: f32| match alpha > 0. {
                        true => (sum / weight * 255. / alpha).round().clamp(0., 255.) as u8,
                        false => 0,
                    };
                    [back(*r), back(*g), back(*b), alpha.round() as u8]
                });
                self.rgba.extend(pixels);
            }
        }
        self.sums.fill(0.);
        self.weight = 0.;
    }

    fn is_full(&self) -> bool {
        self.rgba.len() >= self.to.width as usize * self.to.height as usize * 4
    }

    pub fn done(mut self) -> Small {
        self.ends_a_row();
        self.rgba
            .resize(self.to.width as usize * self.to.height as usize * 4, 255);
        Small {
            size: self.to,
            rgba: self.rgba,
        }
    }
}

fn faded(colour: u8, alpha: u8) -> u8 {
    ((u16::from(colour) * u16::from(alpha) + 127) / 255) as u8
}

fn across<const N: usize>(row: &[u8], spans: &[Span], out: &mut [f32]) {
    let (pixels, _) = row.as_chunks::<N>();
    let (out, _) = out.as_chunks_mut::<N>();
    for (span, out) in spans.iter().zip(out) {
        let [first, rest @ ..] = &pixels[span.from..span.to] else {
            continue;
        };
        let Some((last, middle)) = rest.split_last() else {
            *out = first.map(f32::from);
            continue;
        };
        let mut sums = [0u32; N];
        for pixel in middle {
            for (sum, one) in sums.iter_mut().zip(pixel) {
                *sum += u32::from(*one);
            }
        }
        let weight = middle.len() as f32 + span.first + span.last;
        for channel in 0..N {
            let edges =
                f32::from(first[channel]) * span.first + f32::from(last[channel]) * span.last;
            out[channel] = (sums[channel] as f32 + edges) / weight;
        }
    }
}
