use image::{ExtendedColorType, ImageEncoder as _, codecs::png::PngEncoder};
use meh_link::icons::sum_of;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{Options, Tree},
};
use std::{collections::BTreeMap, sync::LazyLock};

const SIDE: u32 = 96;
const WHITE: u8 = 255;

struct Drawing {
    sum: String,
    png: Vec<u8>,
}

static ALL: LazyLock<BTreeMap<String, Drawing>> = LazyLock::new(|| {
    let brought = meh_bundle::drawings().into_iter();
    let drawn = brought.filter_map(|(name, svg)| {
        let png = drawn(svg)?;
        let sum = sum_of(&png);
        Some((name, Drawing { sum, png }))
    });
    drawn.collect()
});

fn drawn(svg: &str) -> Option<Vec<u8>> {
    let tree = Tree::from_str(svg, &Options::default()).ok()?;
    let (size, side) = (tree.size(), SIDE as f32);
    let scale = side / size.width().max(size.height());
    let middle = |length: f32| (side - length * scale) / 2.0;
    let place = Transform::from_scale(scale, scale)
        .post_translate(middle(size.width()), middle(size.height()));
    let mut picture = Pixmap::new(SIDE, SIDE)?;
    resvg::render(&tree, place, &mut picture.as_mut());
    let pixels = picture.pixels().iter();
    let mask: Vec<_> = pixels.flat_map(|pixel| [WHITE, pixel.alpha()]).collect();
    let mut png = vec![];
    PngEncoder::new(&mut png)
        .write_image(&mask, SIDE, SIDE, ExtendedColorType::La8)
        .ok()?;
    Some(png)
}

pub fn sums() -> BTreeMap<String, String> {
    let all = ALL.iter();
    all.map(|(name, its)| (name.clone(), its.sum.clone()))
        .collect()
}

pub(super) fn png(sum: &str) -> Option<Vec<u8>> {
    let mut all = ALL.values();
    all.find(|its| its.sum == sum).map(|its| its.png.clone())
}

#[cfg(test)]
mod tests {
    use super::{
        super::shipped::{self, Apps},
        *,
    };
    use image::{ImageFormat, load_from_memory_with_format};
    use meh_proto::extension::Kept;

    #[test]
    fn all_that_ships_brings_a_drawing_that_can_be_tinted() {
        for offer in shipped::all(&Apps::default()) {
            let name = Kept::without_files(&offer.package).icon().unwrap();
            let png = &ALL[&name].png;
            let picture = load_from_memory_with_format(png, ImageFormat::Png).unwrap();
            let picture = picture.into_luma_alpha8();
            assert_eq!(picture.dimensions(), (SIDE, SIDE), "{name}");
            assert!(picture.pixels().all(|pixel| pixel[0] == WHITE), "{name}");
            let seen = picture.pixels().filter(|pixel| pixel[1] > 128).count();
            let share = seen * 100 / (SIDE * SIDE) as usize;
            assert!((10..90).contains(&share), "{name} covers {share}%");
            assert!(png.len() < 8 * 1024, "{name} has {} bytes", png.len());
        }
    }

    #[test]
    fn a_wide_one_is_in_the_middle_and_nonsense_isnt_drawn() {
        let wide = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 12"><path d="M0 0h24v12H0z"/></svg>"#;
        let picture = load_from_memory_with_format(&drawn(wide).unwrap(), ImageFormat::Png);
        let picture = picture.unwrap().into_luma_alpha8();
        let seen = [(0, 23), (0, 24), (95, 71), (95, 72)].map(|(x, y)| picture.get_pixel(x, y)[1]);
        assert_eq!(seen, [0, WHITE, WHITE, 0]);
        assert_eq!(drawn("a picture"), None);
    }
}
