mod budget;
mod css;
mod html;
mod js;
mod shim;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use budget::InlineBudget;
use flate2::{Compression, write::GzEncoder};
use meh_proto::artifact::{
    ArtifactSummary, INDEX_HTML, guess_mime, is_private_file, validate_rel_path,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
};

pub const MAX_STANDALONE_HTML_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_EXPORTED_HTML_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_GZIPPED_BUNDLE_BYTES: usize = 3_500_000;
pub(crate) const VIRTUAL_ORIGIN: &str = "https://meh-artifact.invalid";
pub(crate) const MODULE_PREFIX: &str = "meh-mod/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundleTarget {
    Export,
    Public,
}

impl BundleTarget {
    pub(crate) fn platform(self) -> &'static str {
        match self {
            Self::Export => "export",
            Self::Public => "public",
        }
    }

    fn too_large(self) -> String {
        let verb = match self {
            Self::Export => "export",
            Self::Public => "publish",
        };
        let limit = self.max_html_bytes() / (1024 * 1024);
        format!("This artifact is too large to {verb}. The limit is {limit} MiB.")
    }

    fn max_html_bytes(self) -> usize {
        match self {
            Self::Export => MAX_EXPORTED_HTML_BYTES,
            Self::Public => MAX_STANDALONE_HTML_BYTES,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BundleOptions<'a> {
    pub summary: &'a ArtifactSummary,
    pub files: &'a BTreeMap<String, Vec<u8>>,
    pub include_state: Option<&'a Value>,
    pub target: BundleTarget,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledArtifact {
    pub html: String,
    pub bytes: usize,
    pub sha256: String,
    pub warnings: Vec<String>,
}

pub fn bundle_standalone(opts: &BundleOptions<'_>) -> Result<BundledArtifact, String> {
    let mut normalized: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut left_out: Vec<String> = Vec::new();
    for (path, bytes) in opts.files {
        let clean = validate_rel_path(path)?;
        if is_private_file(&clean) {
            left_out.push(clean);
        } else {
            normalized.insert(clean, bytes.clone());
        }
    }

    let raw_index = normalized
        .get(INDEX_HTML)
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_else(|| "<!doctype html><html><head></head><body></body></html>".to_owned());

    let mut warnings = detect_live_api_warnings(&normalized);
    if !left_out.is_empty() {
        warnings.push(format!(
            "Leaves out hidden files and source maps: {}.",
            left_out.join(", ")
        ));
    }

    let mut module_paths: BTreeSet<String> = BTreeSet::new();
    for path in normalized.keys() {
        if is_js_path(path) {
            module_paths.insert(path.clone());
        }
    }

    let max_bytes = opts.target.max_html_bytes();
    let budget = InlineBudget::new(max_bytes);
    let mut import_map: BTreeMap<String, String> = BTreeMap::new();
    let mut rewritten_modules: BTreeMap<String, String> = BTreeMap::new();
    for path in &module_paths {
        if let Some(bytes) = normalized.get(path) {
            let source = String::from_utf8_lossy(bytes);
            let rewritten = js::rewrite_module(&source, path, &normalized, &budget);
            let data_url = data_uri("text/javascript;charset=utf-8", rewritten.as_bytes());
            import_map.insert(format!("{MODULE_PREFIX}{path}"), data_url);
            rewritten_modules.insert(path.clone(), rewritten);
        }
    }

    let inline_scripts = html::extract_inline_scripts(&raw_index);
    let has_fetch = js::bundle_uses_fetch(&inline_scripts, &normalized);
    let mut virtual_assets: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (path, bytes) in &normalized {
        if path == INDEX_HTML {
            continue;
        }
        let is_code = is_js_path(path) || path.ends_with(".css");
        let is_data_asset = matches!(
            path.rsplit_once('.')
                .map(|(_, e)| e.to_ascii_lowercase())
                .as_deref(),
            Some("json" | "wasm" | "txt" | "md" | "csv" | "xml" | "bin")
        );
        if is_data_asset || (has_fetch && !is_code) {
            let mime = fetch_mime(path);
            virtual_assets.insert(path.clone(), (mime.to_owned(), STANDARD.encode(bytes)));
        }
    }

    let mut used_module_imports = false;
    let body_html = html::rewrite_document(
        &raw_index,
        &normalized,
        &rewritten_modules,
        &budget,
        &mut used_module_imports,
    );
    if budget.is_exceeded() {
        return Err(opts.target.too_large());
    }

    let import_map_tag = if used_module_imports && !import_map.is_empty() {
        let map_json = serde_json::json!({ "imports": import_map });
        let escaped = escape_script_json(&map_json.to_string());
        format!("<script type=\"importmap\">{escaped}</script>")
    } else {
        String::new()
    };

    let shim_snippet = shim::render_head_snippet(
        opts.summary,
        opts.include_state,
        opts.target,
        &virtual_assets,
        &import_map_tag,
    );

    let html = html::inject_into_head(&body_html, &shim_snippet);
    let bytes = html.len();
    if bytes > max_bytes {
        return Err(opts.target.too_large());
    }

    let sha256 = sha256_hex(html.as_bytes());
    Ok(BundledArtifact {
        html,
        bytes,
        sha256,
        warnings,
    })
}

pub fn gzip_bytes(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(raw)
        .map_err(|err| format!("failed to compress artifact bundle: {err}"))?;
    encoder
        .finish()
        .map_err(|err| format!("failed to finish compressing artifact bundle: {err}"))
}

pub fn detect_live_api_warnings(files: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let mut apis = BTreeSet::new();
    for (path, bytes) in files {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".js") || lower.ends_with(".mjs") {
            js::collect_live_apis(&String::from_utf8_lossy(bytes), &mut apis);
        } else if lower.ends_with(".html") || lower.ends_with(".htm") {
            let doc = String::from_utf8_lossy(bytes);
            for script in html::extract_inline_scripts(&doc) {
                js::collect_live_apis(script, &mut apis);
            }
        }
    }
    if apis.is_empty() {
        return Vec::new();
    }
    let list: Vec<String> = apis.into_iter().collect();
    vec![format!(
        "Uses live Meh workspace APIs ({}), which return empty data in standalone snapshots.",
        list.join(", ")
    )]
}

pub(crate) fn is_js_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".js") || lower.ends_with(".mjs")
}

pub(crate) fn data_uri(mime: &str, bytes: &[u8]) -> String {
    let compact_mime = mime.replace("; ", ";");
    format!("data:{compact_mime};base64,{}", STANDARD.encode(bytes))
}

pub(crate) fn fetch_mime(path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match ext.as_deref() {
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        _ => guess_mime(path),
    }
}

pub(crate) fn resolve_relative_path(from_file: &str, specifier: &str) -> Option<String> {
    let trimmed = specifier.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("//")
        || has_url_scheme(trimmed)
    {
        return None;
    }
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    if without_query.is_empty() {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(without_query)
        .decode_utf8()
        .ok()?;
    let mut parts: Vec<&str> = if decoded.starts_with('/') {
        Vec::new()
    } else {
        match from_file.rsplit_once('/') {
            Some((dir, _)) => dir.split('/').filter(|s| !s.is_empty()).collect(),
            None => Vec::new(),
        }
    };
    for seg in decoded.split('/') {
        match seg {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    validate_rel_path(&joined).ok()
}

fn has_url_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    !scheme.is_empty()
        && scheme.bytes().enumerate().all(|(i, b)| {
            b.is_ascii_alphabetic()
                || (i > 0 && (b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.')))
        })
}

pub(crate) fn escape_script_json(raw: &str) -> String {
    raw.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn sha256_hex(raw: &[u8]) -> String {
    let digest = Sha256::digest(raw);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{
        artifact::ArtifactKind,
        id::{ArtifactId, ThreadId},
    };
    use serde_json::json;

    fn sample_summary() -> ArtifactSummary {
        ArtifactSummary {
            id: ArtifactId::made_at(1),
            kind: ArtifactKind::Widget,
            owner: ThreadId::made_at(1),
            owner_device: None,
            ownership_generation: 0,
            name: "Demo Chart".to_owned(),
            icon: Some("bar-chart".to_owned()),
            latest_version: 3,
            state_schema_version: 2,
            state_rev: 5,
            has_errors: false,
            is_sandboxed: false,
            created_at_ms: 1000,
            updated_at_ms: 2000,
            archived_at_ms: None,
        }
    }

    #[test]
    fn bundles_multi_file_esm_css_images_wasm_and_state() {
        let summary = sample_summary();
        let files = BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                br#"<!doctype html><html><head><link href="./styles/main.css" rel="stylesheet"></head><body><img src="./assets/dot.png"><script type="module" src="./src/app.js"></script><script src="./classic.js" defer></script></body></html>"#.to_vec(),
            ),
            (
                "styles/main.css".to_owned(),
                b"@import './base.css'; .bg { background: url('../assets/dot.png'); }".to_vec(),
            ),
            (
                "styles/base.css".to_owned(),
                b"body { color: white; }".to_vec(),
            ),
            (
                "src/app.js".to_owned(),
                b"import { val } from './util.js';\nconst url = new URL('../data/items.json', import.meta.url);\nconsole.log(val, url, await fetch('./data/items.json'));".to_vec(),
            ),
            (
                "src/util.js".to_owned(),
                b"export const val = 42;".to_vec(),
            ),
            (
                "classic.js".to_owned(),
                b"window.x = '</SCRIPT>';".to_vec(),
            ),
            (
                "assets/dot.png".to_owned(),
                vec![0x89, 0x50, 0x4e, 0x47],
            ),
            (
                "data/items.json".to_owned(),
                br#"{"ok":true}"#.to_vec(),
            ),
            (
                "mod.wasm".to_owned(),
                vec![0x00, 0x61, 0x73, 0x6d],
            ),
        ]);

        let state = json!({"secret": "</script><b>ok</b>"});
        let bundled = bundle_standalone(&BundleOptions {
            summary: &summary,
            files: &files,
            include_state: Some(&state),
            target: BundleTarget::Public,
        })
        .unwrap();

        assert!(bundled.warnings.is_empty());
        assert!(bundled.html.contains("<style>body { color: white; }"));
        assert!(bundled.html.contains("data:image/png;base64,iVBORw=="));
        assert!(bundled.html.contains("<script type=\"importmap\">"));
        assert!(
            bundled
                .html
                .contains("\"meh-mod/src/app.js\":\"data:text/javascript;charset=utf-8;base64,")
        );
        assert!(
            bundled
                .html
                .contains("\"meh-mod/src/util.js\":\"data:text/javascript;charset=utf-8;base64,")
        );
        assert!(
            bundled
                .html
                .contains("<script type=\"module\">import \"meh-mod/src/app.js\";</script>")
        );
        assert!(
            bundled
                .html
                .contains("<script src=\"data:text/javascript;charset=utf-8;base64,")
        );
        assert!(bundled.html.contains("defer"));
        assert!(!bundled.html.contains("</script><b>"));
        assert!(bundled.html.contains("\\u003c/script\\u003e"));
        assert!(bundled.html.contains("\"application/wasm\""));
        assert!(bundled.html.contains("\"data/items.json\""));
        assert!(!bundled.html.contains(&summary.id.to_string()));

        let rewritten_app = js::rewrite_module(
            std::str::from_utf8(&files["src/app.js"]).unwrap(),
            "src/app.js",
            &files,
            &InlineBudget::new(MAX_STANDALONE_HTML_BYTES),
        );
        assert!(rewritten_app.contains("from \"meh-mod/src/util.js\""));
        assert!(rewritten_app.contains("\"https://meh-artifact.invalid/src/app.js\""));

        let gz = gzip_bytes(bundled.html.as_bytes()).unwrap();
        assert!(!gz.is_empty());
        assert!(gz.len() < bundled.bytes);
    }

    #[test]
    fn detects_live_workspace_apis_ignoring_comments_and_strings() {
        let files = BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                b"<html><body><script>// meh.devices()\nconst s = 'meh.threads()';\nconst list = await meh.prs();</script></body></html>".to_vec(),
            ),
            (
                "app.js".to_owned(),
                b"export async function run() { return await window.meh.devices(); }".to_vec(),
            ),
        ]);
        let warnings = detect_live_api_warnings(&files);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("meh.devices"), "{warnings:?}");
        assert!(warnings[0].contains("meh.prs"), "{warnings:?}");
        assert!(!warnings[0].contains("meh.threads"), "{warnings:?}");
    }

    #[test]
    fn head_injection_ignores_comments_and_apostrophe_prose_keeps_fetch_detection() {
        let summary = sample_summary();
        let files = BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                b"<!-- <head>fake</head> --><html><head><title>It's ok</title></head><body><p>It's a chart</p><script>fetch('./pic.png')</script></body></html>".to_vec(),
            ),
            ("pic.png".to_owned(), vec![137, 80, 78, 71]),
        ]);
        let bundled = bundle_standalone(&BundleOptions {
            summary: &summary,
            files: &files,
            include_state: None,
            target: BundleTarget::Public,
        })
        .unwrap();
        let comment_end = bundled.html.find("-->").unwrap();
        let shim_pos = bundled.html.find("const boot = ").unwrap();
        assert!(shim_pos > comment_end);
        assert!(bundled.html.contains("\"pic.png\""));
    }

    #[test]
    fn export_target_allows_bundles_larger_than_public_limit() {
        let summary = sample_summary();
        let big = vec![b'x'; MAX_STANDALONE_HTML_BYTES + 1024];
        let files = BTreeMap::from([(INDEX_HTML.to_owned(), big)]);
        let public = bundle_standalone(&BundleOptions {
            summary: &summary,
            files: &files,
            include_state: None,
            target: BundleTarget::Public,
        });
        assert!(public.is_err());
        let exported = bundle_standalone(&BundleOptions {
            summary: &summary,
            files: &files,
            include_state: None,
            target: BundleTarget::Export,
        });
        assert!(exported.is_ok());
    }

    #[test]
    fn hidden_files_and_source_maps_never_leave() {
        let files = BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                b"<script src='app.js'></script><img src='.env'>".to_vec(),
            ),
            ("app.js".to_owned(), b"fetch('data/ok.json')".to_vec()),
            ("data/ok.json".to_owned(), b"1".to_vec()),
            ("data/level1.map".to_owned(), b"5".to_vec()),
            (".env".to_owned(), b"KEY=1".to_vec()),
            ("data/.cache/notes.json".to_owned(), b"2".to_vec()),
            (".hidden.js".to_owned(), b"3".to_vec()),
            ("app.js.MAP".to_owned(), b"4".to_vec()),
        ]);
        for target in [BundleTarget::Public, BundleTarget::Export] {
            let BundledArtifact { html, warnings, .. } = bundle_standalone(&BundleOptions {
                summary: &sample_summary(),
                files: &files,
                include_state: None,
                target,
            })
            .unwrap();
            assert_eq!(
                warnings,
                [
                    "Leaves out hidden files and source maps: .env, .hidden.js, app.js.MAP, data/.cache/notes.json."
                ]
            );
            assert!(html.contains("\"data/ok.json\""));
            assert!(html.contains("\"data/level1.map\""));
            assert!(html.contains("<img src='.env'>"));
            for private in [
                "S0VZPTE=",
                "\".env\"",
                "notes.json",
                "hidden.js",
                "app.js.MAP",
            ] {
                assert!(!html.contains(private), "{private}");
            }
        }
    }

    #[test]
    fn files_repeated_too_often_are_refused_early() {
        let mut css: BTreeMap<String, Vec<u8>> = (0..7)
            .map(|level| {
                let import = format!("@import './{}.css';", level + 1);
                (format!("{level}.css"), import.repeat(1000).into_bytes())
            })
            .collect();
        css.insert("7.css".to_owned(), b"a{color:red}".to_vec());
        css.insert(
            INDEX_HTML.to_owned(),
            b"<link rel=stylesheet href='0.css'>".to_vec(),
        );
        let image = |html: &str| {
            BTreeMap::from([
                (INDEX_HTML.to_owned(), html.repeat(50_000).into_bytes()),
                ("a.png".to_owned(), vec![0; 1024 * 1024]),
            ])
        };
        let scripts = BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                b"<script src='a.js'></script>".repeat(50_000),
            ),
            ("a.js".to_owned(), vec![b' '; 1024 * 1024]),
        ]);
        let modules = BTreeMap::from([(
            format!("{}app.js", "a/".repeat(2000)),
            b"import.meta.url;".repeat(50_000),
        )]);
        for (name, files, target) in [
            ("css", css, BundleTarget::Public),
            ("images", image("<img src='a.png'>"), BundleTarget::Public),
            (
                "css urls",
                image("<style>a{background:url(a.png)}</style>"),
                BundleTarget::Public,
            ),
            ("scripts", scripts, BundleTarget::Public),
            ("modules", modules, BundleTarget::Public),
            (
                "an export",
                image("<img src='a.png'>"),
                BundleTarget::Export,
            ),
        ] {
            let bundled = bundle_standalone(&BundleOptions {
                summary: &sample_summary(),
                files: &files,
                include_state: None,
                target,
            });
            assert_eq!(bundled.err(), Some(target.too_large()), "{name}");
        }
    }

    #[test]
    fn a_stylesheet_imported_twice_keeps_both_places() {
        let files = BTreeMap::from([
            (
                INDEX_HTML.to_owned(),
                b"<style>@import 'a.css'; @import 'b.css'; @import 'a.css';</style>".to_vec(),
            ),
            ("a.css".to_owned(), b"p{color:red}".to_vec()),
            ("b.css".to_owned(), b"p{color:blue}".to_vec()),
        ]);
        let bundled = bundle_standalone(&BundleOptions {
            summary: &sample_summary(),
            files: &files,
            include_state: None,
            target: BundleTarget::Public,
        })
        .unwrap();
        assert!(
            bundled
                .html
                .contains("p{color:red} p{color:blue} p{color:red}")
        );
    }
}
