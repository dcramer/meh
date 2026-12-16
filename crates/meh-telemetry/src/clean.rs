//! What's left of a report once everything private is out of it (DG2, DG3).
//!
//! Reports are cleaned as the JSON they're sent as, the last thing before they go. Only
//! what's named here gets through, so a field that somebody adds later stays out until
//! it's added here too. Text that says what went wrong is kept, with names, paths and
//! addresses taken out of it.

use regex::{Captures, Regex};
use serde_json::{Map, Value};
use std::sync::{LazyLock, RwLock};

/// Long enough for what went wrong. Whatever comes after that is somebody's output.
const LONGEST: usize = 400;

/// What a span or a metric may say about itself. Missing on purpose: the messages and
/// what tools were given and said, threads' IDs, and addresses.
const FACTS: [&str; 34] = [
    "code.file.path",
    "code.function.name",
    "code.line.number",
    "code.module.name",
    "error.type",
    "gen_ai.agent.name",
    "gen_ai.operation.name",
    "gen_ai.provider.name",
    "gen_ai.request.model",
    "gen_ai.tool.name",
    "gen_ai.tool.type",
    "gen_ai.usage.cache_read.input_tokens",
    "gen_ai.usage.cache_write.input_tokens",
    "gen_ai.usage.input_tokens",
    "gen_ai.usage.output_tokens",
    "http.request.method",
    "http.response.status_code",
    "http.route",
    "mcp.method.name",
    "meh.effort",
    "network.protocol.version",
    "otel.kind",
    "otel.status_code",
    "process.executable.name",
    "process.exit.code",
    "rpc.method",
    "rpc.system.name",
    "sentry.environment",
    "sentry.op",
    "sentry.release",
    "sentry.sdk.name",
    "sentry.sdk.version",
    "url.scheme",
    "url.template",
];

static NAMES: RwLock<Vec<String>> = RwLock::new(vec![]);

/// Names to take out wherever they turn up: computers, projects and profiles. The user
/// and this computer are always among them.
pub fn set_names(names: impl IntoIterator<Item = String>) {
    let mut all: Vec<_> = names
        .into_iter()
        .chain(own_names())
        .map(|name| name.trim().to_owned())
        // Two letters are in too many words to be worth it.
        .filter(|name| name.chars().count() > 2)
        .collect();
    // The longest first, or `api` would be cut out of `api-server`.
    all.sort_by_key(|name| std::cmp::Reverse(name.len()));
    all.dedup();
    if let Ok(mut held) = NAMES.write() {
        *held = all;
    }
}

fn own_names() -> Vec<String> {
    let user = ["USER", "USERNAME", "LOGNAME", "COMPUTERNAME", "HOSTNAME"];
    let home = std::env::home_dir();
    let home = home.as_ref().and_then(|home| home.file_name());
    let host = std::fs::read_to_string("/etc/hostname").ok();
    user.iter()
        .filter_map(|name| std::env::var(name).ok())
        .chain(home.map(|name| name.to_string_lossy().into_owned()))
        .chain(host)
        // Not a name, and meh says it often.
        .filter(|name| name.trim() != "root")
        .collect()
}

macro_rules! regex {
    ($name:ident, $pattern:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}

regex!(
    PEM,
    r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|$)"
);
regex!(
    KNOWN,
    r"\b(sk-|sk_|pk_|rk_|gh[pousr]_|github_pat_|glpat-|xox[a-z]-|AKIA|ASIA|AIza|ya29\.|eyJ|npm_|pypi-|sntr[a-z]+_|hf_)[\w\-./+=]{8,}"
);
regex!(
    SAID,
    r#"(?i)\b(authorization|bearer|password|passwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|client[_-]?secret)(["']?\s*[:=]\s*["']?|\s+)((?:bearer|basic)\s+)?([^\s"',;&}]{8,})"#
);
regex!(LOGIN, r"(\w+://)[^\s/@]+@");
regex!(LONG, r"[\w\-+=]{32,}");
regex!(URL, r#"\b([a-z][a-z0-9+.-]*)://[^\s"'`)>\]]+"#);
regex!(AT, r#"[^\s"'`(<\[]+@[^\s"'`)>\],;]+"#);
regex!(V4, r"\b\d{1,3}(\.\d{1,3}){3}(:\d+)?\b");
regex!(
    V6,
    r"(?i)\[?\b[0-9a-f]{1,4}(:[0-9a-f]{0,4}){3,7}(%\w+)?\]?(:\d+)?|(?:^|\s)\[?::1\]?"
);
regex!(HOST, r"\b([\w-]+(?:\.[\w-]+)*):(\d{2,5})\b");
regex!(
    DOMAIN,
    r"(?i)\b[\w-]+(\.[\w-]+)*\.(com|net|org|io|dev|app|ai|co|local|lan|internal|home|corp|tools|cloud)\b"
);
regex!(
    PATH,
    r#"(?i)(\b[a-z]:[\\/]|\\\\|~[\\/]|/)?[^\s"'`(<\[,;:=]*[\\/][^\s"'`)>\],;:]*"#
);
regex!(ID, r"(?i)\b[0-9a-f][0-9a-f-]{14,}[0-9a-f]\b");
regex!(QUOTED, r#"(^|[\s(\[:=,])('[^']*'|"[^"]*"|‘[^’]*’|“[^”]*”)"#);
regex!(CODE, r"`([^`]*)`");

/// Without keys and tokens, and otherwise as it was. This much always happens, even
/// when somebody wants everything (DG5).
pub fn without_keys(text: &str) -> String {
    let text = PEM.replace_all(text, "[key]");
    let text = KNOWN.replace_all(&text, "[key]");
    let text = SAID.replace_all(&text, |found: &Captures| {
        // `token expired` and `password for` are only words.
        let spaced = found[2].trim().is_empty();
        if spaced && !found[1].eq_ignore_ascii_case("bearer") {
            return found[0].to_owned();
        }
        format!("{}{}[key]", &found[1], &found[2])
    });
    let text = LOGIN.replace_all(&text, "$1[key]@");
    LONG.replace_all(&text, |found: &Captures| {
        let text = &found[0];
        let has = |kind: fn(&u8) -> bool| text.bytes().any(|b| kind(&b));
        let mixed = has(u8::is_ascii_digit) && has(u8::is_ascii_lowercase);
        // A commit is all small letters, and worth keeping.
        if mixed && has(u8::is_ascii_uppercase) {
            "[key]".to_owned()
        } else {
            text.to_owned()
        }
    })
    .into_owned()
}

/// What went wrong, without saying to whom.
pub fn text(text: &str) -> String {
    // More lines than one are a program's own output.
    let first = text.trim().lines().next().unwrap_or_default();
    let text = without_keys(first);
    let text = URL.replace_all(&text, |found: &Captures| {
        if &found[1] == "meh" {
            found[0].to_owned()
        } else {
            format!("{}://…", &found[1])
        }
    });
    let text = AT.replace_all(&text, "[address]");
    let text = V4.replace_all(&text, "[address]");
    let text = V6.replace_all(&text, "[address]");
    let text = PATH.replace_all(&text, |found: &Captures| path(&found[0]));
    let text = DOMAIN.replace_all(&text, "[address]");
    let text = HOST.replace_all(&text, |found: &Captures| {
        if is_code(&found[1]) || found[1].bytes().all(|b| b.is_ascii_digit()) {
            found[0].to_owned()
        } else {
            "[address]".to_owned()
        }
    });
    let text = CODE.replace_all(&text, |found: &Captures| {
        let inside = &found[1];
        let ours = ["Err", "Ok", "None", "Some"].contains(&inside) || inside.contains("::");
        if ours {
            found[0].to_owned()
        } else {
            "`…`".to_owned()
        }
    });
    let text = QUOTED.replace_all(&text, "$1'…'");
    let text = ID.replace_all(&text, |found: &Captures| {
        if found[0].bytes().any(|b| b.is_ascii_digit()) {
            "[id]".to_owned()
        } else {
            found[0].to_owned()
        }
    });
    let mut text = text.into_owned();
    if let Ok(names) = NAMES.read() {
        for name in names.iter() {
            text = without(&text, name);
        }
    }
    if text.len() > LONGEST {
        text.truncate(text.floor_char_boundary(LONGEST));
        text.push('…');
    }
    text
}

/// Takes a name out where it's a word of its own.
fn without(text: &str, name: &str) -> String {
    let (low, name) = (text.to_ascii_lowercase(), name.to_ascii_lowercase());
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    for (at, found) in low.match_indices(&name) {
        let end = at + found.len();
        if part(text[..at].chars().next_back()) || part(text[end..].chars().next()) {
            continue;
        }
        out.push_str(&text[from..at]);
        out.push_str("[name]");
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

fn is_code(name: &str) -> bool {
    [".rs", ".ts", ".js", ".mjs", ".tsx"]
        .iter()
        .any(|end| name.ends_with(end))
}

/// Where in meh's own code, or in a library's. Anything else is somebody's.
fn path(found: &str) -> String {
    let plain = found.replace('\\', "/");
    if let Some(at) = plain.find("crates/meh") {
        return plain[at..].to_owned();
    }
    // …/registry/src/index.crates.io-1949cf8c6b5b557f/tokio-1.48.0/src/task.rs
    if let Some((_, library)) = plain.split_once("/registry/src/") {
        return library.split_once('/').map_or("", |(_, it)| it).to_owned();
    }
    if plain.starts_with("/rustc/") || plain.starts_with("/v1/") || plain.starts_with("/link/") {
        return plain;
    }
    // `either/or`, and types such as `application/json`.
    if ["and/or", "application/json", "text/html", "I/O"].contains(&plain.as_str()) {
        return plain;
    }
    if plain.bytes().any(|b| b.is_ascii_alphanumeric()) {
        "~/…".to_owned()
    } else {
        found.to_owned()
    }
}

/// Every key and token out of a whole report.
pub fn keys_out(value: &mut Value) {
    match value {
        Value::String(text) => *text = without_keys(text),
        Value::Array(all) => all.iter_mut().for_each(keys_out),
        Value::Object(all) => all.values_mut().for_each(keys_out),
        _ => {}
    }
}

/// One thing in a report, or `None` if things of its kind are never sent.
pub fn item(kind: &str, value: Value) -> Option<Value> {
    let Value::Object(mut all) = value else {
        return None;
    };
    match kind {
        "event" => event(&mut all),
        "transaction" => transaction(&mut all),
        // How many starts went well. It has no text but the version.
        "session" => keep(
            &mut all,
            &[
                "sid",
                "init",
                "started",
                "timestamp",
                "status",
                "errors",
                "duration",
                "attrs",
            ],
        ),
        "trace_metric" => all
            .get_mut("items")?
            .as_array_mut()?
            .iter_mut()
            .for_each(|metric| {
                if let Some(attributes) = metric["attributes"].as_object_mut() {
                    facts(attributes);
                }
            }),
        _ => return None,
    }
    Some(Value::Object(all))
}

fn event(all: &mut Map<String, Value>) {
    keep(
        all,
        &[
            "event_id",
            "level",
            "fingerprint",
            "transaction",
            "message",
            "logger",
            "platform",
            "timestamp",
            "release",
            "environment",
            "contexts",
            "exception",
            "threads",
            "tags",
            "debug_meta",
            "sdk",
        ],
    );
    rewrite(all, "message", text);
    contexts(all);
    tags(all);
    for error in values(all, "exception") {
        keep(
            error,
            &[
                "type",
                "value",
                "module",
                "thread_id",
                "mechanism",
                "stacktrace",
            ],
        );
        rewrite(error, "type", text);
        rewrite(error, "value", text);
        if let Some(mechanism) = object(error, "mechanism") {
            keep(mechanism, &["type", "handled"]);
        }
        stack(error);
    }
    for thread in values(all, "threads") {
        keep(thread, &["id", "current", "crashed", "stacktrace"]);
        stack(thread);
    }
    let images = object(all, "debug_meta").and_then(|meta| meta.get_mut("images"));
    for image in images.and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(image) = image.as_object_mut() else {
            continue;
        };
        for name in ["name", "code_file", "debug_file"] {
            rewrite(image, name, |path| {
                path.rsplit(['/', '\\'])
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            });
        }
    }
}

fn transaction(all: &mut Map<String, Value>) {
    keep(
        all,
        &[
            "event_id",
            "type",
            "transaction",
            "transaction_info",
            "platform",
            "timestamp",
            "start_timestamp",
            "release",
            "environment",
            "contexts",
            "spans",
            "tags",
            "sdk",
        ],
    );
    tags(all);
    let trace = object(all, "contexts").and_then(|contexts| object(contexts, "trace"));
    if let Some(name) = trace.and_then(span) {
        all.insert("transaction".into(), name.into());
    }
    contexts(all);
    for inside in values(all, "spans") {
        keep(
            inside,
            &[
                "span_id",
                "trace_id",
                "parent_span_id",
                "same_process_as_parent",
                "op",
                "description",
                "status",
                "timestamp",
                "start_timestamp",
                "data",
            ],
        );
        if let Some(name) = span(inside) {
            inside.insert("description".into(), name.into());
        }
    }
}

/// Cleans what a span says, and gives it another name if its own is about something of
/// the user's: a tool that comes from one of their MCP servers.
fn span(all: &mut Map<String, Value>) -> Option<String> {
    let op = all.get("op").and_then(Value::as_str).map(str::to_owned);
    let data = object(all, "data")?;
    let named = |data: &Map<String, Value>, key: &str| {
        data.get(key).and_then(Value::as_str).map(str::to_owned)
    };
    let theirs = op.as_deref() == Some("mcp.client");
    if theirs {
        data.remove("gen_ai.tool.name");
    }
    let tool = named(data, "gen_ai.tool.name");
    facts(data);
    match op.as_deref() {
        Some("mcp.client") => named(data, "mcp.method.name"),
        Some("gen_ai.execute_tool") if tool.is_some_and(|tool| !is_built_in(&tool)) => {
            Some("execute_tool mcp".to_owned())
        }
        _ => None,
    }
}

/// A tool every copy of an agent has, or one of meh's. Codex calls an MCP server's
/// `server.tool`, and Claude calls it `mcp__server__tool`.
fn is_built_in(tool: &str) -> bool {
    tool.starts_with("mcp__meh__")
        || (!tool.contains("__") && tool.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

fn facts(data: &mut Map<String, Value>) {
    data.retain(|name, _| FACTS.contains(&name.as_str()));
    for (name, value) in data {
        // A metric's say what type they are too.
        let value = if value.is_object() {
            &mut value["value"]
        } else {
            value
        };
        let Value::String(said) = value else { continue };
        *said = match name.as_str() {
            "gen_ai.tool.name" if !is_built_in(said) => "mcp".to_owned(),
            // Written in meh's own code, and full of slashes.
            "gen_ai.tool.name" | "http.route" | "mcp.method.name" | "rpc.method"
            | "url.template" => continue,
            "code.file.path" => path(said),
            _ => text(said),
        };
    }
}

fn contexts(all: &mut Map<String, Value>) {
    let Some(contexts) = object(all, "contexts") else {
        return;
    };
    contexts.retain(|name, _| {
        ["app", "device", "os", "runtime", "rust", "trace"].contains(&name.as_str())
    });
    if let Some(device) = object(contexts, "device") {
        keep(device, &["type", "arch", "family", "model"]);
    }
    if let Some(app) = object(contexts, "app") {
        keep(app, &["type", "app_start_time"]);
    }
    if let Some(trace) = object(contexts, "trace") {
        keep(
            trace,
            &[
                "type",
                "trace_id",
                "span_id",
                "parent_span_id",
                "op",
                "status",
                "data",
            ],
        );
        if let Some(data) = object(trace, "data") {
            facts(data);
        }
    }
}

fn tags(all: &mut Map<String, Value>) {
    if let Some(tags) = object(all, "tags") {
        keep(tags, &["service.name", "service.version"]);
    }
}

fn stack(of: &mut Map<String, Value>) {
    let Some(stack) = object(of, "stacktrace") else {
        return;
    };
    keep(stack, &["frames"]);
    let frames = stack.get_mut("frames").and_then(Value::as_array_mut);
    for frame in frames
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        keep(
            frame,
            &[
                "function",
                "symbol",
                "module",
                "package",
                "filename",
                "abs_path",
                "lineno",
                "colno",
                "in_app",
                "image_addr",
                "instruction_addr",
                "symbol_addr",
                "addr_mode",
            ],
        );
        for name in ["filename", "abs_path", "package"] {
            rewrite(frame, name, |place| {
                // The conversation page's are addresses inside the app.
                let page = place.starts_with("meh://") || place.starts_with("http://meh.");
                if page || !place.contains(['/', '\\']) {
                    place.to_owned()
                } else {
                    path(place)
                }
            });
        }
    }
}

fn keep(all: &mut Map<String, Value>, names: &[&str]) {
    all.retain(|name, _| names.contains(&name.as_str()));
}

fn object<'a>(all: &'a mut Map<String, Value>, name: &str) -> Option<&'a mut Map<String, Value>> {
    all.get_mut(name)?.as_object_mut()
}

/// Sentry's lists are either that, or an object with `values`.
fn values<'a>(
    all: &'a mut Map<String, Value>,
    name: &str,
) -> impl Iterator<Item = &'a mut Map<String, Value>> {
    let list = all.get_mut(name).and_then(|found| {
        if found.is_array() {
            found.as_array_mut()
        } else {
            found.get_mut("values").and_then(Value::as_array_mut)
        }
    });
    list.into_iter().flatten().filter_map(Value::as_object_mut)
}

fn rewrite(all: &mut Map<String, Value>, name: &str, to: impl Fn(&str) -> String) {
    if let Some(Value::String(text)) = all.get_mut(name) {
        *text = to(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_went_wrong_is_said_without_saying_to_whom() {
        set_names(["gpu-01", "api-server", "Work Claude"].map(str::to_owned));
        for (said, sent) in [
            ("couldn't save a thread", "couldn't save a thread"),
            (
                "Permission denied (os error 13)",
                "Permission denied (os error 13)",
            ),
            (
                "couldn't read /home/dana/src/api/.env: No such file or directory (os error 2)",
                "couldn't read ~/…: No such file or directory (os error 2)",
            ),
            (r"couldn't read C:\Users\dana\meh.json", "couldn't read ~/…"),
            (
                "fatal: 'secret plan' is already checked out at '/x/y z'",
                "fatal: '…' is already checked out at '…'",
            ),
            (
                "fatal: a branch named meh/fix-login exists",
                "fatal: a branch named ~/… exists",
            ),
            (
                "error sending request for url (https://linux-01.tail1234.ts.net:7433/v1/threads)",
                "error sending request for url (https://…)",
            ),
            (
                "couldn't clone git@github.com:acme/api.git",
                "couldn't clone [address]",
            ),
            ("dana@acme.dev isn't signed in", "[address] isn't signed in"),
            (
                "connect to 192.168.1.20:7433 failed",
                "connect to [address] failed",
            ),
            (
                "connect to [fd7a:115c:a1e0::1]:7433 failed",
                "connect to [address] failed",
            ),
            ("linux-01.lan refused", "[address] refused"),
            ("nas:8080 refused", "[address] refused"),
            (
                "gpu-01 is offline, and so is GPU-01.",
                "[name] is offline, and so is [name].",
            ),
            ("Work Claude has no room", "[name] has no room"),
            (
                "called `Result::unwrap()` on an `Err` value: `my-secret`",
                "called `Result::unwrap()` on an `Err` value: `…`",
            ),
            (
                "crates/mehd/src/worker.rs:12:9 went wrong",
                "crates/mehd/src/worker.rs:12:9 went wrong",
            ),
            ("the first line\nand somebody's output", "the first line"),
            (
                "commit 1f3a9c0b7d5e4f2a8b6c isn't here",
                "commit [id] isn't here",
            ),
        ] {
            assert_eq!(text(said), sent);
        }
        assert!(text(&"long ".repeat(500)).len() < LONGEST + 5);
    }

    #[test]
    fn keys_never_leave_even_when_everything_else_does() {
        for (said, sent) in [
            ("key sk-ant-REDACTED", "key [key]"),
            (
                "GITHUB_TOKEN=ghp_abcdefghij0123456789",
                "GITHUB_TOKEN=[key]",
            ),
            (
                "Authorization: Bearer abcdefgh.ijkl",
                "Authorization: [key]",
            ),
            (
                r#"{"password": "hunter2-hunter2"}"#,
                r#"{"password": "[key]"}"#,
            ),
            ("postgres://dana:hunter2@db/app", "postgres://[key]@db/app"),
            ("the token expired yesterday", "the token expired yesterday"),
            (
                "commit da39a3ee5e6b4b0d3255bfef95601890afd80709",
                "commit da39a3ee5e6b4b0d3255bfef95601890afd80709",
            ),
            ("x aB3dE5gH7jK9mN1pQ3sT5vW7yZ9bC1dE3 y", "x [key] y"),
        ] {
            assert_eq!(without_keys(said), sent);
        }
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----";
        assert_eq!(without_keys(pem), "[key]");
    }

    #[test]
    fn only_what_is_named_gets_through() {
        let sent = item(
            "event",
            json!({
                "event_id": "1", "message": "couldn't save", "server_name": "gpu",
                "user": {"ip_address": "{{auto}}"}, "extra": {"secret": 1},
                "breadcrumbs": {"values": [{"message": "secret"}]},
                "tags": {"service.name": "mehd", "thread": "secret"},
                "contexts": {
                    "device": {"type": "device", "arch": "x86_64", "name": "secret"},
                    "Rust Tracing Fields": {"gen_ai.conversation.id": "secret"},
                    "trace": {"trace_id": "2", "data": {"gen_ai.input.messages": "secret"}},
                },
                "exception": {"values": [{
                    "type": "Error", "value": "couldn't read /secret/plan",
                    "stacktrace": {"frames": [
                        {"abs_path": "/home/secret/src/meh/crates/mehd/src/worker.rs", "lineno": 3, "vars": {"a": "secret"}},
                        {"abs_path": "/home/secret/.cargo/registry/src/index.crates.io-1/tokio-1.4/src/a.rs"},
                        {"filename": "/home/secret/build/x.c"},
                        {"filename": "meh://page/", "lineno": 31},
                    ]},
                }]},
                "debug_meta": {"images": [{"type": "symbolic", "name": "/home/secret/bin/mehd", "id": "3"}]},
            }),
        )
        .unwrap();
        assert!(!sent.to_string().contains("secret"), "{sent:#}");
        assert_eq!(sent["tags"], json!({"service.name": "mehd"}));
        let frames = &sent["exception"]["values"][0]["stacktrace"]["frames"];
        assert_eq!(frames[0]["abs_path"], "crates/mehd/src/worker.rs");
        assert_eq!(frames[1]["abs_path"], "tokio-1.4/src/a.rs");
        assert_eq!(frames[2]["filename"], "~/…");
        assert_eq!(frames[3]["filename"], "meh://page/");
        assert_eq!(sent["debug_meta"]["images"][0]["name"], "mehd");
        assert_eq!(
            item("log", json!({"items": []})),
            None,
            "logs are never sent"
        );
        assert_eq!(item("attachment", json!({})), None);
    }

    #[test]
    fn spans_keep_names_and_timings_and_lose_what_was_said() {
        let tool = |name: &str| {
            json!({
                "op": "gen_ai.execute_tool", "description": format!("execute_tool {name}"),
                "start_timestamp": 1, "timestamp": 2,
                "data": {
                    "gen_ai.tool.name": name, "gen_ai.tool.call.arguments": "cat secret",
                    "gen_ai.conversation.id": "secret", "server.address": "secret",
                },
            })
        };
        let sent = item(
            "transaction",
            json!({
                "transaction": "invoke_agent Codex",
                "contexts": {"trace": {"op": "gen_ai.invoke_agent", "data": {
                    "gen_ai.request.model": "gpt-6-luna", "gen_ai.usage.input_tokens": 1000,
                    "gen_ai.output.messages": "secret",
                }}},
                "spans": [tool("Bash"), tool("mcp__secret__read"), tool("secret.read"), {
                    "op": "mcp.client", "description": "tools/call secret",
                    "data": {"mcp.method.name": "tools/call", "gen_ai.tool.name": "secret"},
                }],
            }),
        )
        .unwrap();
        assert!(!sent.to_string().contains("secret"), "{sent:#}");
        assert_eq!(sent["transaction"], "invoke_agent Codex");
        let data = &sent["contexts"]["trace"]["data"];
        assert_eq!(data["gen_ai.request.model"], "gpt-6-luna");
        assert_eq!(data["gen_ai.usage.input_tokens"], 1000);
        let names: Vec<_> = (0..4)
            .map(|at| sent["spans"][at]["description"].clone())
            .collect();
        assert_eq!(
            names,
            [
                "execute_tool Bash",
                "execute_tool mcp",
                "execute_tool mcp",
                "tools/call"
            ]
        );
    }

    #[test]
    fn a_metric_says_what_it_measured_and_nothing_about_you() {
        let attribute = |value: &str| json!({"type": "string", "value": value});
        let sent = item(
            "trace_metric",
            json!({"items": [{
                "name": "gen_ai.execute_tool.duration", "value": 1.5,
                "attributes": {
                    "gen_ai.tool.name": attribute("mcp__secret__read"),
                    "gen_ai.agent.name": attribute("Claude Code"),
                    "server.address": attribute("secret"),
                },
            }]}),
        )
        .unwrap();
        assert!(!sent.to_string().contains("secret"), "{sent:#}");
        let attributes = &sent["items"][0]["attributes"];
        assert_eq!(attributes["gen_ai.tool.name"]["value"], "mcp");
        assert_eq!(attributes["gen_ai.agent.name"]["value"], "Claude Code");
    }
}
