mod preview_cache;
mod priority_queue;
mod video;

use crate::blob_extraction::{decode_inline, exceeds_inline_limit};
use meh_cards::{Preview, compress_textures, make};
use meh_link::{
    api::{files::VideoPart, threads::Version},
    icons::sum_of,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    cards::Kind,
    content::{Block, Data, Medium, Size},
    event::EventKind,
    id::{BlobId, ThreadId},
};
pub use preview_cache::{Kept, Previews};
use priority_queue::{For, Line};
use std::{
    collections::VecDeque,
    mem::replace,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::time::{Instant, timeout_at};
pub use video::StreamPart;

const A_MESSAGE_WAITS: Duration = Duration::from_secs(2);
const MOST_UNSAVED: usize = 32;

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
    pub fn here(self) -> Result<Its, RpcError> {
        match self {
            Self::Here(its) => Ok(its),
            Self::Gone => Err(RpcError::new(
                RpcErrorKind::Gone,
                "that file no longer exists",
            )),
            Self::NoPreview => Err(RpcError::new(
                RpcErrorKind::NoPreview,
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
    videos: video::VideoStreams,
}

impl Default for Media {
    fn default() -> Self {
        Self {
            line: Line::default(),
            lightens: Line::default(),
            kept: Previews::none(),
            unsaved: Mutex::default(),
            videos: video::VideoStreams::new(),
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
        self.describe_until(Instant::now() + A_MESSAGE_WAITS, content)
            .await;
    }

    async fn describe_until(self: &Arc<Self>, until: Instant, content: &mut [Block]) {
        for block in content {
            for part in block.media_mut() {
                self.describe_one(part, until).await;
            }
        }
    }

    async fn describe_one(self: &Arc<Self>, part: Medium<'_>, until: Instant) {
        let Medium {
            mime, data, looks, ..
        } = part;
        if !exceeds_inline_limit(data) {
            if looks.size.is_none() && Kind::of_type(mime) == Kind::Picture {
                looks.size = decode_inline(data).and_then(|bytes| Size::of_image(&bytes));
            }
            return;
        }
        let is_picture = Kind::of_type(mime) == Kind::Picture;
        let whole = Arc::new(replace(data, Data::Text(String::new())));
        let its = whole.clone();
        let read = meh_telemetry::blocking(move || {
            decode_inline(&its).map(|bytes| facts(is_picture, bytes))
        })
        .await;
        *data = Arc::unwrap_or_clone(whole);
        let Ok(Some(Facts { bytes, size, mark })) = read else {
            return;
        };
        looks.size = size;
        looks.mark = Some(mark.clone());
        let needs_blur =
            part.is_shown && looks.thumbhash.is_none() && Kind::of_type(mime).has_preview();
        if !needs_blur || Instant::now() >= until {
            return;
        }
        let made = self.clone().made(mime.to_owned(), bytes, mark);
        if let Ok(Ok(kept)) = timeout_at(until, tokio::spawn(made)).await {
            looks.thumbhash = kept.blur;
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
            let light = its
                .as_ref()
                .and_then(|(mime, bytes)| compress_textures(mime, bytes));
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
            let Some((_, Data::Blob { id, .. }, looks)) = block.shown() else {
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

    pub async fn video_file(
        &self,
        key: String,
        path: PathBuf,
        is_temp_copy: bool,
        size: u64,
        mime: String,
        part: VideoPart,
    ) -> Result<StreamPart, RpcError> {
        self.videos
            .serve_file(key, path, is_temp_copy, size, mime, part)
            .await
    }

    pub async fn video_bytes(
        &self,
        key: String,
        bytes: Vec<u8>,
        size: u64,
        mime: String,
        part: VideoPart,
    ) -> Result<StreamPart, RpcError> {
        self.videos.serve_bytes(key, bytes, size, mime, part).await
    }
}

#[cfg(test)]
mod tests;
