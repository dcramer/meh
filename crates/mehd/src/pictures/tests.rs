use super::*;
use base64::engine::general_purpose::STANDARD;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage, load_from_memory};
use meh_proto::content::Looks;
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};

fn picture(width: u32, height: u32) -> DynamicImage {
    let half = width / 2;
    let one = |x, y: u32| match x < half {
        true => Rgb([200, 40, (y % 7) as u8]),
        false => Rgb([20, 90, 180]),
    };
    RgbImage::from_fn(width, height, one).into()
}

fn noise(width: u32, height: u32) -> DynamicImage {
    let mut last = 7u32;
    let mut next = || {
        last = last.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (last >> 24) as u8
    };
    RgbaImage::from_fn(width, height, |_, _| Rgba([next(), next(), next(), next()])).into()
}

fn file(picture: &DynamicImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(vec![]);
    picture.write_to(&mut bytes, format).unwrap();
    bytes.into_inner()
}

fn smaller(made: &Made) -> (&str, DynamicImage) {
    let Preview::Smaller { mime, bytes } = &made.preview else {
        panic!("it's its own preview");
    };
    assert!(bytes.len() <= LARGEST);
    (mime, load_from_memory(bytes).unwrap())
}

fn is_near(one: Rgba<u8>, other: [u8; 4]) -> bool {
    one.0
        .iter()
        .zip(other)
        .all(|(one, other)| one.abs_diff(other) < 12)
}

fn is_the_picture(preview: &DynamicImage) {
    let preview = preview.to_rgba8();
    let (width, height) = preview.dimensions();
    assert!(is_near(
        *preview.get_pixel(width / 4, height / 2),
        [200, 40, 3, 255]
    ));
    assert!(is_near(
        *preview.get_pixel(width * 3 / 4, height / 2),
        [20, 90, 180, 255]
    ));
}

#[test]
fn each_format_gets_a_small_one_that_looks_the_same() {
    use ImageFormat::*;
    for format in [Png, Jpeg, WebP, Gif] {
        let bytes = file(&picture(1501, 1001), format);
        let made = make("image/any", &bytes).unwrap();
        let (mime, preview) = smaller(&made);
        assert_eq!(mime, "image/jpeg", "{format:?}");
        assert_eq!(
            (preview.width(), preview.height()),
            (640, 427),
            "{format:?}"
        );
        is_the_picture(&preview);
        assert!(made.blur.unwrap().len() <= 40);
    }
}

#[test]
fn every_kind_of_png_is_read_row_by_row() {
    let whole = picture(1500, 1000);
    let kinds: [DynamicImage; 6] = [
        whole.to_luma8().into(),
        whole.to_luma_alpha8().into(),
        whole.to_rgba8().into(),
        whole.to_luma16().into(),
        whole.to_rgb16().into(),
        whole.to_rgba16().into(),
    ];
    for kind in kinds {
        let bytes = file(&kind, ImageFormat::Png);
        let (rows, held) = (opened::open(&bytes, fits).unwrap(), kind.to_rgba8());
        let small = rows.small;
        assert_eq!((small.size.width, small.size.height), (640, 427));
        let (theirs, ours) = (
            held.get_pixel(300, 500),
            &small.rgba[(213 * 640 + 128) * 4..][..4],
        );
        assert!(
            is_near(*theirs, ours.try_into().unwrap()),
            "{:?}",
            kind.color()
        );
        assert!(!small.is_see_through());
    }
}

#[test]
fn what_is_see_through_stays_so_and_keeps_its_colour() {
    let half = RgbaImage::from_fn(1200, 1200, |x, _| match x < 600 {
        true => Rgba([250, 10, 10, 128]),
        false => Rgba([0, 255, 0, 0]),
    });
    let made = make("image/png", &file(&half.into(), ImageFormat::Png)).unwrap();
    let (mime, preview) = smaller(&made);
    assert_eq!(mime, "image/png");
    let preview = preview.to_rgba8();
    assert!(is_near(*preview.get_pixel(100, 300), [250, 10, 10, 128]));
    assert_eq!(preview.get_pixel(600, 300).0[3], 0);
}

#[test]
fn a_small_file_is_its_own_preview_and_still_has_a_blur() {
    let made = make("image/png", &file(&picture(900, 600), ImageFormat::Png)).unwrap();
    assert_eq!(made.preview, Preview::Itself);
    assert!(made.blur.is_some());
    let wide = make("image/png", &file(&picture(1000, 600), ImageFormat::Png)).unwrap();
    assert_ne!(wide.preview, Preview::Itself);
    let drawing = make(DRAWING, b"<svg/>").unwrap();
    assert_eq!((drawing.blur, drawing.preview), (None, Preview::Itself));
    assert!(make(DRAWING, &vec![b' '; DRAWING_BYTES + 1]).is_err());
}

#[test]
fn a_long_page_can_still_be_read() {
    let size = |width, height| Size { width, height };
    assert_eq!(fits(size(6000, 4000)), size(640, 427));
    assert_eq!(fits(size(1200, 9600)), size(240, 1920));
    assert_eq!(fits(size(800, 40_000)), size(82, 4096));
    assert_eq!(fits(size(100, 9000)), size(46, 4096));
    assert_eq!(fits(size(300, 200)), size(300, 200));
}

#[test]
fn what_does_not_compress_gets_smaller_until_it_fits() {
    let made = make("image/png", &file(&noise(1300, 1300), ImageFormat::Png)).unwrap();
    let (mime, preview) = smaller(&made);
    assert_eq!(mime, "image/png");
    assert!(preview.width() < 640 && preview.width() > 100);
}

#[test]
fn a_photo_is_turned_as_its_seen() {
    let mut exif = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
    exif.extend([0, 6, 0, 0, 0, 0, 0, 0]);
    let mut bytes = vec![];
    let mut encoder = JpegEncoder::new(&mut bytes);
    encoder.set_exif_metadata(exif).unwrap();
    let photo = picture(1600, 1200).into_rgb8();
    encoder
        .write_image(&photo, 1600, 1200, ExtendedColorType::Rgb8)
        .unwrap();
    let size = Size::of_image(&bytes).unwrap();
    assert_eq!((size.width, size.height), (1200, 1600));
    let made = make("image/jpeg", &bytes).unwrap();
    let (_, preview) = smaller(&made);
    assert_eq!((preview.width(), preview.height()), (480, 640));
    let preview = preview.to_rgba8();
    assert!(is_near(*preview.get_pixel(240, 100), [200, 40, 3, 255]));
    assert!(is_near(*preview.get_pixel(240, 540), [20, 90, 180, 255]));
}

#[test]
fn a_profile_goes_along() {
    let mut profile = vec![0; 200];
    profile[16..20].copy_from_slice(b"RGB ");
    let mut bytes = vec![];
    let mut encoder = PngEncoder::new(&mut bytes);
    encoder.set_icc_profile(profile.clone()).unwrap();
    let wide = picture(1500, 1000).into_rgb8();
    encoder
        .write_image(&wide, 1500, 1000, ExtendedColorType::Rgb8)
        .unwrap();
    let Preview::Smaller { bytes, .. } = make("image/png", &bytes).unwrap().preview else {
        panic!("it's its own preview");
    };
    let mut kept = image::codecs::jpeg::JpegDecoder::new(Cursor::new(bytes)).unwrap();
    assert_eq!(
        image::ImageDecoder::icc_profile(&mut kept).unwrap(),
        Some(profile)
    );
}

#[test]
fn what_is_too_big_or_broken_says_so_without_being_opened() {
    let mut huge = file(&picture(1000, 1000), ImageFormat::Png);
    huge[16..24].copy_from_slice(&[0, 0, 0x40, 0, 0, 0, 0x40, 0]);
    assert!(make("image/png", &huge).is_err());
    let whole = file(&picture(1500, 1000), ImageFormat::Png);
    assert!(make("image/png", &whole[..whole.len() / 2]).is_err());
    assert!(matches!(
        make("image/png", b"not a picture"),
        Err(CantMake::Unknown)
    ));
    assert!(make("image/jpeg", &[0xFF, 0xD8, 0xFF, 0xE0]).is_err());
    let long = file(&picture(70_000, 1), ImageFormat::Png);
    assert!(matches!(
        make("image/png", &long),
        Err(CantMake::TooLong(70_000))
    ));
}

fn attached(bytes: &[u8]) -> Block {
    Block::Image {
        mime: "image/png".into(),
        data: Data::Base64(STANDARD.encode(bytes)),
        name: None,
        looks: Looks::default(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_says_how_its_pictures_look() {
    let [big, small] = [noise(300, 200), picture(30, 20)].map(|it| file(&it, ImageFormat::Png));
    let sent = [Block::text("Look"), attached(&big), attached(&small)];
    let mut content = sent.clone();
    let pictures = Pictures::new(Previews::in_memory());
    pictures.describe(&mut content).await;
    let looks = |at: usize| content[at].picture().unwrap().2.clone();
    let size = |width, height| Some(Size { width, height });
    let (its, tiny) = (looks(1), looks(2));
    assert_eq!((its.size, tiny.size), (size(300, 200), size(30, 20)));
    assert_eq!(its.mark, Some(sum_of(&big)));
    assert!(its.thumbhash.is_some());
    assert_eq!(
        (tiny.mark, tiny.thumbhash),
        (None, None),
        "it's there whole"
    );
    for (now, before) in content.iter_mut().zip(&sent) {
        if let Some((_, _, looks)) = now.picture_mut() {
            *looks = Looks::default();
        }
        assert_eq!(now, before);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_is_written_only_once_its_message_is() {
    let big = file(&noise(300, 200), ImageFormat::Png);
    let mark = sum_of(&big);
    let mut content = [attached(&big)];
    let pictures = Pictures::new(Previews::in_memory());
    pictures.describe(&mut content).await;
    assert_eq!(pictures.kept.of_mark(&mark), None);

    let files = crate::lifted::lift(&mut content, 1);
    let said = EventKind::AgentMessage {
        id: meh_proto::id::MessageId::made_at(1),
        content: content.to_vec(),
    };
    pictures.were_saved(ThreadId::made_at(1), &said);
    let kept = pictures.kept.of_blob(files[0].id).unwrap();
    assert!(kept.preview.is_some());

    let late = Kept::default();
    pictures.waits_for_its_message(mark.clone(), &late);
    assert_eq!(
        pictures.kept.of_mark(&mark),
        Some(late),
        "it was saved by then"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_is_made_once_and_one_that_cant_be_isnt_tried_again() {
    let pictures = Pictures::new(Previews::in_memory());
    let (thread, reads) = (ThreadId::made_at(1), Arc::new(AtomicUsize::new(0)));
    let big = file(&noise(1200, 800), ImageFormat::Png);
    for (blob, bytes, can_be) in [(1, big, true), (2, vec![7; 20_000], false)] {
        let blob = BlobId::made_at(blob);
        reads.store(0, Ordering::Relaxed);
        for _ in 0..2 {
            let (bytes, reads) = (bytes.clone(), reads.clone());
            let read = move || {
                reads.fetch_add(1, Ordering::Relaxed);
                Ok::<_, ()>(Some(("image/png".to_owned(), bytes)))
            };
            let kept = pictures.preview(thread, blob, read).await.unwrap().unwrap();
            assert_eq!(kept.preview.is_some(), can_be);
        }
        assert_eq!(reads.load(Ordering::Relaxed), 1);
    }
}
