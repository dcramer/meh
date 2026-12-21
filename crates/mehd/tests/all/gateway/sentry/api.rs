use super::{PROJECTS, paged};
use aws_lc_rs::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
use axum::{
    Json,
    body::{Body, Bytes},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const STREAMS: &str = "/api/0/pretend/streams/";
const CHUNKS: &str = "/api/0/organizations/acme/chunk-upload/";
const LARGEST_CHUNK: usize = 1024 * 1024;
const SINCE: &str = "2026-12-01T10:00:00.000000Z";
const ISSUES: u32 = 130;

#[derive(Default)]
pub struct Api {
    pub asked: Vec<String>,
    pub resolved: BTreeSet<u32>,
    pub uploaded: BTreeSet<String>,
    pub streams: Vec<UnboundedSender<Bytes>>,
}

struct Says(UnboundedReceiver<Bytes>);

impl futures_core::Stream for Says {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx).map(|said| said.map(Ok))
    }
}

fn refused(status: StatusCode, detail: &str) -> Response {
    (status, Json(json!({"detail": detail}))).into_response()
}

pub fn organization() -> Value {
    json!({"id": "1", "slug": "acme", "name": "Acme", "dateCreated": SINCE,
        "status": {"id": "active", "name": "active"}, "isEarlyAdopter": false,
        "require2FA": false, "avatar": {"avatarType": "letter_avatar", "avatarUuid": null},
        "features": ["open-membership"], "access": ["org:read", "event:write"],
        "links": {"organizationUrl": "https://acme.sentry.io", "regionUrl": "https://us.sentry.io"}})
}

pub fn project(at: u32) -> Value {
    json!({"id": at.to_string(), "slug": format!("shop-{at}"), "name": format!("Shop {at}"),
        "platform": "node", "dateCreated": SINCE, "isBookmarked": false, "isMember": true,
        "hasAccess": true, "features": [], "firstEvent": SINCE, "status": "active",
        "organization": organization()})
}

fn issue(at: u32, is_resolved: bool) -> Value {
    let status = if is_resolved {
        "resolved"
    } else {
        "unresolved"
    };
    json!({"id": (1000 + at).to_string(), "shortId": format!("SHOP-1-{at}"),
        "title": format!("TypeError: {at}"), "culprit": "checkout", "level": "error",
        "status": status, "statusDetails": {}, "substatus": null, "isPublic": false,
        "platform": "node", "project": {"id": "1", "slug": "shop-1", "name": "Shop 1",
            "platform": "node"}, "type": "error", "metadata": {"type": "TypeError",
            "value": at.to_string()}, "numComments": 0, "assignedTo": null, "count": "3",
        "userCount": 2, "firstSeen": SINCE, "lastSeen": SINCE, "logger": null,
        "annotations": [], "isBookmarked": false, "isSubscribed": false, "hasSeen": true,
        "permalink": format!("https://acme.sentry.io/issues/{}/", 1000 + at),
        "shareId": null, "stats": {"24h": []}})
}

fn number(path: &str, start: &str) -> Option<u32> {
    path.strip_prefix(start)?.strip_suffix('/')?.parse().ok()
}

fn parts(headers: &HeaderMap, body: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let kind = headers.get("content-type")?.to_str().ok()?;
    let boundary = kind.strip_prefix("multipart/form-data; boundary=")?;
    let boundary = format!("--{}", boundary.trim_matches('"'));
    let find = |text: &[u8], what: &[u8]| {
        let mut all = text.windows(what.len());
        all.position(|part| part == what)
    };
    let mut rest = &body[find(body, boundary.as_bytes())? + boundary.len()..];
    let mut all = vec![];
    while let Some(part) = rest.strip_prefix(b"\r\n") {
        let head = find(part, b"\r\n\r\n")?;
        let end = head + 4 + find(&part[head + 4..], format!("\r\n{boundary}").as_bytes())?;
        let about = String::from_utf8_lossy(&part[..head]).into_owned();
        all.push((about, part[head + 4..end].to_vec()));
        rest = &part[end + 2 + boundary.len()..];
    }
    Some(all)
}

impl Api {
    pub fn streams(&mut self) -> Response {
        let (tell, told) = unbounded_channel();
        self.streams.push(tell);
        let kind = [("content-type", "text/event-stream")];
        (kind, Body::from_stream(Says(told))).into_response()
    }

    fn takes_chunks(&mut self, headers: &HeaderMap, body: &[u8]) -> Response {
        let length = headers.get("content-length").map(|it| it.to_str().unwrap());
        assert!(length.is_none_or(|it| it == body.len().to_string()));
        let Some(parts) = parts(headers, body) else {
            return refused(StatusCode::BAD_REQUEST, "it isn't a form");
        };
        for (about, chunk) in parts {
            let is_zipped = about.contains("name=\"file_gzip\"");
            let chunk = match is_zipped {
                true => {
                    let mut plain = vec![];
                    let mut unzips = flate2::read::GzDecoder::new(&*chunk);
                    std::io::Read::read_to_end(&mut unzips, &mut plain).unwrap();
                    plain
                }
                false => chunk,
            };
            let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &chunk);
            let sum = sum
                .as_ref()
                .iter()
                .fold(String::new(), |sum, byte| format!("{sum}{byte:02x}"));
            if chunk.len() > LARGEST_CHUNK || !about.contains(&format!("filename=\"{sum}\"")) {
                return refused(StatusCode::BAD_REQUEST, "File hash does not match");
            }
            self.uploaded.insert(sum);
        }
        StatusCode::OK.into_response()
    }

    fn puts_together(&self, asked: &Value) -> Response {
        let chunks = asked["chunks"].as_array().unwrap().iter();
        let chunks = chunks.map(|it| it.as_str().unwrap().to_owned());
        let missing: Vec<_> = chunks.filter(|it| !self.uploaded.contains(it)).collect();
        let state = if missing.is_empty() {
            "ok"
        } else {
            "not_found"
        };
        Json(json!({"state": state, "missingChunks": missing, "detail": null})).into_response()
    }

    pub fn answers(
        &mut self,
        method: &Method,
        at: &url::Url,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Response {
        self.asked.push(format!("{method} {at}"));
        assert_eq!(headers["accept-encoding"], "identity");
        assert!(!headers.keys().any(|name| name.as_str().starts_with("meh-")));
        let path = at.path();
        if !path.ends_with('/') {
            return StatusCode::NOT_FOUND.into_response();
        }
        let kind = headers.get("content-type").map(|it| it.to_str().unwrap());
        let is_json = kind.is_some_and(|it| it.starts_with("application/json"));
        let asked = serde_json::from_slice(body).unwrap_or(Value::Null);
        let is_a_change = !matches!(*method, Method::GET | Method::HEAD);
        if is_a_change && path != CHUNKS && !(is_json && asked.is_object()) {
            return refused(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Unsupported media type");
        }
        let issues = "/api/0/organizations/acme/issues/";
        let project_at = path.strip_prefix("/api/0/projects/acme/shop-");
        let project_at = project_at.and_then(|it| it.strip_suffix('/')?.parse().ok());
        match (method.as_str(), path) {
            ("GET", "/api/0/organizations/acme/") => Json(organization()).into_response(),
            ("GET", _) if project_at.is_some_and(|at| at <= PROJECTS) => {
                Json(project(project_at.unwrap())).into_response()
            }
            ("GET", its) if its == issues => {
                let all = (1..=ISSUES).map(|at| issue(at, self.resolved.contains(&at)));
                paged(at, &all.collect::<Vec<_>>(), 100)
            }
            ("GET", "/api/0/organizations/acme/shortids/SHOP-1-7/") => {
                let its = issue(7, self.resolved.contains(&7));
                Json(json!({"organizationSlug": "acme", "projectSlug": "shop-1",
                    "groupId": "1007", "shortId": "SHOP-1-7", "group": its}))
                .into_response()
            }
            ("PUT", its) if number(its, issues).is_some() => {
                let at = number(its, issues).unwrap() - 1000;
                match asked["status"].as_str() {
                    Some("resolved") => self.resolved.insert(at),
                    Some("unresolved") => self.resolved.remove(&at),
                    _ => return refused(StatusCode::BAD_REQUEST, "Invalid status"),
                };
                Json(issue(at, self.resolved.contains(&at))).into_response()
            }
            ("GET", its) if number(its, issues).is_some() => {
                let at = number(its, issues).unwrap() - 1000;
                Json(issue(at, self.resolved.contains(&at))).into_response()
            }
            ("GET", CHUNKS) => Json(json!({
                "url": format!("https://us.sentry.io{CHUNKS}"), "chunkSize": LARGEST_CHUNK,
                "chunksPerRequest": 4, "maxFileSize": 2_147_483_648_u32,
                "maxRequestSize": 4 * LARGEST_CHUNK, "concurrency": 2, "hashAlgorithm": "sha1",
                "compression": ["gzip"], "accept": ["artifact_bundles", "artifact_bundles_v2"],
            }))
            .into_response(),
            ("POST", CHUNKS) => self.takes_chunks(headers, body),
            ("POST", "/api/0/organizations/acme/artifactbundle/assemble/") => {
                self.puts_together(&asked)
            }
            ("GET", "/api/0/organizations/acme/events/") => {
                Json(json!({"data": [], "meta": {"fields": {}, "units": {}}})).into_response()
            }
            ("GET", "/api/0/organizations/acme/members/") => {
                let why = "You do not have permission to perform this action.";
                refused(StatusCode::FORBIDDEN, why)
            }
            _ => {
                eprintln!(
                    "unknown: {method} {at} {}",
                    String::from_utf8_lossy(&body[..body.len().min(300)])
                );
                refused(
                    StatusCode::NOT_FOUND,
                    "The requested resource does not exist",
                )
            }
        }
    }
}
