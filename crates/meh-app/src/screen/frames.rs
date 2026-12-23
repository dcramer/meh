use crate::panel::image_format;
use gpui_kit::*;
use image::{ExtendedColorType, ImageEncoder as _, RgbaImage, codecs::png::PngEncoder};
use meh_link::api::{Frame, Picture};
use meh_video::{CantDecode, Decoder};
use std::sync::{Arc, Mutex};

pub struct Shown {
    pub image: Arc<RenderImage>,
    pub size: Size<Pixels>,
}

type Drawn = Task<Result<Option<Shown>, CantDecode>>;

#[derive(Clone, Default)]
pub struct Decodes(Arc<Mutex<Option<Decoder>>>);

impl Decodes {
    pub fn draws(&self, frame: Frame, is_late: bool, cx: &App) -> Drawn {
        match frame.picture {
            Picture::Still if is_late => Task::ready(Ok(None)),
            Picture::Still => decode(frame, cx),
            Picture::H264 => decode_video(frame, self.0.clone(), is_late, cx),
        }
    }
}

fn decode(frame: Frame, cx: &App) -> Drawn {
    let renderer = cx.svg_renderer();
    cx.background_spawn(async move {
        let size = size(px(frame.width as f32), px(frame.height as f32));
        let Some(format) = image_format(&frame.bytes.0) else {
            tracing::warn!("a screen sent something that isn't a picture");
            return Ok(None);
        };
        let picture = Image::from_bytes(format, frame.bytes.0);
        let image = picture.to_image_data(renderer);
        let image = image.inspect_err(|why| tracing::warn!("couldn't draw a screen: {why}"));
        Ok(image.ok().and_then(|image| shown(image, size)))
    })
}

fn shown(image: Arc<RenderImage>, size: Size<Pixels>) -> Option<Shown> {
    let is_there = size.width > px(0.) && size.height > px(0.);
    is_there.then_some(Shown { image, size })
}

fn decode_video(
    frame: Frame,
    video: Arc<Mutex<Option<Decoder>>>,
    is_late: bool,
    cx: &App,
) -> Drawn {
    cx.background_spawn(async move {
        let mut video = video.lock().unwrap();
        let decoded = match &mut *video {
            Some(decoder) => decoder.decode(&frame.bytes.0),
            None => Decoder::new().and_then(|new| video.insert(new).decode(&frame.bytes.0)),
        };
        let Some(pixels) = decoded?.filter(|_| !is_late) else {
            return Ok(None);
        };
        let size = size(px(frame.width as f32), px(frame.height as f32));
        let pixels = RgbaImage::from_raw(pixels.width, pixels.height, pixels.bgra);
        Ok(pixels.and_then(|pixels| {
            let image = RenderImage::new([image::Frame::new(pixels)]);
            shown(Arc::new(image), size)
        }))
    })
}

pub fn as_png(image: &RenderImage) -> image::ImageResult<Vec<u8>> {
    let size = image.size(0).map(|side| side.0.cast_unsigned());
    let mut pixels = image.as_bytes(0).unwrap_or_default().to_vec();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let mut png = vec![];
    PngEncoder::new(&mut png).write_image(
        &pixels,
        size.width,
        size.height,
        ExtendedColorType::Rgba8,
    )?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_picture_you_keep_has_the_colors_you_saw() {
        let bgra = [[10, 20, 30, 255], [40, 50, 60, 255]].concat();
        let pixels = RgbaImage::from_raw(2, 1, bgra).unwrap();
        let png = as_png(&RenderImage::new([image::Frame::new(pixels)])).unwrap();
        let kept = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(kept.as_raw()[..], [30, 20, 10, 255, 60, 50, 40, 255]);
    }
}
