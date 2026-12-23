use super::{Desk, NO_GATEWAY, links::why_not};
use crate::{
    habitat::Taken,
    pictures::{Preview, no_preview},
    streamed::of_file,
    words::say,
};
use axum::body::{Body, Bytes};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        files::{About, UNKNOWN_KIND, Wanted},
        order::SendFile,
    },
    build::sum_of,
    icons,
};
use std::{
    fs::{File, Metadata},
    io,
    os::unix::fs::MetadataExt as _,
    sync::Arc,
};

const LARGEST_COPIED: u64 = 512 * 1024 * 1024;

enum Is {
    AFile(Arc<File>),
    InMemory(Bytes),
}

struct Outgoing {
    name: String,
    mime: String,
    size: u64,
    mark: String,
    is_original: bool,
    is: Is,
}

fn mark_of(is: &Metadata) -> String {
    let now = (is.dev(), is.ino(), is.size(), is.mtime(), is.mtime_nsec());
    icons::sum_of(format!("{now:?}").as_bytes())
}

fn name_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).find(|part| !part.is_empty());
    name.unwrap_or("file").to_owned()
}

impl Outgoing {
    fn file(taken: &Taken) -> io::Result<Self> {
        let path = taken.path();
        let file = File::open(path)?;
        let is = file.metadata()?;
        Ok(Self {
            name: name_of(&path.to_string_lossy()),
            mime: UNKNOWN_KIND.to_owned(),
            size: is.len(),
            mark: match taken.is_a_copy() {
                true => sum_of(path)?,
                false => mark_of(&is),
            },
            is_original: false,
            is: Is::AFile(Arc::new(file)),
        })
    }

    fn in_memory(name: String, mime: String, bytes: Vec<u8>) -> Self {
        Self {
            name,
            mime,
            size: bytes.len() as u64,
            mark: icons::sum_of(&bytes),
            is_original: false,
            is: Is::InMemory(bytes.into()),
        }
    }

    fn from(self, from: u64) -> Body {
        match self.is {
            Is::AFile(file) => of_file(file, from..self.size),
            Is::InMemory(bytes) => bytes.slice(from as usize..).into(),
        }
    }
}

impl Desk {
    pub(super) async fn send_file(&self, asked: SendFile) -> Result<About, Failure> {
        let SendFile { file, had, to } = asked;
        let its = self.outgoing(file).await?;
        let is_the_same = had.mark == its.mark && had.bytes <= its.size;
        let about = About {
            name: its.name.clone(),
            mime: its.mime.clone(),
            size: its.size,
            mark: its.mark.clone(),
            is_original: its.is_original,
            from: if is_the_same { had.bytes } else { 0 },
        };
        let way = self.way().ok_or(NO_GATEWAY)?;
        let body = its.from(about.from);
        tokio::spawn(async move { way.hand_on(&to, body).await });
        Ok(about)
    }

    async fn outgoing(&self, file: Wanted) -> Result<Outgoing, Failure> {
        match file {
            Wanted::Linked { thread, link } => {
                let linked = self.linked(thread, &link).await?;
                let taken = self
                    .take(thread, &linked, LARGEST_COPIED)
                    .await?
                    .map_err(why_not)?;
                let opened = meh_telemetry::blocking(move || Outgoing::file(&taken));
                Ok(opened.await.map_err(say)?.map_err(say)?)
            }
            Wanted::Attached { thread, blob } => {
                let gone = || Failure::new(FailureKind::Gone, "that file is gone");
                let (mime, bytes) = self.worker().blob(thread, blob)?.ok_or_else(gone)?;
                Ok(Outgoing::in_memory(blob.to_string(), mime, bytes))
            }
            Wanted::Preview { thread, blob } => {
                let gone = || Failure::new(FailureKind::Gone, "that picture is gone");
                let kept = self.worker().preview(thread, blob).await?;
                let kept = kept.ok_or_else(gone)?;
                let is_it = kept.preview == Some(Preview::Itself);
                let (mime, bytes) = match kept.preview.ok_or_else(no_preview)? {
                    Preview::Itself => self.worker().blob(thread, blob)?.ok_or_else(gone)?,
                    Preview::Smaller { mime, bytes } => (mime, bytes),
                };
                Ok(Outgoing {
                    is_original: is_it,
                    ..Outgoing::in_memory(blob.to_string(), mime, bytes)
                })
            }
            Wanted::Enclosed {
                thread,
                parcel,
                file,
            } => {
                let gone = || Failure::new(FailureKind::Gone, "it isn't being sent any more");
                let (its, file) = self.enclosed(thread, parcel, file).ok_or_else(gone)?;
                Ok(Outgoing {
                    name: its.name,
                    mime: UNKNOWN_KIND.to_owned(),
                    size: its.size,
                    mark: its.sum,
                    is_original: false,
                    is: Is::AFile(file),
                })
            }
        }
    }
}
