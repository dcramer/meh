use super::{LocalDevice, NO_GATEWAY, links::why_not};
use crate::habitat::{ExportedFile, sniff_mime};
use axum::body::{Body, Bytes};
use meh_daemon_common::{formatting::error_string, http_stream::file_range_body};
use meh_link::{
    api::{
        files::{About, UNKNOWN_KIND, Wanted},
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

    fn from(self, from: u64) -> Body {
        match self.is {
            Is::AFile(file) => file_range_body(file, from..self.size),
            Is::InMemory(bytes) => bytes.slice(from as usize..).into(),
        }
    }
}

impl LocalDevice {
    pub(super) async fn send_file(&self, asked: SendFile) -> Result<About, RpcError> {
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
        let gateway_client = self.gateway_client().ok_or(NO_GATEWAY)?;
        let body = its.from(about.from);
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
                let gone = || RpcError::new(RpcErrorKind::Gone, "that file is gone");
                let (mime, bytes) = self.worker().blob(thread, blob)?.ok_or_else(gone)?;
                Ok(Outgoing::in_memory(blob.to_string(), mime, bytes))
            }
            Wanted::Preview { thread, blob } => self.version(thread, blob, Version::Preview).await,
            Wanted::Light { thread, blob } => self.version(thread, blob, Version::Light).await,
            Wanted::Enclosed {
                thread,
                parcel,
                file,
            } => {
                let gone = || RpcError::new(RpcErrorKind::Gone, "it isn't being sent any more");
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
