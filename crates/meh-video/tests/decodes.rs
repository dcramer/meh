use base64::{Engine, engine::general_purpose::STANDARD};
use meh_testing::{Requirement, require};
use meh_video::{Decoder, Pixels};

const LEANS: usize = 24;

fn color_at(pixels: &Pixels, x: u32, y: u32) -> [u8; 3] {
    let at = (y * pixels.width + x) as usize * 4;
    let [blue, green, red, _] = pixels.bgra[at..at + 4] else {
        panic!("{x},{y} isn't in it")
    };
    [red, green, blue]
}

#[test]
fn each_frame_comes_at_once_in_its_colors_also_after_it_turned() {
    require(Requirement::VideoDecoder {
        is_here: meh_video::is_here(),
    });
    let frames: Vec<String> = serde_json::from_str(include_str!("turned.json")).unwrap();
    let mut decoder = Decoder::new().unwrap();
    assert_eq!(decoder.decode(&[]).ok().flatten(), None);
    let mut sizes = vec![];
    for frame in frames {
        let frame = STANDARD.decode(frame).unwrap();
        let pixels = decoder.decode(&frame).unwrap().expect("no frame waits");
        let (wide, high) = (pixels.width, pixels.height);
        assert_eq!(pixels.bgra.len(), (wide * high * 4) as usize);
        for (across, down, wanted) in [
            (1, 1, [255, 0, 0]),
            (7, 1, [0, 255, 0]),
            (1, 7, [0, 0, 255]),
            (7, 7, [255, 255, 255]),
        ] {
            let its = color_at(&pixels, wide * across / 8, high * down / 8);
            let off = its.iter().zip(wanted).map(|(a, b)| a.abs_diff(b) as usize);
            assert!(off.max() < Some(LEANS), "{its:?} isn't {wanted:?}");
        }
        sizes.push((wide, high));
    }
    assert_eq!(sizes, [[(320, 214); 4], [(214, 320); 4]].concat());
}
