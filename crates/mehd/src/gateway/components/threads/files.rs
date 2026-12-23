use super::{State, held};
use crate::{
    gateway::{
        Gateway, GatewayError, Result,
        shared::{
            access::Caller,
            api::{Sent, where_it_runs},
            streams::passes,
        },
    },
    media::{Found, Its},
};
use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderValue, header},
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        files::{ABOUT, About, GetEnclosed, GetFile, Had, UNKNOWN_KIND, Wanted},
        threads::{GetBlob, GetVersion, ThreadsThere, Version},
    },
    icons::sum_of,
};
use meh_proto::id::{BlobId, ThreadId};

fn kind(mime: &str) -> HeaderValue {
    let known = mime.parse().ok();
    known.unwrap_or(HeaderValue::from_static(UNKNOWN_KIND))
}

fn headers(mime: &str, bytes: u64) -> HeaderMap {
    let nosniff = HeaderValue::from_static("nosniff");
    HeaderMap::from_iter([
        (header::CONTENT_TYPE, kind(mime)),
        (header::CONTENT_LENGTH, bytes.into()),
        (header::X_CONTENT_TYPE_OPTIONS, nosniff),
    ])
}

fn in_memory(blob: BlobId, mime: String, bytes: Vec<u8>, had: &Had) -> (About, Body) {
    let mark = sum_of(&bytes);
    let is_the_same = had.mark == mark && had.bytes <= bytes.len() as u64;
    let from = if is_the_same { had.bytes } else { 0 };
    let about = About {
        name: blob.to_string(),
        mime,
        size: bytes.len() as u64,
        mark,
        from,
        is_original: false,
    };
    let left = Bytes::from(bytes).slice(from as usize..);
    (about, left.into())
}

fn for_good(its: (About, Body)) -> Sent {
    let mut sent = described(its);
    let forever = HeaderValue::from_static("private, max-age=31536000, immutable");
    sent.headers.insert(header::CACHE_CONTROL, forever);
    sent
}

pub async fn get_blob(gateway: Gateway, caller: Caller, asked: GetBlob) -> Result<Sent> {
    let GetBlob {
        thread,
        blob,
        from,
        mark,
    } = asked;
    let had = Had { bytes: from, mark };
    let held = gateway.with(|core| held::file(&core.view(), thread, blob))?;
    if let Some((mime, bytes)) = held {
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
    let had = Had { bytes: from, mark };
    if let Some(its) = version_of_held(&gateway, thread, blob, version).await? {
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
                let why = "that device makes no previews yet. Update meh there";
                return Err(GatewayError::from(Failure::new(FailureKind::TooOld, why)));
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

async fn version_of_held(
    gateway: &Gateway,
    thread: ThreadId,
    blob: BlobId,
    version: Version,
) -> Result<Option<Its>> {
    let media = gateway.with(|core| {
        let view = core.view();
        let is_held = held::has_file(&view, thread, blob)?;
        Ok::<_, GatewayError>(is_held.then(|| view.mine::<State>().media.clone()))
    })?;
    let Some(media) = media else {
        return Ok(None);
    };
    let its = gateway.clone();
    let read = move || its.with(|core| held::file(&core.view(), thread, blob));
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
    } = asked;
    let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
    let had = Had { bytes: from, mark };
    let wanted = Wanted::Linked { thread, link };
    let its = passes(&gateway, Some(&caller), device, wanted, had).await?;
    Ok(described(its))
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
    let had = Had { bytes: from, mark };
    let wanted = Wanted::Enclosed {
        thread,
        parcel,
        file,
    };
    passes(gateway, None, device, wanted, had).await
}

pub fn described((about, body): (About, Body)) -> Sent {
    let mut headers = headers(&about.mime, about.left());
    let its = about.in_a_header().parse();
    headers.insert(ABOUT, its.expect("only letters, numbers and percent signs"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Sent { headers, body }
}
