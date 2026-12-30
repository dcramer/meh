use super::{
    NotShown,
    files::{parse_url, percent_decode},
};
use crate::{files::Linked, link::Link, thread_cache::Which};
use meh_link::{
    api::{
        files::{GetFile, GetVideo, UNKNOWN_KIND, VideoPart, VideoSource},
        threads::GetBlob,
    },
    client::ClientError,
};
use meh_proto::{
    cards,
    id::{BlobId, ThreadId},
    media::VideoInfo,
};
use std::time::Instant;

pub const VIDEO: &str = "/video/";
pub const PREVIEW: &str = "/preview/";
pub const LIGHT: &str = "/light/";
pub const ORIGINAL: &str = "/blob/";
pub const ICON: &str = "/icon/";
pub const RANGE_CHUNK_BYTES: u64 = 2 * 1024 * 1024;
const MAX_VIDEO_PART_BYTES: u64 = 16 * 1024 * 1024;
const MAX_OLD_WORKER_SKIP: u64 = 20 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServedMedia {
    pub status: u16,
    pub mime: String,
    pub bytes: Vec<u8>,
    pub content_range: Option<String>,
    pub accept_ranges: bool,
}

impl ServedMedia {
    pub fn ok(mime: String, bytes: Vec<u8>) -> Self {
        Self {
            status: 200,
            mime,
            bytes,
            content_range: None,
            accept_ranges: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoRequest {
    File {
        linked: Linked,
        part: String,
    },
    Blob {
        thread: ThreadId,
        blob: BlobId,
        part: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaRoute {
    Video(VideoRequest),
    File(Linked),
    Preview(Which),
    Light(Which),
    Blob(Which),
    Icon(String),
}

fn is_icon_sum(sum: &str) -> bool {
    !sum.is_empty()
        && sum.len() <= 128
        && sum
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

pub fn parse_route(path: &str) -> Option<MediaRoute> {
    if let Some(video) = parse_video_url(path) {
        return Some(MediaRoute::Video(video));
    }
    if let Some(linked) = parse_url(path) {
        return Some(MediaRoute::File(linked));
    }
    if let Some(which) = path.strip_prefix(PREVIEW).and_then(Which::read) {
        return Some(MediaRoute::Preview(which));
    }
    if let Some(which) = path.strip_prefix(LIGHT).and_then(Which::read) {
        return Some(MediaRoute::Light(which.light()));
    }
    if let Some(which) = path.strip_prefix(ORIGINAL).and_then(Which::read) {
        return Some(MediaRoute::Blob(which));
    }
    if let Some(sum) = path.strip_prefix(ICON).filter(|sum| is_icon_sum(sum)) {
        return Some(MediaRoute::Icon(sum.to_owned()));
    }
    None
}

pub fn parse_video_url(path: &str) -> Option<VideoRequest> {
    let rest = path.strip_prefix(VIDEO)?;
    if let Some(rest) = rest.strip_prefix("file/") {
        let (thread, rest) = rest.split_once('/')?;
        let thread = thread.parse().ok()?;
        let (encoded_path, part) = rest.split_once('/')?;
        let decoded = percent_decode(encoded_path)?;
        if decoded.is_empty() || VideoPart::parse(part).is_none() {
            return None;
        }
        return Some(VideoRequest::File {
            linked: Linked {
                thread,
                path: decoded,
            },
            part: part.to_owned(),
        });
    }
    if let Some(rest) = rest.strip_prefix("blob/") {
        let (thread, rest) = rest.split_once('/')?;
        let thread = thread.parse().ok()?;
        let (blob, part) = rest.split_once('/')?;
        let blob = blob.parse().ok()?;
        VideoPart::parse(part)?;
        return Some(VideoRequest::Blob {
            thread,
            blob,
            part: part.to_owned(),
        });
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByteRange {
    FromTo(u64, u64),
    From(u64),
    Suffix(u64),
}

pub fn parse_http_range(header: &str) -> Option<ByteRange> {
    let spec = header.trim().strip_prefix("bytes=")?.trim();
    if spec.contains(',') {
        return None;
    }
    let (start, end) = spec.split_once('-')?;
    let (start, end) = (start.trim(), end.trim());
    if start.is_empty() {
        let suffix = end.parse::<u64>().ok()?;
        return (suffix > 0).then_some(ByteRange::Suffix(suffix));
    }
    let start = start.parse::<u64>().ok()?;
    if end.is_empty() {
        return Some(ByteRange::From(start));
    }
    let end = end.parse::<u64>().ok()?;
    (end >= start).then_some(ByteRange::FromTo(start, end))
}

fn resolve_bounds(range: ByteRange, total: u64, cap: Option<u64>) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let (start, mut end) = match range {
        ByteRange::FromTo(s, e) => {
            if s >= total {
                return None;
            }
            (s, e.min(total - 1))
        }
        ByteRange::From(s) => {
            if s >= total {
                return None;
            }
            (s, total - 1)
        }
        ByteRange::Suffix(n) => {
            let s = total.saturating_sub(n);
            (s, total - 1)
        }
    };
    if let Some(cap) = cap
        && cap > 0
    {
        end = end.min(start.saturating_add(cap - 1));
    }
    Some((start, end))
}

pub fn slice_bytes(
    mime: String,
    bytes: Vec<u8>,
    range_header: Option<&str>,
) -> Result<ServedMedia, NotShown> {
    let Some(raw) = range_header else {
        return Ok(ServedMedia::ok(mime, bytes));
    };
    let Some(range) = parse_http_range(raw) else {
        return Ok(ServedMedia::ok(mime, bytes));
    };
    let total = bytes.len() as u64;
    let Some((start, end)) = resolve_bounds(range, total, None) else {
        return Err(NotShown::RangeNotSatisfiable);
    };
    let slice = bytes[start as usize..=(end as usize)].to_vec();
    Ok(ServedMedia {
        status: 206,
        mime,
        bytes: slice,
        content_range: Some(format!("bytes {start}-{end}/{total}")),
        accept_ranges: true,
    })
}

fn inject_initial_bps(bytes: Vec<u8>, estimated_bps: Option<u64>) -> Vec<u8> {
    let Some(bps) = estimated_bps.filter(|bps| *bps > 0) else {
        return bytes;
    };
    let Ok(mut info) = serde_json::from_slice::<VideoInfo>(&bytes) else {
        return bytes;
    };
    if info.initial_bps.is_none() {
        info.initial_bps = Some(bps);
        return serde_json::to_vec(&info).unwrap_or(bytes);
    }
    bytes
}

pub async fn fetch_video_part(
    link: &Link,
    thread: ThreadId,
    source: VideoSource,
    part: String,
    range_header: Option<String>,
) -> Result<ServedMedia, NotShown> {
    let parsed_part = VideoPart::parse(&part);
    let is_info = matches!(parsed_part, Some(VideoPart::Info));
    let measure_bandwidth = matches!(
        parsed_part,
        Some(VideoPart::Init { .. } | VideoPart::Segment { .. })
    );
    let (blob, file_link) = match source {
        VideoSource::Attached { blob } => (Some(blob), None),
        VideoSource::Linked { link } => (None, Some(link)),
    };
    let asked = GetVideo {
        thread,
        blob,
        link: file_link,
        part,
    };
    let mut coming = link.passed(&asked).await.map_err(NotShown::from)?;
    let started = Instant::now();
    let about = coming.about().clone();
    if about.left() > MAX_VIDEO_PART_BYTES {
        return Err(NotShown::NotNow);
    }
    let mut bytes = Vec::with_capacity(about.left() as usize);
    while let Some(more) = coming.more().await.map_err(NotShown::from)? {
        if bytes.len() as u64 + more.len() as u64 > MAX_VIDEO_PART_BYTES {
            return Err(NotShown::NotNow);
        }
        bytes.extend(more);
    }
    if bytes.len() as u64 != about.left() {
        return Err(NotShown::NotNow);
    }
    if measure_bandwidth {
        link.bandwidth()
            .record(thread, bytes.len() as u64, started.elapsed());
    }
    if is_info {
        bytes = inject_initial_bps(bytes, link.bandwidth().estimated_bps(thread));
    }
    slice_bytes(about.mime, bytes, range_header.as_deref())
}

async fn read_range_from_stream(
    link: &Link,
    thread: ThreadId,
    started: Instant,
    mut coming: crate::link::Passing,
    fallback_mime: &str,
    range: ByteRange,
) -> Result<ServedMedia, NotShown> {
    let about = coming.about().clone();
    let total = about.size;
    let Some((start, end)) = resolve_bounds(range, total, Some(RANGE_CHUNK_BYTES)) else {
        return Err(NotShown::RangeNotSatisfiable);
    };
    let wanted_len = (end - start + 1) as usize;
    let mime = match about.mime.as_str() {
        "" | UNKNOWN_KIND => fallback_mime.to_owned(),
        m => m.to_owned(),
    };
    if about.from > start {
        return Err(NotShown::NotNow);
    }
    let mut skip = start - about.from;
    if skip > MAX_OLD_WORKER_SKIP {
        return Err(NotShown::NotNow);
    }
    let mut received = 0_u64;
    let mut out = Vec::with_capacity(wanted_len);
    while out.len() < wanted_len {
        let Some(more) = coming.more().await.map_err(NotShown::from)? else {
            break;
        };
        received = received.saturating_add(more.len() as u64);
        let slice = if skip > 0 {
            if skip >= more.len() as u64 {
                skip -= more.len() as u64;
                continue;
            }
            let s = skip as usize;
            skip = 0;
            &more[s..]
        } else {
            &more[..]
        };
        let need = wanted_len - out.len();
        out.extend_from_slice(&slice[..slice.len().min(need)]);
    }
    if out.is_empty() {
        return Err(NotShown::NotNow);
    }
    link.bandwidth().record(thread, received, started.elapsed());
    let actual_end = start + out.len() as u64 - 1;
    Ok(ServedMedia {
        status: 206,
        mime,
        bytes: out,
        content_range: Some(format!("bytes {start}-{actual_end}/{total}")),
        accept_ranges: true,
    })
}

fn initial_request_bounds(range: ByteRange) -> (u64, u64) {
    match range {
        ByteRange::FromTo(s, e) => {
            let len = (e.saturating_sub(s) + 1).min(RANGE_CHUNK_BYTES);
            (s, len)
        }
        ByteRange::From(s) => (s, RANGE_CHUNK_BYTES),
        ByteRange::Suffix(_) => (0, 1),
    }
}

pub async fn fetch_file_range(
    link: &Link,
    linked: Linked,
    range_header: &str,
) -> Result<ServedMedia, NotShown> {
    let Some(range) = parse_http_range(range_header) else {
        return fetch_whole_file(link, linked).await;
    };
    let thread = linked.thread;
    let fallback_mime = cards::mime_of(&linked.path).unwrap_or(UNKNOWN_KIND);
    let (from, len) = initial_request_bounds(range);
    let asked = GetFile {
        thread,
        link: linked.path.clone(),
        from,
        mark: String::new(),
        len: Some(len),
    };
    let coming = link.passed(&asked).await.map_err(NotShown::from)?;
    let started = Instant::now();
    let about = coming.about().clone();
    let Some((start, end)) = resolve_bounds(range, about.size, Some(RANGE_CHUNK_BYTES)) else {
        return Err(NotShown::RangeNotSatisfiable);
    };
    if about.from == 0 && start > 0 && !about.mark.is_empty() && about.len.is_none() {
        drop(coming);
        let resumed = GetFile {
            thread,
            link: linked.path,
            from: start,
            mark: about.mark,
            len: Some(end - start + 1),
        };
        let coming = link.passed(&resumed).await.map_err(NotShown::from)?;
        let started = Instant::now();
        return read_range_from_stream(
            link,
            thread,
            started,
            coming,
            fallback_mime,
            ByteRange::FromTo(start, end),
        )
        .await;
    }
    if let ByteRange::Suffix(_) = range {
        drop(coming);
        let asked = GetFile {
            thread,
            link: linked.path,
            from: start,
            mark: about.mark,
            len: Some(end - start + 1),
        };
        let coming = link.passed(&asked).await.map_err(NotShown::from)?;
        let started = Instant::now();
        return read_range_from_stream(
            link,
            thread,
            started,
            coming,
            fallback_mime,
            ByteRange::FromTo(start, end),
        )
        .await;
    }
    read_range_from_stream(link, thread, started, coming, fallback_mime, range).await
}

async fn fetch_whole_file(link: &Link, linked: Linked) -> Result<ServedMedia, NotShown> {
    let thread = linked.thread;
    let fallback_mime = cards::mime_of(&linked.path).unwrap_or(UNKNOWN_KIND);
    let mut coming = link.passed(&linked.asked()).await.map_err(NotShown::from)?;
    let started = Instant::now();
    let about = coming.about().clone();
    if about.left() > crate::files::LARGEST_VIEWED {
        return Err(NotShown::NotNow);
    }
    let mime = match about.mime.as_str() {
        "" | UNKNOWN_KIND => fallback_mime.to_owned(),
        m => m.to_owned(),
    };
    let mut bytes = Vec::with_capacity(about.left() as usize);
    while let Some(more) = coming.more().await.map_err(NotShown::from)? {
        bytes.extend(more);
    }
    link.bandwidth()
        .record(thread, bytes.len() as u64, started.elapsed());
    Ok(ServedMedia::ok(mime, bytes))
}

pub async fn fetch_blob_range(
    link: &Link,
    thread: ThreadId,
    blob: BlobId,
    range_header: &str,
) -> Result<ServedMedia, NotShown> {
    let Some(range) = parse_http_range(range_header) else {
        return fetch_whole_blob(link, thread, blob).await;
    };
    let (from, len) = initial_request_bounds(range);
    let asked = GetBlob {
        thread,
        blob,
        from,
        mark: String::new(),
        len: Some(len),
    };
    let coming = link
        .passed(&asked)
        .await
        .map_err(|e: ClientError| NotShown::from(e))?;
    let started = Instant::now();
    let about = coming.about().clone();
    let Some((start, end)) = resolve_bounds(range, about.size, Some(RANGE_CHUNK_BYTES)) else {
        return Err(NotShown::RangeNotSatisfiable);
    };
    if about.from == 0 && start > 0 && !about.mark.is_empty() && about.len.is_none() {
        drop(coming);
        let resumed = GetBlob {
            thread,
            blob,
            from: start,
            mark: about.mark,
            len: Some(end - start + 1),
        };
        let coming = link.passed(&resumed).await.map_err(NotShown::from)?;
        let started = Instant::now();
        return read_range_from_stream(
            link,
            thread,
            started,
            coming,
            UNKNOWN_KIND,
            ByteRange::FromTo(start, end),
        )
        .await;
    }
    if let ByteRange::Suffix(_) = range {
        drop(coming);
        let asked = GetBlob {
            thread,
            blob,
            from: start,
            mark: about.mark,
            len: Some(end - start + 1),
        };
        let coming = link.passed(&asked).await.map_err(NotShown::from)?;
        let started = Instant::now();
        return read_range_from_stream(
            link,
            thread,
            started,
            coming,
            UNKNOWN_KIND,
            ByteRange::FromTo(start, end),
        )
        .await;
    }
    read_range_from_stream(link, thread, started, coming, UNKNOWN_KIND, range).await
}

async fn fetch_whole_blob(
    link: &Link,
    thread: ThreadId,
    blob: BlobId,
) -> Result<ServedMedia, NotShown> {
    let asked = GetBlob {
        thread,
        blob,
        from: 0,
        mark: String::new(),
        len: None,
    };
    let mut coming = link.passed(&asked).await.map_err(NotShown::from)?;
    let started = Instant::now();
    let about = coming.about().clone();
    if about.left() > crate::files::LARGEST_VIEWED {
        return Err(NotShown::NotNow);
    }
    let mut bytes = Vec::with_capacity(about.left() as usize);
    while let Some(more) = coming.more().await.map_err(NotShown::from)? {
        bytes.extend(more);
    }
    link.bandwidth()
        .record(thread, bytes.len() as u64, started.elapsed());
    Ok(ServedMedia::ok(about.mime, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_media_routes_and_rejects_traversal() {
        let thread = ThreadId::made_at(7);
        let blob = BlobId::made_at(9);
        let file_url = format!("/video/file/{thread}/%2Ftmp%2Fmy%20clip.mp4/v/720p/seg-0.m4s");
        assert_eq!(
            parse_route(&file_url),
            Some(MediaRoute::Video(VideoRequest::File {
                linked: Linked {
                    thread,
                    path: "/tmp/my clip.mp4".into(),
                },
                part: "v/720p/seg-0.m4s".into(),
            }))
        );
        let blob_url = format!("/video/blob/{thread}/{blob}/info.json");
        assert_eq!(
            parse_route(&blob_url),
            Some(MediaRoute::Video(VideoRequest::Blob {
                thread,
                blob,
                part: "info.json".into(),
            }))
        );
        assert!(matches!(
            parse_route(&format!("/file/{thread}/a.mp3")),
            Some(MediaRoute::File(_))
        ));
        assert!(matches!(
            parse_route(&format!("/preview/{thread}/{blob}")),
            Some(MediaRoute::Preview(_))
        ));
        assert!(matches!(
            parse_route(&format!("/light/{thread}/{blob}")),
            Some(MediaRoute::Light(_))
        ));
        assert!(matches!(
            parse_route(&format!("/blob/{thread}/{blob}")),
            Some(MediaRoute::Blob(_))
        ));
        assert_eq!(
            parse_route(&format!("/video/file/{thread}/a.mp4/../secret")),
            None
        );
        assert_eq!(
            parse_route("/icon/abc123_def-0"),
            Some(MediaRoute::Icon("abc123_def-0".into()))
        );
        assert_eq!(parse_route("/icon/"), None);
        assert_eq!(parse_route("/icon/../secret"), None);
        assert_eq!(parse_route("/icon/a/b"), None);
    }

    #[test]
    fn injects_initial_bps_into_info_json() {
        let info = VideoInfo::range_only(123, "video/mp4".into());
        let raw = serde_json::to_vec(&info).unwrap();
        let out = inject_initial_bps(raw, Some(4_500_000));
        let parsed: VideoInfo = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed.initial_bps, Some(4_500_000));

        let with_null = br#"{"mode":"range","duration":0,"width":0,"height":0,"has_audio":false,"segment_duration":4,"segments":0,"variants":[],"size":0,"mime":"video/mp4","initial_bps":null}"#.to_vec();
        let out = inject_initial_bps(with_null, Some(2_000_000));
        let parsed: VideoInfo = serde_json::from_slice(&out).unwrap();
        assert_eq!(parsed.initial_bps, Some(2_000_000));
    }

    #[test]
    fn parses_and_slices_http_byte_ranges() {
        assert_eq!(parse_http_range("bytes=0-1"), Some(ByteRange::FromTo(0, 1)));
        assert_eq!(parse_http_range("bytes=100-"), Some(ByteRange::From(100)));
        assert_eq!(parse_http_range("bytes=-50"), Some(ByteRange::Suffix(50)));
        assert_eq!(parse_http_range("bytes=5-2"), None);
        assert_eq!(parse_http_range("bytes=0-1, 2-3"), None);

        let data = b"0123456789".to_vec();
        let sliced = slice_bytes("video/mp4".into(), data.clone(), Some("bytes=2-5")).unwrap();
        assert_eq!(sliced.status, 206);
        assert_eq!(sliced.bytes, b"2345");
        assert_eq!(sliced.content_range.as_deref(), Some("bytes 2-5/10"));

        let suffix = slice_bytes("video/mp4".into(), data.clone(), Some("bytes=-3")).unwrap();
        assert_eq!(suffix.bytes, b"789");
        assert_eq!(suffix.content_range.as_deref(), Some("bytes 7-9/10"));

        let oob = slice_bytes("video/mp4".into(), data, Some("bytes=20-30"));
        assert_eq!(oob, Err(NotShown::RangeNotSatisfiable));
    }
}
