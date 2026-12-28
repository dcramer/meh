use super::Pixels;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorSpace {
    pub is_full: bool,
    pub is_601: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv12Frame {
    pub stride: usize,
    pub rows: usize,
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
    pub colors: ColorSpace,
}

const ONE: i32 = 1 << 16;

fn times(by: f64) -> i32 {
    (by * f64::from(ONE)).round() as i32
}

impl Nv12Frame {
    pub fn pixels(&self, planes: &[u8]) -> Option<Pixels> {
        let Self {
            stride,
            rows,
            left,
            top,
            width,
            height,
            colors: ColorSpace { is_full, is_601 },
        } = *self;
        let (right, bottom) = (left + width, top + height);
        let fits = width > 0 && right.next_multiple_of(2) <= stride && bottom <= rows;
        if !fits || planes.len() < stride * (rows + bottom.div_ceil(2)) {
            return None;
        }
        let (red, blue) = if is_601 {
            (0.299, 0.114)
        } else {
            (0.2126, 0.0722)
        };
        let green = 1. - red - blue;
        let (darkest, light, color) = match is_full {
            true => (0, 1., 1.),
            false => (16, 255. / 219., 255. / 224.),
        };
        let light = times(light);
        let red_by = times(2. * (1. - red) * color);
        let blue_by = times(2. * (1. - blue) * color);
        let green_by_blue = times(2. * (1. - blue) * blue / green * color);
        let green_by_red = times(2. * (1. - red) * red / green * color);
        let mut bgra = vec![255; width * height * 4];
        for (y, row) in bgra.chunks_exact_mut(width * 4).enumerate() {
            let lights = &planes[(top + y) * stride + left..][..width];
            let tints = &planes[(rows + (top + y) / 2) * stride..][..stride];
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let at = (left + x) & !1;
                let lit = (i32::from(lights[x]) - darkest) * light + ONE / 2;
                let (u, v) = (i32::from(tints[at]) - 128, i32::from(tints[at + 1]) - 128);
                let side = |value: i32| (value >> 16).clamp(0, 255) as u8;
                pixel[0] = side(lit + u * blue_by);
                pixel[1] = side(lit - u * green_by_blue - v * green_by_red);
                pixel[2] = side(lit + v * red_by);
            }
        }
        Some(Pixels {
            bgra,
            width: width as u32,
            height: height as u32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(light: u8, u: u8, v: u8, colors: ColorSpace) -> [u8; 3] {
        let planes = Nv12Frame {
            stride: 4,
            rows: 2,
            left: 0,
            top: 0,
            width: 2,
            height: 2,
            colors,
        };
        let lights = [light, light, 0, 0];
        let tints = [u, v, 0, 0];
        let pixels = planes.pixels(&[lights, lights, tints].concat()).unwrap();
        let [blue, green, red, 255] = pixels.bgra[..4] else {
            panic!("it's solid")
        };
        [red, green, blue]
    }

    #[test]
    fn colors_come_out_as_they_went_in() {
        let usual = ColorSpace {
            is_full: false,
            is_601: false,
        };
        let is = |[red, green, blue]: [u8; 3], wanted: [u8; 3]| {
            let all = [red, green, blue].into_iter().zip(wanted);
            assert!(all.clone().all(|(a, b)| a.abs_diff(b) <= 2), "{all:?}");
        };
        is(one(16, 128, 128, usual), [0, 0, 0]);
        is(one(235, 128, 128, usual), [255, 255, 255]);
        is(one(63, 102, 240, usual), [255, 0, 0]);
        let older = ColorSpace {
            is_601: true,
            ..usual
        };
        is(one(81, 90, 240, older), [255, 0, 0]);
        let full = ColorSpace {
            is_full: true,
            ..usual
        };
        is(one(255, 128, 128, full), [255, 255, 255]);
        is(one(54, 99, 255, full), [255, 0, 0]);
    }

    #[test]
    fn only_what_is_meant_to_be_seen_is_taken() {
        let planes = Nv12Frame {
            stride: 6,
            rows: 4,
            left: 2,
            top: 2,
            width: 2,
            height: 2,
            colors: ColorSpace {
                is_full: true,
                is_601: false,
            },
        };
        let mut all = vec![0; 24];
        for at in [14, 15, 20, 21] {
            all[at] = 200;
        }
        all.extend([128; 12]);
        let pixels = planes.pixels(&all).unwrap();
        assert_eq!((pixels.width, pixels.height), (2, 2));
        assert_eq!(pixels.bgra, [200, 200, 200, 255].repeat(4));
        assert_eq!(planes.pixels(&all[1..]), None);
    }

    #[test]
    fn whatever_size_it_says_it_reads_only_what_is_there() {
        let usual = ColorSpace {
            is_full: false,
            is_601: false,
        };
        let each = |most: usize| 0..=most;
        for (stride, rows) in each(5).flat_map(|stride| each(5).map(move |rows| (stride, rows))) {
            let all = vec![128; stride * (rows + rows.div_ceil(2))];
            for at in 0..3 * 3 * 7 * 7 {
                let planes = Nv12Frame {
                    stride,
                    rows,
                    left: at % 3,
                    top: at / 3 % 3,
                    width: at / 9 % 7,
                    height: at / 63,
                    colors: usual,
                };
                for all in [&all[..], &all[..all.len() / 2]] {
                    let Some(pixels) = planes.pixels(all) else {
                        continue;
                    };
                    assert_eq!(pixels.bgra.len(), planes.width * planes.height * 4);
                }
            }
        }
    }
}
