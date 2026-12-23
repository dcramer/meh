mod kept;
mod line;
pub mod model;
mod picture;

use crate::lifted::{decoded, is_big};
pub use kept::{Kept, Previews};
use line::{For, Line};
use meh_link::{
    answer::{Failure, FailureKind},
    api::threads::Version,
    icons::sum_of,
};
use meh_proto::{
    content::{Block, Data, MODEL, Size, is_picture},
    event::EventKind,
    id::{BlobId, ThreadId},
};
use std::{
    collections::VecDeque,
    mem::replace,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::time::{Instant, timeout_at};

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
    #[error("the model can't be drawn: {0}")]
    Model(&'static str),
    #[error(transparent)]
    Png(#[from] png::DecodingError),
    #[error(transparent)]
    Image(#[from] image::ImageError),
}

pub struct Its {
    pub mime: String,
    pub bytes: Vec<u8>,
    pub is_original: bool,
}

pub enum Found {
    Gone,
    NoPreview,
    Here(Its),
}

impl Found {
    pub fn here(self) -> Result<Its, Failure> {
        match self {
            Self::Here(its) => Ok(its),
            Self::Gone => Err(Failure::new(FailureKind::Gone, "that file is gone")),
            Self::NoPreview => Err(Failure::new(
                FailureKind::NoPreview,
                "that file has no preview",
            )),
        }
    }

    pub fn original(read: Option<(String, Vec<u8>)>) -> Self {
        read.map_or(Self::Gone, |(mime, bytes)| {
            Self::Here(Its {
                mime,
                bytes,
                is_original: true,
            })
        })
    }
}

struct Facts {
    bytes: Vec<u8>,
    size: Option<Size>,
    mark: String,
}

fn facts(is_picture: bool, bytes: Vec<u8>) -> Facts {
    Facts {
        size: is_picture.then(|| Size::of_image(&bytes)).flatten(),
        mark: sum_of(&bytes),
        bytes,
    }
}

pub struct Media {
    line: Line,
    lightens: Line,
    kept: Previews,
    unsaved: Mutex<VecDeque<(String, Kept)>>,
}

impl Default for Media {
    fn default() -> Self {
        Self {
            line: Line::default(),
            lightens: Line::default(),
            kept: Previews::none(),
            unsaved: Mutex::default(),
        }
    }
}

impl Media {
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
            let Some((mime, data, looks)) = block.media_mut() else {
                continue;
            };
            if !is_big(data) {
                if looks.size.is_none() && is_picture(mime) {
                    looks.size = decoded(data).and_then(|bytes| Size::of_image(&bytes));
                }
                continue;
            }
            let (mime, is_picture) = (mime.to_owned(), is_picture(mime));
            let whole = Arc::new(replace(data, Data::Text(String::new())));
            let its = whole.clone();
            let read = meh_telemetry::blocking(move || {
                decoded(&its).map(|bytes| facts(is_picture, bytes))
            })
            .await;
            *data = Arc::unwrap_or_clone(whole);
            let Ok(Some(Facts { bytes, size, mark })) = read else {
                continue;
            };
            looks.size = size;
            looks.mark = Some(mark.clone());
            let has_blur = looks.thumbhash.is_some() || Kind::of(&mime).is_none();
            if has_blur || Instant::now() >= until {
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

    pub async fn version<E: Send + 'static>(
        self: &Arc<Self>,
        thread: ThreadId,
        blob: BlobId,
        version: Version,
        read: impl Fn() -> Result<Option<(String, Vec<u8>)>, E> + Clone + Send + 'static,
    ) -> Result<Found, E> {
        if version == Version::Light {
            return self.light(read).await;
        }
        let Some(kept) = self.preview(thread, blob, read.clone()).await? else {
            return Ok(Found::Gone);
        };
        Ok(match kept.preview {
            None => Found::NoPreview,
            Some(Preview::Itself) => Found::original(read()?),
            Some(Preview::Smaller { mime, bytes }) => Found::Here(Its {
                mime,
                bytes,
                is_original: false,
            }),
        })
    }

    async fn light<E: Send + 'static>(
        &self,
        read: impl FnOnce() -> Result<Option<(String, Vec<u8>)>, E> + Send + 'static,
    ) -> Result<Found, E> {
        let turn = self.lightens.turn(For::WhoAsked).await;
        let made = meh_telemetry::blocking(move || {
            let _until_its_made = turn;
            let its = read()?;
            let light = its.as_ref().and_then(|(mime, bytes)| lighter(mime, bytes));
            Ok(match (its, light) {
                (Some((mime, _)), Some(bytes)) => Found::Here(Its {
                    mime,
                    bytes,
                    is_original: false,
                }),
                (its, _) => Found::original(its),
            })
        });
        made.await.expect("making a lighter copy doesn't panic")
    }

    async fn preview<E: Send + 'static>(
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
            let Some((_, Data::Blob { id, .. }, looks)) = block.media() else {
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

struct Kind {
    preview: fn(&str, &[u8]) -> Result<Made, CantMake>,
    lighter: fn(&[u8]) -> Option<Vec<u8>>,
}

const PICTURE: Kind = Kind {
    preview: picture::make,
    lighter: |_| None,
};

const IN_3D: Kind = Kind {
    preview: |_, bytes| picture::made_of(model::still(bytes)?, None),
    lighter: model::lighter,
};

impl Kind {
    fn of(mime: &str) -> Option<Self> {
        match mime {
            MODEL => Some(IN_3D),
            _ if is_picture(mime) => Some(PICTURE),
            _ => None,
        }
    }
}

fn lighter(mime: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    (Kind::of(mime)?.lighter)(bytes)
}

fn make(mime: &str, bytes: &[u8]) -> Result<Made, CantMake> {
    let kind = Kind::of(mime).ok_or(CantMake::Unknown)?;
    (kind.preview)(mime, bytes)
}

#[cfg(test)]
mod tests;
