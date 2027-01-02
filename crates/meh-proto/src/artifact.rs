use crate::id::{ArtifactId, DeviceId, ThreadId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

pub const MAX_BUNDLE_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_FILES_PER_VERSION: usize = 64;
pub const MAX_STATE_BYTES: usize = 1024 * 1024;
pub const MAX_STATE_DEPTH: usize = 32;
pub const MAX_DIAGNOSTICS_PER_ARTIFACT: usize = 20;
pub const MAX_RECEIPTS_PER_ARTIFACT: usize = 128;
pub const RETAINED_VERSIONS: usize = 20;
pub const RETAINED_CHECKPOINTS: usize = 10;
pub const MAX_DIAGNOSTIC_MESSAGE_BYTES: usize = 4 * 1024;
pub const MAX_DIAGNOSTIC_SOURCE_BYTES: usize = 256;
pub const MAX_ARTIFACT_MESSAGE_BYTES: usize = 32 * 1024;
pub const MAX_NAME_LEN: usize = 120;
pub const MAX_ICON_BYTES: usize = 64;
pub const INDEX_HTML: &str = "index.html";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Widget,
    #[serde(other)]
    Unknown,
}

impl ArtifactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Widget => "widget",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_name(name: &str) -> Self {
        match name {
            "widget" => Self::Widget,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactFileMeta {
    pub hash: String,
    pub mime: String,
    pub bytes: u64,
}

pub type ArtifactManifest = BTreeMap<String, ArtifactFileMeta>;

fn is_zero(v: &u64) -> bool {
    *v == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactSummary {
    pub id: ArtifactId,
    pub kind: ArtifactKind,
    pub owner: ThreadId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_device: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ownership_generation: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub latest_version: u64,
    pub state_schema_version: u32,
    pub state_rev: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_errors: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_sandboxed: bool,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactVersion {
    pub version: u64,
    pub files: ArtifactManifest,
    pub state_schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_checkpoint_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub created_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEdit {
    pub old: String,
    pub new: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum StateOp {
    Set {
        path: Vec<String>,
        value: Value,
    },
    Delete {
        path: Vec<String>,
    },
    Merge {
        path: Vec<String>,
        value: Map<String, Value>,
    },
    ReplaceRoot {
        value: Map<String, Value>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StateMutation {
    pub operation_id: String,
    pub base_state_rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_content_version: Option<u64>,
    pub state_schema_version: u32,
    #[serde(default)]
    pub ops: Vec<StateOp>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StateMutationOutcome {
    Applied {
        state_rev: u64,
        state_schema_version: u32,
        state: Value,
    },
    Conflict {
        current_state_rev: u64,
        current_content_version: u64,
        current_state_schema_version: u32,
        state: Value,
        reason: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ArtifactMessageOrigin {
    pub artifact: ArtifactId,
    pub name: String,
}

impl ArtifactMessageOrigin {
    pub fn introduces(&self, message: &str) -> String {
        let name = &self.name;
        let id = self.artifact;
        format!("From the artifact \"{name}\" (id {id}), not the person:\n\n{message}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactDiagnostic {
    pub version: u64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub at_ms: u64,
}

fn is_disallowed_name_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{061C}'
        )
}

pub fn normalize_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("artifact name cannot be empty".to_owned());
    }
    if trimmed.chars().count() > MAX_NAME_LEN {
        return Err(format!(
            "artifact name must be at most {MAX_NAME_LEN} characters"
        ));
    }
    if trimmed.chars().any(is_disallowed_name_char) {
        return Err("artifact name contains disallowed control or bidi characters".to_owned());
    }
    Ok(trimmed.to_owned())
}

pub fn sanitize_diagnostic_text(raw: &str, max_bytes: usize) -> String {
    let mut cleaned = String::with_capacity(raw.len().min(max_bytes));
    let mut rest = raw;
    let prefixes = [
        "meh-app://frame/",
        "http://meh-app.localhost/",
        "https://meh-artifact.invalid/",
    ];
    while !rest.is_empty() {
        let next = prefixes
            .iter()
            .filter_map(|p| rest.find(p).map(|idx| (idx, *p)))
            .min_by_key(|(idx, _)| *idx);
        let Some((idx, prefix)) = next else {
            cleaned.push_str(rest);
            break;
        };
        cleaned.push_str(&rest[..idx]);
        let after = &rest[idx + prefix.len()..];
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '>'))
            .unwrap_or(after.len());
        let tail = &after[..end];
        let without_query = tail.split(['?', '#']).next().unwrap_or(tail);
        if let Some((_, file)) = without_query.split_once('/') {
            cleaned.push_str("artifact:/");
            cleaned.push_str(file);
        } else {
            cleaned.push_str("artifact:/");
        }
        rest = &after[end..];
    }
    let filtered: String = cleaned
        .chars()
        .map(|c| {
            if c.is_control() && c != '\n' && c != '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    truncate_utf8_bytes(&filtered, max_bytes).to_owned()
}

pub fn validate_rel_path(path: &str) -> Result<String, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("file path cannot be empty".to_owned());
    }
    if trimmed.starts_with('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err(format!("invalid artifact file path: {path}"));
    }
    let mut parts = Vec::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(format!("invalid path segment in artifact file: {path}"));
        }
        parts.push(segment);
    }
    Ok(parts.join("/"))
}

pub fn is_private_file(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    let is_source_map = lower
        .strip_suffix(".map")
        .and_then(|source| source.rsplit_once('.'))
        .is_some_and(|(_, ext)| matches!(ext, "js" | "mjs" | "cjs" | "css" | "ts" | "wasm"));
    is_source_map || lower.split('/').any(|segment| segment.starts_with('.'))
}

pub fn guess_mime(path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match ext.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("wasm") => "application/wasm",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub fn apply_file_edits(content: &str, edits: &[FileEdit]) -> Result<String, String> {
    let mut current = content.to_owned();
    for (idx, edit) in edits.iter().enumerate() {
        if edit.old.is_empty() {
            return Err(format!("edit #{idx}: old text cannot be empty"));
        }
        let mut matches = current.match_indices(&edit.old);
        let Some((start, _)) = matches.next() else {
            return Err(format!("edit #{idx}: target text not found"));
        };
        if matches.next().is_some() {
            return Err(format!(
                "edit #{idx}: target text matched multiple times; include more context"
            ));
        }
        let end = start + edit.old.len();
        current.replace_range(start..end, &edit.new);
    }
    Ok(current)
}

pub fn apply_state_ops(state: &mut Value, ops: &[StateOp]) -> Result<(), String> {
    if !state.is_object() {
        return Err("artifact state root must be a JSON object".to_owned());
    }
    let mut candidate = state.clone();
    for op in ops {
        match op {
            StateOp::ReplaceRoot { value } => {
                candidate = Value::Object(value.clone());
            }
            StateOp::Set { path, value } => {
                if path.len() > MAX_STATE_DEPTH {
                    return Err(format!(
                        "artifact state path exceeds maximum depth of {MAX_STATE_DEPTH}"
                    ));
                }
                if path.is_empty() {
                    if !value.is_object() {
                        return Err("cannot set artifact state root to a non-object".to_owned());
                    }
                    candidate = value.clone();
                } else {
                    let parent = ensure_parent_object(&mut candidate, &path[..path.len() - 1])?;
                    parent.insert(path[path.len() - 1].clone(), value.clone());
                }
            }
            StateOp::Delete { path } => {
                if path.is_empty() {
                    return Err("cannot delete artifact state root".to_owned());
                }
                if let Some(parent) =
                    find_parent_object_mut(&mut candidate, &path[..path.len() - 1])
                {
                    parent.remove(&path[path.len() - 1]);
                }
            }
            StateOp::Merge { path, value } => {
                if path.len() > MAX_STATE_DEPTH {
                    return Err(format!(
                        "artifact state path exceeds maximum depth of {MAX_STATE_DEPTH}"
                    ));
                }
                let target = if path.is_empty() {
                    candidate
                        .as_object_mut()
                        .ok_or_else(|| "artifact state root must be an object".to_owned())?
                } else {
                    let parent = ensure_parent_object(&mut candidate, &path[..path.len() - 1])?;
                    let leaf = &path[path.len() - 1];
                    let entry = parent
                        .entry(leaf.clone())
                        .or_insert_with(|| Value::Object(Map::new()));
                    entry
                        .as_object_mut()
                        .ok_or_else(|| format!("merge target at {leaf} is not an object"))?
                };
                for (k, v) in value {
                    target.insert(k.clone(), v.clone());
                }
            }
        }
    }
    validate_state_json(&candidate)?;
    *state = candidate;
    Ok(())
}

fn ensure_parent_object<'a>(
    root: &'a mut Value,
    segments: &[String],
) -> Result<&'a mut Map<String, Value>, String> {
    let mut cursor = root;
    for segment in segments {
        let map = cursor
            .as_object_mut()
            .ok_or_else(|| format!("path segment {segment} parent is not an object"))?;
        cursor = map
            .entry(segment.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    cursor
        .as_object_mut()
        .ok_or_else(|| "target parent is not a JSON object".to_owned())
}

fn find_parent_object_mut<'a>(
    root: &'a mut Value,
    segments: &[String],
) -> Option<&'a mut Map<String, Value>> {
    let mut cursor = root;
    for segment in segments {
        cursor = cursor.as_object_mut()?.get_mut(segment)?;
    }
    cursor.as_object_mut()
}

pub fn normalize_icon(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > MAX_ICON_BYTES {
        return Err(format!(
            "artifact icon exceeds maximum length of {MAX_ICON_BYTES} bytes"
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err("artifact icon cannot contain control characters".to_owned());
    }
    Ok(Some(trimmed.to_owned()))
}

pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> &str {
    if input.len() <= max_bytes {
        return input;
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    &input[..end]
}

fn check_json_depth(value: &Value, max_depth: usize) -> Result<(), String> {
    let mut stack = vec![(value, 1usize)];
    while let Some((current, depth)) = stack.pop() {
        if depth > max_depth {
            return Err(format!(
                "artifact state exceeds maximum nesting depth of {max_depth}"
            ));
        }
        match current {
            Value::Array(items) => {
                for item in items {
                    stack.push((item, depth + 1));
                }
            }
            Value::Object(map) => {
                for item in map.values() {
                    stack.push((item, depth + 1));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn validate_state_json(value: &Value) -> Result<Vec<u8>, String> {
    if !value.is_object() {
        return Err("artifact state root must be a JSON object".to_owned());
    }
    check_json_depth(value, MAX_STATE_DEPTH)?;
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_STATE_BYTES {
        return Err(format!(
            "artifact state exceeds maximum size of {MAX_STATE_BYTES} bytes"
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_relative_paths_and_rejects_escapes() {
        assert_eq!(validate_rel_path("index.html").unwrap(), "index.html");
        assert_eq!(validate_rel_path("lib/chart.js").unwrap(), "lib/chart.js");
        for bad in [
            "",
            "/etc/passwd",
            "../secret.js",
            "a/../b.js",
            "./index.html",
            "a\\b.js",
            "a//b.js",
            "a\0b.js",
        ] {
            assert!(validate_rel_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn applies_unique_file_edits_atomically() {
        let src = "const a = 1;\nconst b = 2;\n";
        let edited = apply_file_edits(
            src,
            &[
                FileEdit {
                    old: "a = 1".into(),
                    new: "a = 10".into(),
                },
                FileEdit {
                    old: "b = 2".into(),
                    new: "b = 20".into(),
                },
            ],
        )
        .unwrap();
        assert_eq!(edited, "const a = 10;\nconst b = 20;\n");

        let dup = "x\nx\n";
        assert!(
            apply_file_edits(
                dup,
                &[FileEdit {
                    old: "x".into(),
                    new: "y".into()
                }]
            )
            .is_err()
        );
    }

    #[test]
    fn applies_state_ops_atomically_and_rejects_invalid_mutations() {
        let mut state = json!({"count": 1, "filters": {"env": "prod"}});
        apply_state_ops(
            &mut state,
            &[
                StateOp::Set {
                    path: vec!["count".into()],
                    value: json!(2),
                },
                StateOp::Merge {
                    path: vec!["filters".into()],
                    value: serde_json::from_value(json!({"only_open": true})).unwrap(),
                },
                StateOp::Set {
                    path: vec!["nested".into(), "flag".into()],
                    value: json!("on"),
                },
            ],
        )
        .unwrap();
        assert_eq!(
            state,
            json!({"count": 2, "filters": {"env": "prod", "only_open": true}, "nested": {"flag": "on"}})
        );

        let before = state.clone();
        assert!(
            apply_state_ops(
                &mut state,
                &[
                    StateOp::Set {
                        path: vec!["count".into()],
                        value: json!(99),
                    },
                    StateOp::Delete { path: vec![] },
                ],
            )
            .is_err()
        );
        assert_eq!(state, before);
    }

    #[test]
    fn rejects_deeply_nested_state_and_enforces_icon_and_utf8_byte_caps() {
        let mut state = json!({});
        let deep_path: Vec<String> = (0..140).map(|i| format!("k{i}")).collect();
        assert!(
            apply_state_ops(
                &mut state,
                &[StateOp::Set {
                    path: deep_path,
                    value: json!(1),
                }]
            )
            .is_err()
        );

        let mut nested = json!(1);
        for _ in 0..40 {
            nested = json!({"n": nested});
        }
        assert!(validate_state_json(&nested).is_err());

        assert_eq!(
            normalize_icon(Some("  box  ")).unwrap().as_deref(),
            Some("box")
        );
        assert_eq!(normalize_icon(Some("   ")).unwrap(), None);
        assert!(normalize_icon(Some(&"a".repeat(MAX_ICON_BYTES + 1))).is_err());
        assert!(normalize_icon(Some("bad\nicon")).is_err());

        let wide = "🔥".repeat(2000);
        let cut = truncate_utf8_bytes(&wide, MAX_DIAGNOSTIC_MESSAGE_BYTES);
        assert!(cut.len() <= MAX_DIAGNOSTIC_MESSAGE_BYTES);
        assert_eq!(cut.len() % 4, 0);

        assert!(normalize_name("Query\nTriage").is_err());
        assert!(normalize_name("Query\u{202E}Triage").is_err());
        assert_eq!(normalize_name("  Query Triage  ").unwrap(), "Query Triage");

        let redacted = sanitize_diagnostic_text(
            "Error at meh-app://frame/secret-tok-123/src/app.js?x=1:12",
            MAX_DIAGNOSTIC_SOURCE_BYTES,
        );
        assert!(!redacted.contains("secret-tok-123"), "{redacted}");
        assert!(!redacted.contains("x=1"), "{redacted}");
        assert!(redacted.contains("artifact:/src/app.js"), "{redacted}");
    }

    #[test]
    fn state_operations_do_what_the_shared_cases_say() {
        #[derive(Deserialize)]
        struct Case {
            name: String,
            ops: Value,
            after: Option<Value>,
        }
        #[derive(Deserialize)]
        struct Cases {
            before: Value,
            cases: Vec<Case>,
        }
        let cases: Cases =
            serde_json::from_str(include_str!("ui/artifact/state_ops_cases.json")).unwrap();
        for Case { name, ops, after } in cases.cases {
            let mut state = cases.before.clone();
            let applied = serde_json::from_value::<Vec<StateOp>>(ops)
                .map_err(|err| err.to_string())
                .and_then(|ops| apply_state_ops(&mut state, &ops));
            assert_eq!(applied.is_ok(), after.is_some(), "{name}: {applied:?}");
            assert_eq!(state, after.unwrap_or(cases.before.clone()), "{name}");
        }

        let page = crate::ui::artifact::STATE_OPS_JS;
        for (name, limit) in [
            ("MAX_STATE_DEPTH", MAX_STATE_DEPTH),
            ("MAX_STATE_BYTES", MAX_STATE_BYTES),
            (
                "MAX_OPS",
                crate::ui::artifact::MAX_ARTIFACT_OPS_PER_MUTATION,
            ),
        ] {
            assert!(page.contains(&format!("const {name} = {limit};")), "{name}");
        }
    }
}
