mod kept;
mod line;
mod opened;
mod shrinks;

use crate::lifted::{decoded, is_big};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
};
pub use kept::{Kept, Previews};
use line::{For, Line};
use meh_link::{
    answer::{Failure, FailureKind},
    icons::sum_of,
};
use meh_proto::{
    content::{Block, Data, Size},
    event::EventKind,
    id::{BlobId, ThreadId},
};
use opened::Opened;
use shrinks::Small;
use std::{
    collections::VecDeque,
    mem::replace,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::time::{Instant, timeout_at};

const ACROSS: u32 = 640;
const SHORT_SIDE: u32 = 240;
const LONGEST: u32 = 4096;
const LARGEST: usize = 200 * 1024;
const OWN_ACROSS: u32 = 960;
const OWN_BYTES: usize = 100 * 1024;
const DRAWING: &str = "image/svg+xml";
const DRAWING_BYTES: usize = 1024 * 1024;
const BLUR_ACROSS: u32 = 100;
const QUALITIES: [u8; 2] = [80, 60];
const SMALLER: f64 = 0.7;
const A_MESSAGE_WAITS: Duration = Duration::from_secs(2);
const MOST_UNSAVED: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub blur: Option<String>,
    pub preview: Preview,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Preview {
    Itself,
    Smaller { mime: String, bytes: Vec<u8> },
}

#[derive(Debug, thiserror::Error)]
pub enum CantMake {
    #[error("it's {0} megapixels")]
    TooManyPixels(u64),
    #[error("a side is {0} pixels")]
    TooLong(u32),
    #[error("it takes {0} MB to open")]
    TooMuchMemory(u64),
    #[error("it isn't a picture that can be opened")]
    Unknown,
    #[error(transparent)]
    Png(#[from] png::DecodingError),
    #[error(transparent)]
    Image(#[from] image::ImageError),
}

pub fn no_preview() -> Failure {
    Failure::new(FailureKind::NoPreview, "that picture has no preview")
}

struct Facts {
    bytes: Vec<u8>,
    size: Option<Size>,
    mark: String,
}

fn facts(bytes: Vec<u8>) -> Facts {
    Facts {
        size: Size::of_image(&bytes),
        mark: sum_of(&bytes),
        bytes,
    }
}

pub struct Pictures {
    line: Line,
    kept: Previews,
    unsaved: Mutex<VecDeque<(String, Kept)>>,
}

impl Default for Pictures {
    fn default() -> Self {
        Self {
            line: Line::default(),
            kept: Previews::none(),
            unsaved: Mutex::default(),
        }
    }
}

impl Pictures {
    pub fn new(kept: Previews) -> Arc<Self> {
        Arc::new(Self {
            kept,
            ..Self::default()
        })
    }

    fn unsaved(&self) -> MutexGuard<'_, VecDeque<(String, Kept)>> {
        self.unsaved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn describe(self: &Arc<Self>, content: &mut [Block]) {
        let until = Instant::now() + A_MESSAGE_WAITS;
        for block in content {
            let Some((mime, data, looks)) = block.picture_mut() else {
                continue;
            };
            if !is_big(data) {
                if looks.size.is_none() {
                    looks.size = decoded(data).and_then(|bytes| Size::of_image(&bytes));
                }
                continue;
            }
            let mime = mime.to_owned();
            let whole = Arc::new(replace(data, Data::Text(String::new())));
            let its = whole.clone();
            let read = meh_telemetry::blocking(move || decoded(&its).map(facts)).await;
            *data = Arc::unwrap_or_clone(whole);
            let Ok(Some(Facts { bytes, size, mark })) = read else {
                continue;
            };
            looks.size = size;
            looks.mark = Some(mark.clone());
            if looks.thumbhash.is_some() || Instant::now() >= until {
                continue;
            }
            let made = self.clone().made(mime, bytes, mark);
            if let Ok(Ok(kept)) = timeout_at(until, tokio::spawn(made)).await {
                looks.thumbhash = kept.blur;
            }
        }
    }

    async fn made(self: Arc<Self>, mime: String, bytes: Vec<u8>, mark: String) -> Kept {
        let _turn = self.line.turn(For::ANewMessage).await;
        if let Some(kept) = self.kept.of_mark(&mark) {
            return kept;
        }
        let known = self.unsaved().iter().find(|(its, _)| *its == mark).cloned();
        if let Some((_, kept)) = known {
            return kept;
        }
        let kept = Self::makes(mime, bytes).await;
        self.waits_for_its_message(mark, &kept);
        kept
    }

    fn waits_for_its_message(&self, mark: String, kept: &Kept) {
        if !self.kept.can_keep() {
            return;
        }
        let mut unsaved = self.unsaved();
        if self.kept.is_in_a_message(&mark) {
            return self.kept.keeps(&mark, kept);
        }
        unsaved.push_back((mark, kept.clone()));
        if unsaved.len() > MOST_UNSAVED {
            unsaved.pop_front();
        }
    }

    async fn makes(mime: String, bytes: Vec<u8>) -> Kept {
        let made = meh_telemetry::blocking(move || make(&mime, &bytes)).await;
        let made = made.map_err(|error| error.to_string());
        let made = made.and_then(|made| made.map_err(|error| error.to_string()));
        if let Err(why) = &made {
            tracing::debug!(why, "couldn't make a preview");
        }
        let (blur, preview) = made.map_or((None, None), |made| (made.blur, Some(made.preview)));
        Kept { blur, preview }
    }

    pub async fn preview<E: Send + 'static>(
        self: &Arc<Self>,
        thread: ThreadId,
        blob: BlobId,
        read: impl FnOnce() -> Result<Option<(String, Vec<u8>)>, E> + Send + 'static,
    ) -> Result<Option<Kept>, E> {
        if let Some(kept) = self.kept.of_blob(blob) {
            return Ok(Some(kept));
        }
        let its = self.clone();
        let asked = tokio::spawn(async move {
            let _turn = its.line.turn(For::WhoAsked).await;
            if let Some(kept) = its.kept.of_blob(blob) {
                return Ok(Some(kept));
            }
            let marked = || Ok(read()?.map(|(mime, bytes)| (mime, sum_of(&bytes), bytes)));
            let read = meh_telemetry::blocking(marked).await;
            let Some((mime, mark, bytes)) = read.expect("reading a picture doesn't panic")? else {
                return Ok(None);
            };
            let kept = match its.kept.of_mark(&mark) {
                Some(kept) => kept,
                None => {
                    let made = Self::makes(mime, bytes).await;
                    its.kept.keeps(&mark, &made);
                    made
                }
            };
            its.kept.is_of(thread, blob, &mark);
            Ok(Some(kept))
        });
        asked.await.expect("nothing stops it")
    }

    pub fn were_saved(&self, thread: ThreadId, kind: &EventKind) {
        for block in kind.content() {
            let Some((_, Data::Blob { id, .. }, looks)) = block.picture() else {
                continue;
            };
            let Some(mark) = &looks.mark else {
                continue;
            };
            self.kept.is_of(thread, *id, mark);
            let mut unsaved = self.unsaved();
            if let Some(at) = unsaved.iter().position(|(its, _)| its == mark)
                && let Some((mark, kept)) = unsaved.remove(at)
            {
                self.kept.keeps(&mark, &kept);
            }
        }
    }

    pub fn tidy(&self, is_there: impl Fn(ThreadId, BlobId) -> bool) {
        self.kept.tidies(is_there);
    }
}

pub fn make(mime: &str, bytes: &[u8]) -> Result<Made, CantMake> {
    if mime == DRAWING {
        return match bytes.len() <= DRAWING_BYTES {
            true => Ok(Made {
                blur: None,
                preview: Preview::Itself,
            }),
            false => Err(CantMake::Unknown),
        };
    }
    let Opened { small, profile } = opened::open(bytes, fits)?;
    let is_its_own = bytes.len() <= OWN_BYTES
        && Size::of_image(bytes).is_some_and(|size| size.width.max(size.height) <= OWN_ACROSS);
    let blur = Some(blur_of(&small));
    let preview = match is_its_own {
        true => Preview::Itself,
        false => written(small, profile.as_deref())?,
    };
    Ok(Made { blur, preview })
}

fn fits(size: Size) -> Size {
    let (long, short) = (size.width.max(size.height), size.width.min(size.height));
    let [long, short] = [long, short].map(f64::from);
    let whole = f64::from(ACROSS) / long;
    let readable = (f64::from(SHORT_SIDE) / short).min(f64::from(LONGEST) / long);
    scaled(size, whole.max(readable).min(1.))
}

fn scaled(size: Size, by: f64) -> Size {
    let side = |side: u32| ((f64::from(side) * by).round() as u32).max(1);
    Size {
        width: side(size.width),
        height: side(size.height),
    }
}

fn blur_of(small: &Small) -> String {
    let longest = small.size.width.max(small.size.height);
    let by = (f64::from(BLUR_ACROSS) / f64::from(longest)).min(1.);
    let tiny = small.shrunk(scaled(small.size, by));
    let (width, height) = (tiny.size.width as usize, tiny.size.height as usize);
    STANDARD_NO_PAD.encode(thumbhash::rgba_to_thumb_hash(width, height, &tiny.rgba))
}

fn written(mut small: Small, profile: Option<&[u8]>) -> Result<Preview, CantMake> {
    loop {
        let (mime, bytes) = match small.is_see_through() {
            true => ("image/png", as_png(&small, profile)?),
            false => ("image/jpeg", as_jpeg(&small, profile)?),
        };
        if bytes.len() <= LARGEST {
            return Ok(Preview::Smaller {
                mime: mime.to_owned(),
                bytes,
            });
        }
        small = small.shrunk(scaled(small.size, SMALLER));
    }
}

fn as_png(small: &Small, profile: Option<&[u8]>) -> Result<Vec<u8>, CantMake> {
    let mut bytes = vec![];
    let encoder = PngEncoder::new(&mut bytes);
    write(
        encoder,
        small,
        &small.rgba,
        ExtendedColorType::Rgba8,
        profile,
    )?;
    Ok(bytes)
}

fn as_jpeg(small: &Small, profile: Option<&[u8]>) -> Result<Vec<u8>, CantMake> {
    let (pixels, _) = small.rgba.as_chunks::<4>();
    let rgb: Vec<u8> = pixels
        .iter()
        .flat_map(|[r, g, b, _]| [*r, *g, *b])
        .collect();
    let mut bytes = vec![];
    for quality in QUALITIES {
        bytes.clear();
        let encoder = JpegEncoder::new_with_quality(&mut bytes, quality);
        write(encoder, small, &rgb, ExtendedColorType::Rgb8, profile)?;
        if bytes.len() <= LARGEST {
            break;
        }
    }
    Ok(bytes)
}

fn write(
    mut encoder: impl ImageEncoder,
    small: &Small,
    pixels: &[u8],
    colour: ExtendedColorType,
    profile: Option<&[u8]>,
) -> image::ImageResult<()> {
    if let Some(profile) = profile {
        encoder
            .set_icc_profile(profile.to_vec())
            .map_err(image::ImageError::Unsupported)?;
    }
    encoder.write_image(pixels, small.size.width, small.size.height, colour)
}

#[cfg(test)]
mod tests;
