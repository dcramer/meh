use super::{LocalDevice, NO_GATEWAY, links::why_not};
use crate::habitat::{ExportedFile, sniff_mime};
use axum::body::{Body, Bytes};
use meh_daemon_common::{formatting::error_string, http_stream::file_range_body};
use meh_link::{
    api::{
        files::{About, UNKNOWN_KIND, VideoPart, VideoSource, Wanted},
        gateway_rpc::SendFile,
        threads::Version,
    },
    build::sum_of,
    icons,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{BlobId, ThreadId};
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
    fn file(exported: &ExportedFile) -> io::Result<Self> {
        let path = exported.path();
        let file = File::open(path)?;
        let is = file.metadata()?;
        Ok(Self {
            name: name_of(&path.to_string_lossy()),
            mime: sniff_mime(path).unwrap_or_else(|| UNKNOWN_KIND.to_owned()),
            size: is.len(),
            mark: match exported.is_copy() {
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

    fn range(self, from: u64, len: Option<u64>) -> Body {
        let avail = self.size.saturating_sub(from);
        let end = from + len.map_or(avail, |len| len.min(avail));
        match self.is {
            Is::AFile(file) => file_range_body(file, from..end),
            Is::InMemory(bytes) => bytes.slice(from as usize..end as usize).into(),
        }
    }
}

impl LocalDevice {
    pub(super) async fn send_file(&self, asked: SendFile) -> Result<About, RpcError> {
        let SendFile { file, had, to } = asked;
        let its = self.outgoing(file).await?;
        let is_range = had.len.is_some();
        let (from, len) = if is_range {
            if had.bytes >= its.size && (had.mark.is_empty() || had.mark == its.mark) {
                (its.size, Some(0))
            } else if had.mark.is_empty() || had.mark == its.mark {
                let from = had.bytes;
                let len = had.len.map(|l| l.min(its.size.saturating_sub(from)));
                (from, len)
            } else {
                (0, had.len.map(|l| l.min(its.size)))
            }
        } else {
            let is_the_same = had.mark == its.mark && had.bytes <= its.size;
            (if is_the_same { had.bytes } else { 0 }, None)
        };
        let about = About {
            name: its.name.clone(),
            mime: its.mime.clone(),
            size: its.size,
            mark: its.mark.clone(),
            is_original: its.is_original,
            from,
            len,
        };
        let gateway_client = self.gateway_client().ok_or(NO_GATEWAY)?;
        let body = its.range(about.from, about.len);
        tokio::spawn(async move { gateway_client.forward_stream(&to, body).await });
        Ok(about)
    }

    async fn version(
        &self,
        thread: ThreadId,
        blob: BlobId,
        version: Version,
    ) -> Result<Outgoing, RpcError> {
        let its = self.worker().version(thread, blob, version).await?.here()?;
        Ok(Outgoing {
            is_original: its.is_original,
            ..Outgoing::in_memory(blob.to_string(), its.mime, its.bytes)
        })
    }

    async fn video(
        &self,
        thread: ThreadId,
        source: VideoSource,
        part: &str,
    ) -> Result<Outgoing, RpcError> {
        let part = VideoPart::parse(part)
            .ok_or_else(|| RpcError::new(RpcErrorKind::Other, "invalid video stream path"))?;
        match source {
            VideoSource::Linked { link } => {
                let linked = self.linked(thread, &link).await?;
                let exported = self
                    .take(thread, &linked, LARGEST_COPIED)
                    .await?
                    .map_err(why_not)?;
                let is_copy = exported.is_copy();
                let path = exported.path().to_owned();
                let p_meta = path.clone();
                let (size, mark, mime) = meh_telemetry::blocking(move || {
                    let meta = p_meta.metadata()?;
                    let size = meta.len();
                    let mark = if is_copy {
                        sum_of(&p_meta)?
                    } else {
                        mark_of(&meta)
                    };
                    let mime = sniff_mime(&p_meta).unwrap_or_else(|| UNKNOWN_KIND.to_owned());
                    Ok::<_, io::Error>((size, mark, mime))
                })
                .await
                .map_err(error_string)?
                .map_err(error_string)?;
                let key = format!("file:{thread}:{link}:{mark}");
                let served = self
                    .worker()
                    .media()
                    .video_file(key, path, is_copy, size, mime, part)
                    .await?;
                drop(exported);
                Ok(Outgoing::in_memory(served.name, served.mime, served.bytes))
            }
            VideoSource::Attached { blob } => {
                let gone = || RpcError::new(RpcErrorKind::Gone, "that file no longer exists");
                let (mime, bytes) = self.worker().blob(thread, blob)?.ok_or_else(gone)?;
                let size = bytes.len() as u64;
                let mark = icons::sum_of(&bytes);
                let key = format!("blob:{thread}:{blob}:{mark}");
                let served = self
                    .worker()
                    .media()
                    .video_bytes(key, bytes, size, mime, part)
                    .await?;
                Ok(Outgoing::in_memory(served.name, served.mime, served.bytes))
            }
        }
    }

    async fn outgoing(&self, file: Wanted) -> Result<Outgoing, RpcError> {
        match file {
            Wanted::Linked { thread, link } => {
                let linked = self.linked(thread, &link).await?;
                let exported = self
                    .take(thread, &linked, LARGEST_COPIED)
                    .await?
                    .map_err(why_not)?;
                let opened = meh_telemetry::blocking(move || Outgoing::file(&exported));
                Ok(opened.await.map_err(error_string)?.map_err(error_string)?)
            }
            Wanted::Attached { thread, blob } => {
                let gone = || RpcError::new(RpcErrorKind::Gone, "that file no longer exists");
                let (mime, bytes) = self.worker().blob(thread, blob)?.ok_or_else(gone)?;
                Ok(Outgoing::in_memory(blob.to_string(), mime, bytes))
            }
            Wanted::Preview { thread, blob } => self.version(thread, blob, Version::Preview).await,
            Wanted::Light { thread, blob } => self.version(thread, blob, Version::Light).await,
            Wanted::Video {
                thread,
                source,
                part,
            } => self.video(thread, source, &part).await,
            Wanted::Enclosed {
                thread,
                parcel,
                file,
            } => {
                let gone = || RpcError::new(RpcErrorKind::Gone, "it isn't being sent anymore");
                let (its, file) = self.offered_file(thread, parcel, file).ok_or_else(gone)?;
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
