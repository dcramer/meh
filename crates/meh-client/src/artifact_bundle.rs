use meh_proto::living_artifact::{INDEX_HTML, validate_rel_path};
pub use meh_proto::ui::artifact::{
    ArtifactDocumentOptions, BundleAssets, bundle_csp, prepare_bundle_assets, render_artifact_index,
};
use rand::RngExt as _;
use std::collections::BTreeMap;

const MAX_REGISTERED_DOCUMENTS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleResponse {
    pub mime: String,
    pub body: Vec<u8>,
    pub csp: String,
}

struct RegisteredBundle {
    token: String,
    origin: String,
    index_html: Option<Vec<u8>>,
    assets: BundleAssets,
}

#[derive(Default)]
pub struct ArtifactBundleStore {
    bundles: BTreeMap<u64, RegisteredBundle>,
}

impl ArtifactBundleStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(
        &mut self,
        document: u64,
        origin: &str,
        index_html: Vec<u8>,
        assets: BundleAssets,
    ) -> String {
        if self.bundles.len() >= MAX_REGISTERED_DOCUMENTS {
            self.bundles.pop_first();
        }
        let token = format!("{:032x}", rand::rng().random::<u128>());
        let clean_origin = origin.trim_end_matches('/').to_owned();
        self.bundles.insert(
            document,
            RegisteredBundle {
                token: token.clone(),
                origin: clean_origin,
                index_html: Some(index_html),
                assets,
            },
        );
        format!("{token}/{INDEX_HTML}")
    }

    pub fn serve(
        &mut self,
        request_path: &str,
        is_document_navigation: bool,
    ) -> Option<BundleResponse> {
        let trimmed = request_path.split(['?', '#']).next()?;
        let without_leading = trimmed.strip_prefix('/')?;
        let (token, raw_rel) = without_leading.split_once('/')?;
        if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let decoded = decode_url_path(raw_rel)?;
        let clean_rel = validate_rel_path(&decoded).ok()?;
        let bundle = self.bundles.values_mut().find(|b| b.token == token)?;
        let csp = bundle_csp(&bundle.origin, &bundle.token);

        if clean_rel == INDEX_HTML {
            let body = bundle.index_html.take()?;
            return Some(BundleResponse {
                mime: "text/html; charset=utf-8".to_owned(),
                body,
                csp,
            });
        }

        if is_document_navigation {
            return None;
        }

        let (mime, bytes) = bundle.assets.get(&clean_rel)?;
        Some(BundleResponse {
            mime: mime.clone(),
            body: bytes.clone(),
            csp,
        })
    }

    pub fn revoke(&mut self, document: u64) {
        self.bundles.remove(&document);
    }

    pub fn clear(&mut self) {
        self.bundles.clear();
    }
}

fn decode_url_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            let byte = u8::from_str_radix(hex, 16).ok()?;
            if byte == 0 || byte == b'\\' {
                return None;
            }
            out.push(byte);
            i += 3;
            continue;
        }
        if bytes[i] == 0 || bytes[i] == b'\\' {
            return None;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::ui::html_page::{Platform, Theme};
    use serde_json::json;

    #[test]
    fn bundle_serves_index_once_allows_sibling_subresources_and_blocks_document_nav() {
        let mut store = ArtifactBundleStore::new();
        let files = BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                b"<!doctype html><html><head></head><body><script type=\"module\" src=\"./src/my%20app.js\"></script></body></html>".to_vec(),
            ),
            ("src/my app.js".to_owned(), b"export const ok = 1;".to_vec()),
            ("other.html".to_owned(), b"<h1>sibling</h1>".to_vec()),
            ("data.json".to_owned(), b"{\"x\":1}".to_vec()),
        ]);
        let opts = ArtifactDocumentOptions {
            theme: Theme::Dark,
            platform: Platform::Desktop,
            style: BTreeMap::from([("--meh-background".into(), "#191a1d".into())]),
            initial_state: json!({"layer": "deposits"}),
            state_rev: 3,
            state_schema_version: 1,
            pending: 0,
            has_conflict: false,
            view_state: Some(json!({"zoom": 2})),
            check_fixtures: None,
        };
        let (index_html, assets) = prepare_bundle_assets(&files, &opts).unwrap();
        let entry = store.register(1, "meh-app://frame", index_html, assets);
        let token = entry.split_once('/').unwrap().0.to_owned();

        let first_index = store.serve(&format!("/{token}/index.html"), true).unwrap();
        assert_eq!(first_index.mime, "text/html; charset=utf-8");
        assert!(
            first_index
                .csp
                .contains("sandbox allow-scripts allow-forms")
        );
        assert!(first_index.csp.contains("'wasm-unsafe-eval'"));
        assert!(first_index.csp.contains("media-src data: blob:"));
        assert!(first_index.csp.contains("worker-src 'none'"));
        assert!(
            first_index
                .csp
                .contains(&format!("connect-src meh-app://frame/{token}/"))
        );
        let rendered = String::from_utf8(first_index.body).unwrap();
        assert!(rendered.contains("RTCPeerConnection"));
        assert!(rendered.contains("\"deposits\""));
        assert!(rendered.contains("\"zoom\":2"));

        assert!(store.serve(&format!("/{token}/index.html"), true).is_none());

        let js_first = store
            .serve(&format!("/{token}/src/my%20app.js"), false)
            .unwrap();
        assert_eq!(js_first.mime, "text/javascript; charset=utf-8");
        assert!(js_first.csp.contains("sandbox allow-scripts allow-forms"));
        let js_second = store
            .serve(&format!("/{token}/src/my%20app.js"), false)
            .unwrap();
        assert_eq!(js_second.body, b"export const ok = 1;");

        assert!(store.serve(&format!("/{token}/other.html"), true).is_none());
        assert!(
            store
                .serve(&format!("/{token}/../secret.txt"), false)
                .is_none()
        );
        assert!(
            store
                .serve(&format!("/{token}/%2e%2e/secret.txt"), false)
                .is_none()
        );

        let json_res = store
            .serve(&format!("/{token}/data.json?v=1"), false)
            .unwrap();
        assert_eq!(json_res.mime, "application/json; charset=utf-8");

        store.revoke(1);
        assert!(store.serve(&format!("/{token}/data.json"), false).is_none());
    }
}
