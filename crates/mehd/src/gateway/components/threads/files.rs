use super::held;
use crate::gateway::{
    Gateway, Result,
    shared::{
        access::Caller,
        api::{Sent, where_it_runs},
        streams::passes,
    },
};
use axum::{
    body::Body,
    http::{HeaderMap, HeaderValue, header},
};
use meh_link::api::{
    files::{ABOUT, About, GetEnclosed, GetFile, Had, UNKNOWN_KIND, Wanted},
    threads::GetBlob,
};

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

pub async fn get_blob(gateway: Gateway, caller: Caller, asked: GetBlob) -> Result<Sent> {
    let GetBlob { thread, blob } = asked;
    let held = gateway.with(|core| held::file(&core.view(), thread, blob))?;
    let (mut headers, body) = match held {
        Some((mime, bytes)) => (headers(&mime, bytes.len() as u64), Body::from(bytes)),
        None => {
            let device = gateway.with(|core| where_it_runs(&core.view(), thread))?;
            let wanted = Wanted::Attached { thread, blob };
            let its = passes(&gateway, Some(&caller), device, wanted, Had::default());
            let (about, body) = its.await?;
            (headers(&about.mime, about.left()), body)
        }
    };
    let forever = HeaderValue::from_static("private, max-age=31536000, immutable");
    headers.insert(header::CACHE_CONTROL, forever);
    Ok(Sent { headers, body })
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
