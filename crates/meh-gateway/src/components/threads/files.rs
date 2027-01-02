use super::{State, queued_messages};
use crate::{
    Gateway, GatewayError, Result,
    shared::{
        access::Caller,
        api::{Sent, file_headers, keep_forever, where_it_runs},
        streams::passes,
    },
};
use axum::{
    body::{Body, Bytes},
    http::{HeaderValue, header},
};
use meh_daemon_common::media::{Found, Its};
use meh_link::{
    api::{
        files::{
            ABOUT, About, GetEnclosed, GetFile, GetVideo, Had, VideoPart, VideoSource, Wanted,
        },
        threads::{GetBlob, GetVersion, ThreadsThere, Version},
    },
    icons::sum_of,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::{BlobId, ThreadId};

fn in_memory(blob: BlobId, mime: String, bytes: Vec<u8>, had: &Had) -> (About, Body) {
    let size = bytes.len() as u64;
    let mark = sum_of(&bytes);
    let is_range = had.len.is_some();
    let is_the_same = (had.mark == mark || (is_range && had.mark.is_empty())) && had.bytes <= size;
    let from = if is_the_same { had.bytes } else { 0 };
    let len = if is_range {
        had.len.map(|l| l.min(size.saturating_sub(from)))
    } else {
        None
    };
    let end = from + len.unwrap_or_else(|| size.saturating_sub(from));
    let about = About {
        name: blob.to_string(),
        mime,
        size,
        mark,
        from,
        len,
        is_original: false,
    };
    let left = Bytes::from(bytes).slice(from as usize..end as usize);
    (about, left.into())
}

fn for_good(its: (About, Body)) -> Sent {
    let mut sent = described(its);
    keep_forever(&mut sent.headers);
    sent
}

pub async fn get_blob(gateway: Gateway, caller: Caller, asked: GetBlob) -> Result<Sent> {
    let GetBlob {
        thread,
        blob,
        from,
        mark,
        len,
    } = asked;
    let had = Had {
        bytes: from,
        mark,
        len,
    };
    let queued =
        gateway.with(|core| queued_messages::read_attachment(&core.view(), thread, blob))?;
    if let Some((mime, bytes)) = queued {
        return Ok(for_good(in_memory(blob, mime, bytes, &had)));
    }
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let wanted = Wanted::Attached { thread, blob };
    let its = passes(&gateway, Some(&caller), device, wanted, had).await?;
    Ok(for_good(its))
}

pub(super) async fn get_version(
    gateway: Gateway,
    caller: Caller,
    asked: GetVersion,
) -> Result<Sent> {
    let GetVersion {
        thread,
        blob,
        version,
        from,
        mark,
    } = asked;
    let had = Had {
        bytes: from,
        mark,
        len: None,
    };
    if let Some(its) = queued_attachment_version(&gateway, thread, blob, version).await? {
        let (mut about, body) = in_memory(blob, its.mime, its.bytes, &had);
        about.is_original = its.is_original;
        return Ok(for_good((about, body)));
    }
    let (device, wanted) = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        let info = view.index().workers.get(&device);
        let makes = |what: fn(&ThreadsThere) -> bool| info.is_some_and(|info| what(&info.threads));
        let wanted = match version {
            Version::Preview if makes(|its| its.makes_previews) => Wanted::Preview { thread, blob },
            Version::Preview => {
                let why = "that device doesn't support previews yet. Update meh there";
                return Err(GatewayError::from(RpcError::new(RpcErrorKind::TooOld, why)));
            }
            Version::Light if makes(|its| its.makes_light) => Wanted::Light { thread, blob },
            Version::Light => Wanted::Attached { thread, blob },
        };
        Ok((device, wanted))
    })?;
    let is_attached = matches!(wanted, Wanted::Attached { .. });
    let (mut about, body) = passes(&gateway, Some(&caller), device, wanted, had).await?;
    about.is_original |= is_attached;
    Ok(for_good((about, body)))
}

async fn queued_attachment_version(
    gateway: &Gateway,
    thread: ThreadId,
    blob: BlobId,
    version: Version,
) -> Result<Option<Its>> {
    let media = gateway.with(|core| {
        let view = core.view();
        let is_queued = queued_messages::has_attachment(&view, thread, blob)?;
        Ok::<_, GatewayError>(is_queued.then(|| view.mine::<State>().media.clone()))
    })?;
    let Some(media) = media else {
        return Ok(None);
    };
    let its = gateway.clone();
    let read =
        move || its.with(|core| queued_messages::read_attachment(&core.view(), thread, blob));
    match media.version(thread, blob, version, read).await? {
        Found::Gone => Ok(None),
        found => Ok(Some(found.here()?)),
    }
}

pub(super) async fn get_file(gateway: Gateway, caller: Caller, asked: GetFile) -> Result<Sent> {
    let GetFile {
        thread,
        link,
        from,
        mark,
        len,
    } = asked;
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let had = Had {
        bytes: from,
        mark,
        len,
    };
    let wanted = Wanted::Linked { thread, link };
    let its = passes(&gateway, Some(&caller), device, wanted, had).await?;
    Ok(described(its))
}

pub(super) async fn get_video(gateway: Gateway, caller: Caller, asked: GetVideo) -> Result<Sent> {
    let GetVideo {
        thread,
        blob,
        link,
        part,
    } = asked;
    if VideoPart::parse(&part).is_none() {
        return Err(GatewayError::from(RpcError::new(
            RpcErrorKind::Other,
            "invalid video stream path",
        )));
    }
    let (source, is_blob) = match (blob, link) {
        (Some(blob), None) => (VideoSource::Attached { blob }, true),
        (None, Some(link)) if !link.is_empty() => (VideoSource::Linked { link }, false),
        _ => {
            return Err(GatewayError::from(RpcError::new(
                RpcErrorKind::Other,
                "name either a blob or a file",
            )));
        }
    };
    let device = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        let supports = view
            .index()
            .workers
            .get(&device)
            .is_some_and(|info| info.threads.streams_video);
        if !supports {
            let why = "that device doesn't support video yet. Update meh there";
            return Err(GatewayError::from(RpcError::new(RpcErrorKind::TooOld, why)));
        }
        Ok(device)
    })?;
    let is_immutable = is_blob && part != "info.json";
    let wanted = Wanted::Video {
        thread,
        source,
        part,
    };
    let its = passes(&gateway, Some(&caller), device, wanted, Had::default()).await?;
    Ok(if is_immutable {
        for_good(its)
    } else {
        described(its)
    })
}

pub async fn enclosed(gateway: &Gateway, asked: GetEnclosed) -> Result<(About, Body)> {
    let GetEnclosed {
        thread,
        parcel,
        file,
        from,
        mark,
    } = asked;
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let had = Had {
        bytes: from,
        mark,
        len: None,
    };
    let wanted = Wanted::Enclosed {
        thread,
        parcel,
        file,
    };
    passes(gateway, None, device, wanted, had).await
}

pub fn described((about, body): (About, Body)) -> Sent {
    let mut headers = file_headers(&about.mime, about.left());
    let its = about.in_a_header().parse();
    headers.insert(ABOUT, its.expect("only letters, numbers and percent signs"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Sent { headers, body }
}
