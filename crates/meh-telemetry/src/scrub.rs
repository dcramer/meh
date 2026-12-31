use crate::error_kind::{KIND, kind};
use regex::{Captures, Regex};
use serde_json::{Map, Value};
use std::sync::{LazyLock, RwLock};

const LONGEST: usize = 400;

const FACTS: [&str; 57] = [
    "code.file.path",
    "code.line.number",
    "code.module.name",
    "error.type",
    "event.name",
    "gen_ai.agent.name",
    "gen_ai.conversation.id",
    "gen_ai.operation.name",
    "gen_ai.provider.name",
    "gen_ai.request.model",
    "gen_ai.response.time_to_first_chunk",
    "gen_ai.tool.name",
    "gen_ai.tool.type",
    "gen_ai.usage.cache_read.input_tokens",
    "gen_ai.usage.cache_creation.input_tokens",
    "gen_ai.usage.input_tokens",
    "gen_ai.usage.output_tokens",
    "http.request.method",
    "http.response.body.size",
    "http.response.status_code",
    "http.route",
    "mcp.method.name",
    "meh.asked",
    "meh.away_ms",
    "meh.bytes",
    "meh.effort",
    "meh.events",
    "meh.gateway_ms",
    "meh.panel",
    "meh.picture",
    "meh.queued",
    "meh.screen",
    "meh.script_ms",
    "meh.thread",
    "meh.took_ms",
    "meh.tries",
    "meh.usage.of",
    "meh.was_here",
    "meh.way",
    "network.protocol.version",
    "os.name",
    "otel.kind",
    "otel.status_code",
    "process.executable.name",
    "process.exit.code",
    "process.uptime",
    "rpc.method",
    "rpc.system.name",
    "sentry.environment",
    "sentry.previous_trace",
    "sentry.release",
    "sentry.sdk.name",
    "sentry.sdk.version",
    "service.name",
    "session.id",
    "url.scheme",
    "url.template",
];

const IDS: [&str; 3] = ["gen_ai.conversation.id", "meh.thread", "session.id"];

static NAMES: RwLock<Vec<String>> = RwLock::new(vec![]);

pub fn normalize_redacted_names(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut all: Vec<_> = names
        .into_iter()
        .map(|name| name.trim().to_owned())
        .filter(|name| name.chars().count() > 2)
        .collect();
    all.sort();
    all.dedup();
    all
}

pub fn set_redacted_names(names: impl IntoIterator<Item = String>) {
    let mut all = normalize_redacted_names(names.into_iter().chain(own_names()));
    all.sort_by_key(|name| std::cmp::Reverse(name.len()));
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
regex!(WORD, r"\b\w+\b");
regex!(ID, r"(?i)\b[0-9a-f][0-9a-f-]{14,}[0-9a-f]\b");
regex!(QUOTED, r#"(^|[\s(\[:=,])('[^']*'|"[^"]*"|‘[^’]*’|“[^”]*”)"#);
regex!(CODE, r"`[^`]*`");
regex!(ULID, r"^[0-7][0-9A-HJKMNP-TV-Z]{25}$");
regex!(QUOTE, r#"(?:^|[\s(\[:=,])['"‘“]|`"#);
regex!(
    OURS,
    r"^`(Err|Ok|None|Some|(Result|Option)::\w+\(\)|left [=!]= right)`"
);

const UNWRAPPED: &str = "` value: ";

pub(crate) fn is_id(word: &str) -> bool {
    ULID.is_match(word)
}

pub(crate) fn own_words(said: &str) -> String {
    if let Some((before, error)) = said.split_once(UNWRAPPED) {
        return format!("{}{UNWRAPPED}{}", before, kind(error));
    }
    let first = said.trim().lines().next().unwrap_or_default();
    let mut from = 0;
    while let Some(found) = QUOTE.find_at(first, from) {
        let quote = found.as_str().char_indices().next_back();
        let at = found.start() + quote.map_or(0, |(at, _)| at);
        let Some(ours) = OURS.find(&first[at..]) else {
            return format!("{}…", &first[..at]);
        };
        from = at + ours.end();
    }
    first.to_owned()
}

pub fn redact_keys(text: &str) -> String {
    let text = without_known_keys(text);
    LONG.replace_all(&text, |found: &Captures| {
        let text = &found[0];
        let has = |kind: fn(&u8) -> bool| text.bytes().any(|b| kind(&b));
        let mixed = has(u8::is_ascii_digit) && has(u8::is_ascii_lowercase);
        if mixed && has(u8::is_ascii_uppercase) {
            "[key]".to_owned()
        } else {
            text.to_owned()
        }
    })
    .into_owned()
}

pub fn without_known_keys(text: &str) -> String {
    let text = PEM.replace_all(text, "[key]");
    let text = KNOWN.replace_all(&text, "[key]");
    let text = SAID.replace_all(&text, |found: &Captures| {
        let spaced = found[2].trim().is_empty();
        if spaced && !found[1].eq_ignore_ascii_case("bearer") {
            return found[0].to_owned();
        }
        format!("{}{}[key]", &found[1], &found[2])
    });
    LOGIN.replace_all(&text, "$1[key]@").into_owned()
}

pub fn text(text: &str) -> String {
    let first = text.trim().lines().next().unwrap_or_default();
    let text = redact_keys(first);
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
        if OURS.is_match(&found[0]) {
            found[0].to_owned()
        } else {
            "`…`".to_owned()
        }
    });
    let text = QUOTED.replace_all(&text, "$1'…'");
    let text = WORD.replace_all(&text, |found: &Captures| {
        if is_id(&found[0]) {
            "[id]".to_owned()
        } else {
            found[0].to_owned()
        }
    });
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

fn path(found: &str) -> String {
    let plain = found.replace('\\', "/");
    if let Some(at) = plain.find("crates/meh") {
        return plain[at..].to_owned();
    }
    if let Some((_, library)) = plain.split_once("/registry/src/") {
        return library.split_once('/').map_or("", |(_, it)| it).to_owned();
    }
    let is_a_request = matches!(plain.as_bytes(), [b'/', b'v', b'0'..=b'9', b'/', ..]);
    if is_a_request || plain.starts_with("/rustc/") || plain.starts_with("/link/") {
        return plain;
    }
    if ["and/or", "application/json", "text/html", "I/O"].contains(&plain.as_str()) {
        return plain;
    }
    if plain.bytes().any(|b| b.is_ascii_alphanumeric()) {
        "~/…".to_owned()
    } else {
        found.to_owned()
    }
}

pub fn keys_out(value: &mut Value) {
    match value {
        Value::String(text) => *text = without_known_keys(text),
        Value::Array(all) => all.iter_mut().for_each(keys_out),
        Value::Object(all) => all.values_mut().for_each(keys_out),
        _ => {}
    }
}

pub fn item(kind: &str, value: Value) -> Option<Value> {
    let Value::Object(mut all) = value else {
        return None;
    };
    match kind {
        "event" => event(&mut all),
        "transaction" => transaction(&mut all),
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
        "log" => all
            .get_mut("items")?
            .as_array_mut()?
            .iter_mut()
            .for_each(happened),
        _ => return None,
    }
    Some(Value::Object(all))
}

fn happened(log: &mut Value) {
    let Some(log) = log.as_object_mut() else {
        return;
    };
    let keys = ["attributes", "body", "level", "timestamp", "trace_id"];
    keep(log, &keys);
    if let Some(attributes) = object(log, "attributes") {
        facts(attributes);
        let name = attributes
            .get("event.name")
            .map(|name| name["value"].clone());
        log.insert("body".into(), name.unwrap_or_default());
    }
}

fn is_an_id(id: &Value) -> bool {
    let id = id.get("value").unwrap_or(id).as_str().unwrap_or_default();
    [26, 32].contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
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
    rewrite(all, "message", words);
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
        rewrite(error, "type", words);
        match why(error) {
            Some(why) => error.insert("value".into(), why.into()),
            None => error.remove("value"),
        };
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

fn words(said: &str) -> String {
    text(&own_words(said))
}

fn why(error: &Map<String, Value>) -> Option<String> {
    let mechanism = error.get("mechanism")?;
    let why = if mechanism["type"] == "panic" {
        words(error.get("value")?.as_str()?)
    } else {
        text(mechanism["data"][KIND].as_str()?)
    };
    Some(why).filter(|why| !why.is_empty())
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

fn is_built_in(tool: &str) -> bool {
    meh_mcp_server::built_in::is_telemetry_built_in_tool(tool)
        || (!tool.contains("__") && tool.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

fn facts(data: &mut Map<String, Value>) {
    data.retain(|name, value| {
        let name = name.as_str();
        FACTS.contains(&name) && (!IDS.contains(&name) || is_an_id(value))
    });
    for (name, value) in data {
        let value = if value.is_object() {
            &mut value["value"]
        } else {
            value
        };
        let Value::String(said) = value else { continue };
        *said = match name.as_str() {
            name if IDS.contains(&name) => continue,
            "gen_ai.tool.name" if !is_built_in(said) => "mcp".to_owned(),
            "gen_ai.tool.name"
            | "event.name"
            | "http.route"
            | "mcp.method.name"
            | "meh.panel"
            | "meh.screen"
            | "rpc.method"
            | "sentry.environment"
            | "sentry.previous_trace"
            | "sentry.release"
            | "sentry.sdk.name"
            | "sentry.sdk.version"
            | "service.name"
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
                "links",
            ],
        );
        if let Some(data) = object(trace, "data") {
            facts(data);
        }
    }
}

fn tags(all: &mut Map<String, Value>) {
    if let Some(tags) = object(all, "tags") {
        tags.retain(|name, value| match name.as_str() {
            "service.name" | "service.version" => true,
            name => IDS.contains(&name) && is_an_id(value),
        });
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
        set_redacted_names(["gpu-01", "api-server", "Work Claude"].map(str::to_owned));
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
                "POST /v2/threads/{thread}/messages",
                "POST /v2/threads/{thread}/messages",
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
            (
                "couldn't clean up thread 01MA2FSJ5FDC4VP6NG9ENT5CPA",
                "couldn't clean up thread [id]",
            ),
        ] {
            assert_eq!(text(said), sent);
        }
        assert!(text(&"long ".repeat(500)).len() < LONGEST + 5);
    }

    #[test]
    fn a_crash_says_what_meh_said_and_not_what_it_was_reading() {
        for (said, sent) in [
            (
                "index out of bounds: the len is 3 but the index is 5",
                "index out of bounds: the len is 3 but the index is 5",
            ),
            (
                "called `Option::unwrap()` on a `None` value",
                "called `Option::unwrap()` on a `None` value",
            ),
            (
                "called `Result::unwrap()` on an `Err` value: Git(\"fatal: \\\"plan\\\" secret\")",
                "called `Result::unwrap()` on an `Err` value: Git(…)",
            ),
            (
                "called `Result::unwrap()` on an `Err` value: fatal: secret",
                "called `Result::unwrap()` on an `Err` value:",
            ),
            (
                "it has a folder: Git(\"fatal: \\\"plan\\\" secret\")",
                "it has a folder: Git(…",
            ),
            (
                "end byte index 9 is not a char boundary; it is inside 'é' (bytes 8..10) of `secret`",
                "end byte index 9 is not a char boundary; it is inside …",
            ),
            (
                "start byte index 90 is out of bounds of `fn secret() {\n  std::fs::read(plan)\n}`",
                "start byte index 90 is out of bounds of …",
            ),
            (
                "start byte index 90 is out of bounds of `use `std::fs` in secret`",
                "start byte index 90 is out of bounds of …",
            ),
            (
                "assertion `left == right` failed\n  left: \"secret\"",
                "assertion `left == right` failed",
            ),
        ] {
            assert_eq!(words(said).trim(), sent);
        }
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
            assert_eq!(redact_keys(said), sent);
        }
        let folder = "/tmp/meh-moving-0000000001W7QNK4DRSGXTH45R";
        assert_eq!(redact_keys(folder), "/tmp/[key]");
        assert_eq!(without_known_keys(folder), folder);
        assert_eq!(without_known_keys("ghp_abcdefghij0123456789"), "[key]");
        let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----";
        assert_eq!(redact_keys(pem), "[key]");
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
                "spans": [
                    tool("Bash"),
                    tool("mcp__meh__thread_start"),
                    tool("mcp__meh_spaces__space_update"),
                    tool("mcp__meh_artifacts__artifact_create"),
                    tool("mcp__meh_connectors__secret_find"),
                    tool("mcp__secret__read"),
                    tool("secret.read"),
                    {
                        "op": "mcp.client", "description": "tools/call secret",
                        "data": {"mcp.method.name": "tools/call", "gen_ai.tool.name": "secret"},
                    },
                ],
            }),
        )
        .unwrap();
        assert!(!sent.to_string().contains("secret"), "{sent:#}");
        assert_eq!(sent["transaction"], "invoke_agent Codex");
        let data = &sent["contexts"]["trace"]["data"];
        assert_eq!(data["gen_ai.request.model"], "gpt-6-luna");
        assert_eq!(data["gen_ai.usage.input_tokens"], 1000);
        let names: Vec<_> = (0..8)
            .map(|at| sent["spans"][at]["description"].clone())
            .collect();
        assert_eq!(
            names,
            [
                "execute_tool Bash",
                "execute_tool mcp__meh__thread_start",
                "execute_tool mcp__meh_spaces__space_update",
                "execute_tool mcp__meh_artifacts__artifact_create",
                "execute_tool mcp",
                "execute_tool mcp",
                "execute_tool mcp",
                "tools/call"
            ]
        );
        assert_eq!(
            sent["spans"][2]["data"]["gen_ai.tool.name"],
            "mcp__meh_spaces__space_update"
        );
        assert_eq!(
            sent["spans"][3]["data"]["gen_ai.tool.name"],
            "mcp__meh_artifacts__artifact_create"
        );
        assert_eq!(sent["spans"][4]["data"]["gen_ai.tool.name"], "mcp");
    }

    #[test]
    fn what_opening_took_is_sent_with_the_panels_name_and_not_whose_it_is() {
        let sent = item(
            "transaction",
            json!({
                "transaction": "open panel",
                "contexts": {"trace": {"op": "ui.load", "data": {
                    "meh.panel": "pull_request", "meh.screen": "panel", "meh.events": 667,
                    "gen_ai.conversation.id": "secret",
                }}},
                "spans": [{
                    "op": "ui.load.step", "description": "draw",
                    "data": {"meh.script_ms": 19.5, "url.path": "secret"},
                }],
            }),
        )
        .unwrap();
        assert!(!sent.to_string().contains("secret"), "{sent:#}");
        let data = &sent["contexts"]["trace"]["data"];
        assert_eq!(data["meh.panel"], "pull_request");
        assert_eq!(data["meh.events"], 667);
        assert_eq!(sent["spans"][0]["data"]["meh.script_ms"], 19.5);
    }

    #[test]
    fn which_program_and_release_it_was_is_told_even_when_a_project_has_that_name() {
        set_redacted_names(["meh", "gpu-01", "api-server", "Work Claude"].map(str::to_owned));
        let ours = json!({
            "service.name": "meh-app",
            "sentry.release": "meh@0.1.0-dev.980+afa6892",
            "sentry.environment": "development",
            "sentry.sdk.name": "sentry.rust",
            "sentry.sdk.version": "0.46.0",
        });
        let mut data = ours.as_object().unwrap().clone();
        facts(&mut data);
        assert_eq!(Value::Object(data), ours);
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
                    "meh.asked": attribute("send message"),
                    "meh.picture": attribute("preview"),
                    "server.address": attribute("secret"),
                },
            }]}),
        )
        .unwrap();
        assert!(!sent.to_string().contains("secret"), "{sent:#}");
        let attributes = &sent["items"][0]["attributes"];
        assert_eq!(attributes["gen_ai.tool.name"]["value"], "mcp");
        assert_eq!(attributes["gen_ai.agent.name"]["value"], "Claude Code");
        assert_eq!(attributes["meh.asked"]["value"], "send message");
        assert_eq!(attributes["meh.picture"]["value"], "preview");
    }
}
