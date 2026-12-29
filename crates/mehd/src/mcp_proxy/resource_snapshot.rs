use super::{McpProxy, Server, ServerTarget, server_connection};
use crate::{
    habitat::{cant_show, sniff_mime},
    local_device::LocalDevice,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_cards::{detect_image_mime, is_one};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    rpc::RpcError,
    servers::{CONNECTORS, CONNECTORS_BEFORE},
    shared::McpServer,
};
use meh_proto::{
    cards::{Kind, ending_of, mime_of, plain},
    content::{Block, MODEL, ResourceOrigin},
    event::EventKind,
    folder::Place,
    id::ThreadId,
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;

const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RESOURCE_BYTES: usize = 20 * 1024 * 1024;
const MAX_RESOURCE_BASE64_BYTES: usize = (MAX_RESOURCE_BYTES / 3 + 2) * 4;
const MAX_ORIGINS_PER_THREAD: usize = 4096;
const MAX_FILENAME_BYTES: usize = 180;

pub(super) fn capture_resource_links(result: &Value) -> Vec<(usize, String)> {
    let Some(items) = result["content"].as_array() else {
        return vec![];
    };
    items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            (item["type"].as_str() == Some("resource_link"))
                .then(|| item["uri"].as_str().map(|uri| (index, uri.to_owned())))
                .flatten()
        })
        .collect()
}

fn starts_with_ascii_ci(value: &str, prefix: &[u8]) -> bool {
    value
        .as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn is_web_or_mail_uri(uri: &str) -> bool {
    let trimmed = uri.trim_start();
    starts_with_ascii_ci(trimmed, b"http://")
        || starts_with_ascii_ci(trimmed, b"https://")
        || starts_with_ascii_ci(trimmed, b"mailto:")
}

fn is_file_uri(uri: &str) -> bool {
    starts_with_ascii_ci(uri.trim_start(), b"file:")
}

fn hello_supports_resources(hello: &Value) -> bool {
    hello["capabilities"]["resources"].is_object()
}

impl McpProxy {
    pub(super) fn record_tool_resource_links(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server: &Server,
        target: &ServerTarget,
        captured: Vec<(usize, String)>,
        result: &Value,
    ) {
        if captured.is_empty() {
            return;
        }
        if !self
            .cached_supports_resources(local_device, thread, server, target)
            .unwrap_or(false)
        {
            return;
        }
        let Some(items) = result["content"].as_array() else {
            return;
        };
        let leads = server.config.leads();
        let mut to_record = Vec::new();
        for (index, original_uri) in captured {
            if is_web_or_mail_uri(&original_uri) {
                continue;
            }
            let Some(displayed_uri) = items
                .get(index)
                .filter(|item| item["type"].as_str() == Some("resource_link"))
                .and_then(|item| item["uri"].as_str())
            else {
                continue;
            };
            to_record.push((
                displayed_uri.to_owned(),
                ResourceOrigin {
                    server: target.name.clone(),
                    leads: Some(leads.clone()),
                    uri: original_uri,
                },
            ));
        }
        self.push_resource_origins(thread, to_record);
    }

    pub async fn record_replayed_tool_resource_links(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server_name: &str,
        params: &Value,
        result: &Value,
    ) {
        if result["isError"] == true {
            return;
        }
        let links = capture_resource_links(result);
        if links.is_empty() {
            return;
        }
        let Some(tool_name) = params["name"].as_str() else {
            return;
        };
        let Some((config, scheme, merged_supports)) = self
            .resolve_replayed_tool_target(local_device, thread, server_name, tool_name)
            .await
        else {
            return;
        };
        let supports = match merged_supports {
            Some(supported) => supported,
            None => {
                let target = ServerTarget::for_config(&config);
                self.get_capabilities(local_device, thread, &target)
                    .await
                    .is_ok_and(|caps| hello_supports_resources(&caps.hello))
            }
        };
        if !supports {
            return;
        }
        let leads = config.leads();
        let prefix = scheme.map(|scheme| format!("{scheme}+"));
        let mut to_record = Vec::new();
        for (_, displayed_uri) in links {
            let original_uri = match &prefix {
                Some(prefix) => displayed_uri
                    .strip_prefix(prefix.as_str())
                    .unwrap_or(&displayed_uri)
                    .to_owned(),
                None => displayed_uri.clone(),
            };
            if is_web_or_mail_uri(&original_uri) {
                continue;
            }
            to_record.push((
                displayed_uri,
                ResourceOrigin {
                    server: config.name.clone(),
                    leads: Some(leads.clone()),
                    uri: original_uri,
                },
            ));
        }
        self.push_resource_origins(thread, to_record);
    }

    fn push_resource_origins(&self, thread: ThreadId, records: Vec<(String, ResourceOrigin)>) {
        if records.is_empty() {
            return;
        }
        let mut origins = self.resource_origins.lock().unwrap();
        let entries = origins.entry(thread).or_default();
        for record in records {
            if entries.len() >= MAX_ORIGINS_PER_THREAD {
                entries.pop_front();
            }
            entries.push_back(record);
        }
    }

    pub fn resolve_resource_origin(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        mcp_server: &str,
        mcp_tool: &str,
        uri: &str,
    ) -> Option<ResourceOrigin> {
        let config = self.resolve_tool_config(local_device, thread, mcp_server, mcp_tool)?;
        let expected_leads = config.leads();
        let origins = self.resource_origins.lock().unwrap();
        let entries = origins.get(&thread)?;
        entries.iter().rev().find_map(|(displayed, origin)| {
            (displayed == uri && origin.leads.as_deref() == Some(expected_leads.as_str()))
                .then(|| origin.clone())
        })
    }

    fn cached_supports_resources(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server: &Server,
        target: &ServerTarget,
    ) -> Option<bool> {
        if let Some(hello) = server.connection.hello() {
            return Some(hello_supports_resources(hello));
        }
        if let Some(caps) = local_device.connectors().learned(&server.config) {
            return Some(hello_supports_resources(&caps.hello));
        }
        {
            let merged = self.merged.lock().unwrap();
            for name in [CONNECTORS, CONNECTORS_BEFORE] {
                if let Some(cell) = merged.get(&(thread, name.to_owned()))
                    && let Some(merged_server) = cell.get()
                    && let Some(supported) = merged_server.backend_supports_resources(target)
                {
                    return Some(supported);
                }
            }
        }
        if let Some(advertised) = self
            .advertised
            .lock()
            .unwrap()
            .get(&(thread, target.name.clone()))
        {
            return Some(hello_supports_resources(&advertised.hello));
        }
        None
    }

    async fn ensure_supports_resources(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        server: &Server,
        target: &ServerTarget,
    ) -> Result<(), RpcError> {
        let supported = match self.cached_supports_resources(local_device, thread, server, target) {
            Some(supported) => supported,
            None => {
                let (hello, _) =
                    server_connection::discover_gateway_server(local_device, thread, target)
                        .await
                        .map_err(|why| RpcError::from(why.for_whoever_called().message))?;
                hello_supports_resources(&hello)
            }
        };
        if !supported {
            return Err(format!("{} doesn't serve resources", target.name).into());
        }
        Ok(())
    }

    pub async fn open_resource(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        block_ref: (u64, usize),
    ) -> Result<Place, RpcError> {
        let local_device = local_device.clone();
        let task = async move {
            let mcp_proxy = local_device.mcp_proxy();
            mcp_proxy
                .dispatch_open_resource(&local_device, thread, block_ref)
                .await
        };
        let result = self.spawn_tracked(thread, task).await;
        result.unwrap_or_else(|_| Err("it was stopped".into()))
    }

    async fn dispatch_open_resource(
        &self,
        local_device: &LocalDevice,
        thread: ThreadId,
        (seq, index): (u64, usize),
    ) -> Result<Place, RpcError> {
        let worker = local_device.worker();
        let event = worker
            .opened_after(thread, seq.saturating_sub(1), 1)
            .map_err(error_string)?
            .pop();
        let block = event
            .filter(|event| event.seq == seq)
            .and_then(|event| match event.kind {
                EventKind::Step(step) => step.result.into_iter().nth(index),
                _ => None,
            });
        let Some(Block::ResourceLink {
            name: block_name,
            mime: block_mime,
            resource: Some(origin),
            ..
        }) = block
        else {
            return Err("there's no resource there".into());
        };
        let lock = self
            .resource_locks
            .lock()
            .unwrap()
            .get((thread, seq, index));
        let guard = lock.lock_owned().await;
        let files = local_device.home().files();
        if let Some((existing, saved_mime)) = files.find_resource(thread, seq, index)
            && local_device.is_valid_resource_snapshot(thread, &existing)
        {
            drop(guard);
            return place_for_snapshot(existing, saved_mime.or(block_mime)).await;
        }
        if worker
            .summary(thread)
            .map_err(error_string)?
            .archived
            .is_some()
        {
            return Err("this thread is archived. Restore it to open its resources".into());
        }
        let target = ServerTarget {
            name: origin.server.clone(),
            route_key: origin.leads.clone(),
        };
        let Some(config) = local_device.serves_as(thread, &target) else {
            return Err(
                format!("{} isn't available in this thread any more", origin.server).into(),
            );
        };
        if matches!(config.server, McpServer::Command { .. }) && is_file_uri(&origin.uri) {
            let check_device = local_device.clone();
            let uri = origin.uri.clone();
            meh_telemetry::blocking(move || check_device.check_local_resource_uri(thread, &uri))
                .await
                .map_err(error_string)??;
        }
        let target = ServerTarget::for_config(&config);
        let server = self
            .connect_server(local_device, thread, &target)
            .await
            .map_err(|why| RpcError::from(why.for_whoever_called().message))?;
        self.ensure_supports_resources(local_device, thread, &server, &target)
            .await?;
        let read = self.send_to_server(
            server,
            local_device,
            thread,
            &target,
            "resources/read",
            json!({"uri": origin.uri}).into(),
        );
        let reply = timeout(FETCH_TIMEOUT, read)
            .await
            .map_err(|_| RpcError::from("reading it took too long"))?
            .map_err(|why| RpcError::from(why.for_whoever_called().message))?;
        let parsed = parse_resource_reply(&reply, &origin.uri, &block_name, block_mime.as_deref())?;
        let filename = snapshot_filename(&block_name, &origin.uri, &parsed.mime);
        let saved_mime = parsed.mime.clone();
        let mime_for_disk = saved_mime.clone();
        let bytes = parsed.bytes;
        let files = files.clone();
        let worker_check = worker.clone();
        let saved = meh_telemetry::blocking(move || {
            let _hold = guard;
            if worker_check.summary(thread).is_err() {
                return Err(std::io::Error::other("that thread is gone"));
            }
            files.save_resource(thread, seq, index, &filename, &bytes, &mime_for_disk)
        })
        .await
        .map_err(error_string)?
        .map_err(|error| RpcError::from(format!("couldn't save that resource: {error}")))?;
        place_for_snapshot(saved, Some(saved_mime)).await
    }
}

struct ParsedResource {
    bytes: Vec<u8>,
    mime: String,
}

fn parse_resource_reply(
    reply: &Value,
    expected_uri: &str,
    block_name: &str,
    block_mime: Option<&str>,
) -> Result<ParsedResource, RpcError> {
    let contents = reply["contents"]
        .as_array()
        .ok_or_else(|| RpcError::from("that resource is empty"))?;
    if contents.is_empty() {
        return Err("that resource is empty".into());
    }
    let matching: Vec<&Value> = contents
        .iter()
        .filter(|item| item["uri"].as_str() == Some(expected_uri))
        .collect();
    let entry = match matching.len() {
        1 => matching[0],
        n if n > 1 => {
            return Err("that resource returned multiple items, which meh can't open".into());
        }
        _ if contents.len() == 1 => &contents[0],
        _ => return Err("that resource returned multiple items, which meh can't open".into()),
    };
    let text = entry.get("text").and_then(Value::as_str);
    let blob = entry.get("blob").and_then(Value::as_str);
    let (bytes, is_text) = match (text, blob) {
        (Some(_), Some(_)) => return Err("that resource is malformed".into()),
        (None, None) => return Err("that resource is empty".into()),
        (Some(text), None) => {
            if text.len() > MAX_RESOURCE_BYTES {
                return Err("that resource is too big to open".into());
            }
            (text.as_bytes().to_vec(), true)
        }
        (None, Some(blob)) => {
            if blob.len() > MAX_RESOURCE_BASE64_BYTES {
                return Err("that resource is too big to open".into());
            }
            let bytes = STANDARD
                .decode(blob)
                .map_err(|_| RpcError::from("that resource is damaged"))?;
            if bytes.len() > MAX_RESOURCE_BYTES {
                return Err("that resource is too big to open".into());
            }
            (bytes, false)
        }
    };
    let entry_mime = entry["mimeType"]
        .as_str()
        .map(str::trim)
        .filter(|mime| !mime.is_empty());
    let block_mime = block_mime.map(str::trim).filter(|mime| !mime.is_empty());
    let mime = entry_mime
        .or(block_mime)
        .map(str::to_owned)
        .or_else(|| detect_image_mime(&bytes).map(str::to_owned))
        .or_else(|| is_one(&bytes).then(|| MODEL.to_owned()))
        .or_else(|| mime_of(block_name).map(str::to_owned))
        .or_else(|| mime_of(expected_uri).map(str::to_owned))
        .unwrap_or_else(|| match is_text {
            true => "text/plain".to_owned(),
            false => "application/octet-stream".to_owned(),
        });
    Ok(ParsedResource { bytes, mime })
}

async fn place_for_snapshot(
    path: std::path::PathBuf,
    preferred_mime: Option<String>,
) -> Result<Place, RpcError> {
    let display = path.to_string_lossy().into_owned();
    let (saves, sniffed) = meh_telemetry::blocking(move || (cant_show(&path), sniff_mime(&path)))
        .await
        .map_err(error_string)?;
    let mime = preferred_mime.or(sniffed);
    Ok(Place {
        path: display,
        line: None,
        saves,
        mime,
    })
}

fn snapshot_filename(name: &str, uri: &str, mime: &str) -> String {
    let raw = match name.trim() {
        "" => last_uri_segment(uri),
        name => name.to_owned(),
    };
    let cleaned = sanitize_filename(&raw);
    let plain_mime = plain(mime);
    let Some(ext) = extension_for_mime(&plain_mime) else {
        return cleaned;
    };
    let has_ending = ending_of(&cleaned).is_some();
    let existing_mime = mime_of(&cleaned);
    let equivalent_ext = existing_mime.is_some_and(|known| extension_for_mime(known) == Some(ext));
    let text_with_text_ext = plain_mime == "text/plain"
        && existing_mime.is_some_and(|known| Kind::of_file(known, &cleaned, true).is_text());
    let conflicting_ext = existing_mime.is_some() && !equivalent_ext && !text_with_text_ext;
    let needs_ext = !has_ending || conflicting_ext;
    if needs_ext {
        format!("{cleaned}.{ext}")
    } else {
        cleaned
    }
}

fn last_uri_segment(uri: &str) -> String {
    let trimmed = uri.split(['?', '#']).next().unwrap_or_default();
    let trimmed = trimmed.trim_end_matches(['/', '\\']);
    let part = trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|part| !part.is_empty() && !part.ends_with(':'))
        .unwrap_or("resource");
    percent_decode(part)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn sanitize_filename(raw: &str) -> String {
    let cant_be = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    let replaced = raw.replace(cant_be, "-");
    let trimmed = replaced
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' ']);
    let mut end = 0;
    for (idx, ch) in trimmed.char_indices() {
        if idx + ch.len_utf8() > MAX_FILENAME_BYTES {
            break;
        }
        end = idx + ch.len_utf8();
    }
    let bounded = trimmed[..end].trim_end_matches(['.', ' ']);
    match bounded {
        "" => "resource".to_owned(),
        name => name.to_owned(),
    }
}

fn extension_for_mime(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "model/gltf-binary" => "glb",
        "text/html" => "html",
        "application/xhtml+xml" => "xhtml",
        "audio/mpeg" => "mp3",
        "audio/wav" => "wav",
        "audio/ogg" => "ogg",
        "audio/mp4" => "m4a",
        "audio/flac" => "flac",
        "audio/aac" => "aac",
        "text/markdown" | "text/x-markdown" => "md",
        "text/csv" | "application/csv" => "csv",
        "text/tab-separated-values" => "tsv",
        "text/x-diff" | "text/diff" => "diff",
        "text/x-patch" | "text/patch" => "patch",
        "application/json" | "text/json" => "json",
        "text/plain" => "txt",
        "application/xml" | "text/xml" => "xml",
        "application/yaml" | "text/yaml" => "yaml",
        "application/toml" => "toml",
        "application/javascript" | "text/javascript" => "js",
        "application/typescript" | "text/typescript" => "ts",
        "text/css" => "css",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        other if other.ends_with("+json") => "json",
        other if other.ends_with("+xml") => "xml",
        other if other.ends_with("+yaml") => "yaml",
        other if other.starts_with("text/") => "txt",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_and_blob_replies_strictly() {
        let text_reply = json!({
            "contents": [{"uri": "doc://1", "mimeType": "text/markdown", "text": "# Hi"}]
        });
        let parsed = parse_resource_reply(&text_reply, "doc://1", "note", None).unwrap();
        assert_eq!(parsed.bytes, b"# Hi");
        assert_eq!(parsed.mime, "text/markdown");

        let untyped_md = json!({
            "contents": [{"uri": "doc://readme", "text": "# Hello"}]
        });
        let parsed = parse_resource_reply(&untyped_md, "doc://readme", "README.md", None).unwrap();
        assert_eq!(parsed.mime, "text/markdown");

        let blob_reply = json!({
            "contents": [{"uri": "doc://2", "blob": STANDARD.encode(b"\x89PNG\r\n\x1a\n12345678")}]
        });
        let parsed = parse_resource_reply(&blob_reply, "doc://2", "img", None).unwrap();
        assert_eq!(parsed.mime, "image/png");

        let matched = json!({
            "contents": [
                {"uri": "doc://other", "text": "nope"},
                {"uri": "doc://target", "text": "yes"}
            ]
        });
        let parsed = parse_resource_reply(&matched, "doc://target", "out", None).unwrap();
        assert_eq!(parsed.bytes, b"yes");
        assert_eq!(parsed.mime, "text/plain");

        let ambiguous = json!({
            "contents": [
                {"uri": "doc://a", "text": "1"},
                {"uri": "doc://b", "text": "2"}
            ]
        });
        assert!(parse_resource_reply(&ambiguous, "doc://c", "x", None).is_err());

        let both = json!({
            "contents": [{"uri": "doc://1", "text": "hi", "blob": STANDARD.encode(b"hi")}]
        });
        assert!(parse_resource_reply(&both, "doc://1", "x", None).is_err());

        let bad_b64 = json!({
            "contents": [{"uri": "doc://1", "blob": "not valid base64!!!"}]
        });
        assert!(parse_resource_reply(&bad_b64, "doc://1", "x", None).is_err());

        let empty = json!({"contents": []});
        assert!(parse_resource_reply(&empty, "doc://1", "x", None).is_err());
    }

    #[test]
    fn sanitizes_snapshot_filenames_and_extensions() {
        assert_eq!(
            snapshot_filename("Sentry trace", "sentry://trace/1", "application/json"),
            "Sentry trace.json"
        );
        assert_eq!(
            snapshot_filename("report.md", "doc://report", "text/markdown"),
            "report.md"
        );
        assert_eq!(
            snapshot_filename("README.md", "doc://readme", "text/plain"),
            "README.md"
        );
        assert_eq!(
            snapshot_filename("fix.patch", "doc://patch", "text/plain"),
            "fix.patch"
        );
        assert_eq!(
            snapshot_filename("data.json", "doc://data", "text/plain"),
            "data.json"
        );
        assert_eq!(
            snapshot_filename("data.csv", "doc://csv", "application/csv"),
            "data.csv"
        );
        assert_eq!(
            snapshot_filename("notes.md", "doc://md", "text/x-markdown"),
            "notes.md"
        );
        assert_eq!(
            snapshot_filename("main.rs", "doc://main", "text/plain"),
            "main.rs"
        );
        assert_eq!(
            snapshot_filename("fake.png", "doc://fake", "text/plain"),
            "fake.png.txt"
        );
        assert_eq!(
            snapshot_filename("../.env", "doc://secret", "text/plain"),
            "-.env"
        );
        assert_eq!(
            snapshot_filename("report", "doc://secret", "text/plain"),
            "report.txt"
        );
        assert_eq!(
            snapshot_filename("", "doc://folder/notes%201", "text/markdown"),
            "notes 1.md"
        );

        let long_cjk = "日".repeat(100);
        let saved = snapshot_filename(&long_cjk, "doc://cjk", "text/markdown");
        assert!(
            saved.len() <= MAX_FILENAME_BYTES + 10,
            "len={}",
            saved.len()
        );
        let dir = meh_testing::TestDir::new();
        let files = meh_daemon_common::files::Files::new(dir.join("files"));
        let path = files
            .save_resource(ThreadId::made_at(1), 1, 0, &saved, b"# ok", "text/markdown")
            .unwrap();
        assert!(path.is_file());
    }

    #[test]
    fn classifies_uri_schemes_including_non_ascii() {
        assert!(is_web_or_mail_uri("https://example.com"));
        assert!(is_web_or_mail_uri("HTTP://example.com"));
        assert!(is_web_or_mail_uri("mailto:a@b.com"));
        assert!(!is_web_or_mail_uri("doc://123"));
        assert!(!is_web_or_mail_uri("doc://été"));
        assert!(!is_web_or_mail_uri("memo://日"));
        assert!(!is_web_or_mail_uri("notes/été.md"));
        assert!(!is_web_or_mail_uri("file:///tmp/a.txt"));
        assert!(is_file_uri("file:///tmp/a.txt"));
        assert!(is_file_uri("FILE:///etc/passwd"));
        assert!(!is_file_uri("notes+file:///tmp/a.txt"));
        assert!(!is_file_uri("é://a"));
    }
}
