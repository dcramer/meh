use super::{
    API, MAX_PAGES, MAX_WIDGET_TOOL_NAME, MAX_WIDGETS, SINCE_ARTIFACTS, SINCE_PAGES,
    SINCE_RESOURCES, SINCE_THREAD_EVENTS, SINCE_WEBHOOK_RELAY, SINCE_WIDGETS, Said, command,
    resources::{LONGEST_URI, MAX_RESOURCES},
    thread_events::{
        LONGEST_ARGUMENT, LONGEST_ARGUMENT_NAME, LONGEST_EVENT_NAME, MAX_ARGUMENTS,
        MAX_THREAD_EVENTS,
    },
};
use crate::schema::{also, written};
use serde_json::{Value, json};

const SINCE_A_SCHEMA: u32 = 16;
const OPTION_NAME: &str = "^[a-z_]{1,40}$";
const NOT_BLANK: &str = r"\S";
const NAME: &str = "^[a-z0-9-]{1,40}$";
const WIDGET_TOOL: &str = "^[A-Za-z0-9_][A-Za-z0-9._:/-]{0,127}$";
const RESOURCE: &str = "^[a-z][a-z0-9_]{0,31}$";
const RESOURCE_URI: &str = r"^[a-z][a-z0-9+-]*://[!-z|~]*\{repository\}[!-z|~]*$";
const EVENT: &str = "^[!-~]+$";
const ARGUMENT: &str = "^[A-Za-z_][A-Za-z0-9_-]*$";
const ARGUMENT_TEXT: &str = r"^([^{}]|\{repository\}|\{branch\})*$";
const PLAIN: &str = r"^[!#-\[\]-~]+$";
const POINTER: &str = r"^/[!#-\[\]-~]*$";
const WORD: &str = "^(Basic )?(?![Bb][Aa][Ss][Ii][Cc]$)[A-Za-z0-9-]{1,40}$";
const VERSION: &str = r"^[0-9]+\.[0-9]+\.[0-9]+([-+][A-Za-z0-9.+-]*)?$";
const PATH: &str = r"^(?!(.*/)?\.+(/|$))[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)*$";
const PACKAGE: &str =
    r"^(@[a-z0-9][a-z0-9._-]*/)?([a-z0-9]|\$\{SYSTEM\})([a-z0-9._-]|\$\{SYSTEM\})*(@.*)?$";
const REPOSITORY: &str = r"^(?!\.+/)[A-Za-z0-9._-]{1,100}/(?!\.+$)[A-Za-z0-9._-]{1,100}$";
const SYSTEM: &str = "^(linux|darwin)-(x64|arm64)$";
const VARIABLE: &str = "^(?!MEH_|[Nn][Oo]_[Pp][Rr][Oo][Xx][Yy]$)[A-Za-z_][A-Za-z0-9_]*$";
const PROGRAM: &str = "^ *[A-Za-z0-9_+][A-Za-z0-9 ._+-]*$";
const LABEL: &str = "[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?";
const LAST_LABEL: &str = "[a-z]([a-z0-9-]{0,61}[a-z0-9])?";
const NEVER_PUBLIC: &str = r"(?![^/]*\.(localhost|local|internal|arpa)(/|$))";

fn host() -> String {
    format!(r"{NEVER_PUBLIC}({LABEL}\.)+{LAST_LABEL}")
}

fn address() -> Value {
    json!({"pattern": format!(r"^https://{}(/[!$->@-\[\]-~]*)?$", host()), "maxLength": 500})
}

fn has(part: &str, its: Value) -> Value {
    json!({"required": [part], "properties": {part: its}})
}

fn needs(what: Value, needs: Value) -> Value {
    json!({"if": what, "then": needs})
}

fn has_a_name(part: &str) -> Value {
    let named = has("name", json!({"pattern": NOT_BLANK}));
    json!({"properties": {part: {"anyOf": [{"type": "null"}, named]}}})
}

fn is_named() -> Value {
    let on_top = has("name", json!({"type": "string", "pattern": NOT_BLANK}));
    let screens = has_a_name("screens");
    let there = json!({"type": "object"});
    let has_a_part = [
        has("panel", there.clone()),
        has("page", there.clone()),
        has("pages", json!({"type": "object", "minProperties": 1})),
        has("server", has("screens", there)),
    ];
    let in_each = json!({"allOf": [has_a_name("panel"), has_a_name("page"),
        {"properties": {"server": screens}}, {"anyOf": has_a_part}]});
    json!({"anyOf": [on_top, in_each]})
}

pub fn schema() -> Value {
    let mut all = written::<Said>(
        "What plugin.json of an extension has for meh",
        |generator| generator.subschema_for::<command::Said>(),
    );
    let there = json!({"type": "object"});
    let its_account = has("page", has("of", json!({"const": "account"})));
    let pages_account = has(
        "pages",
        json!({
            "type": "object",
            "not": {
                "additionalProperties": {
                    "not": has("of", json!({"const": "account"}))
                }
            }
        }),
    );
    let has_pages = has("pages", json!({"type": "object", "minProperties": 1}));
    let needs_pages_api = has("api", json!({"minimum": SINCE_PAGES}));
    let has_widgets = has("widgets", json!({"type": "array", "minItems": 1}));
    let needs_widgets_api = has("api", json!({"minimum": SINCE_WIDGETS}));
    let has_tools = has("tools", json!({"type": "array", "minItems": 1}));
    let needs_artifacts_api = has("api", json!({"minimum": SINCE_ARTIFACTS}));
    let has_artifact_tool = has(
        "tools",
        json!({"contains": has("target", json!({"const": "artifact"}))}),
    );
    let has_artifacts_scope = has("scopes", has("artifacts", json!({"const": true})));
    let has_an_account = has("account", there.clone());
    let has_resources = has("resources", json!({"type": "object", "minProperties": 1}));
    let needs_panel_and_account = json!({"allOf": [has("panel", there.clone()), has_an_account.clone(),
        has("api", json!({"minimum": SINCE_RESOURCES}))]});
    let has_thread_events = has("thread_events", json!({"type": "array", "minItems": 1}));
    let needs_thread_events_api = has("api", json!({"minimum": SINCE_THREAD_EVENTS}));
    let is_a_webhook_relay = has("webhook_relay", json!({"const": true}));
    let origin = json!({"type": "string", "pattern": format!("^https://{}$", host())});
    let needs_a_resource = json!({"allOf": [
        has("account", json!({"allOf": [there.clone(), has("resource", origin)]})),
        has("hosts", json!({"type": "array", "minItems": 1})),
        has("api", json!({"minimum": SINCE_WEBHOOK_RELAY})),
    ]});
    also(
        &mut all,
        "/definitions/Ours",
        json!({"additionalProperties": false, "allOf": [
            is_named(),
            needs(has("settings", there), has_an_account.clone()),
            needs(its_account, has_an_account.clone()),
            needs(pages_account, has_an_account),
            needs(has_pages, needs_pages_api),
            needs(has_widgets, needs_widgets_api),
            needs(has_tools, needs_artifacts_api),
            needs(has_artifact_tool, has_artifacts_scope),
            needs(has_resources, needs_panel_and_account),
            needs(has_thread_events, needs_thread_events_api),
            needs(is_a_webhook_relay, needs_a_resource),
        ]}),
    );
    let word = json!({"type": "string", "pattern": WORD});
    let git = json!({"items": {"pattern": format!(r"^(\*\.)?{}$", host())}, "maxItems": 16,
        "if": {"minItems": 1}, "then": {"contains": {"pattern": r"^[^*]"}}});
    let host = json!({"pattern": format!("^{}$", host()), "maxLength": 253});
    let of_a_system = json!({"propertyNames": {"pattern": SYSTEM}, "minProperties": 1});
    let text = json!({"type": "string"});
    let programs = json!({"pattern": PROGRAM});
    for (at, more) in [
        (
            "Ours/properties/api",
            json!({"minimum": SINCE_A_SCHEMA, "maximum": API}),
        ),
        (
            "Ours/properties/pages",
            json!({
                "propertyNames": {"pattern": NAME},
                "maxProperties": MAX_PAGES,
                "additionalProperties": {
                    "allOf": [
                        {"$ref": "#/definitions/Page"},
                        has("name", json!({"pattern": NOT_BLANK})),
                    ]
                }
            }),
        ),
        (
            "Ours/properties/options",
            json!({
                "propertyNames": {"pattern": OPTION_NAME},
                "maxProperties": 8
            }),
        ),
        ("Choice/properties/name", json!({"pattern": NOT_BLANK})),
        (
            "Ours/properties/widgets",
            json!({
                "maxItems": MAX_WIDGETS,
                "uniqueItems": true,
                "items": {
                    "pattern": WIDGET_TOOL,
                    "maxLength": MAX_WIDGET_TOOL_NAME
                }
            }),
        ),
        (
            "Ours/properties/tools",
            json!({
                "maxItems": super::tools::MOST_TOOLS,
                "items": { "$ref": "#/definitions/Tool" }
            }),
        ),
        (
            "Tool/properties/name",
            json!({
                "pattern": super::tools::TOOL_NAME_PATTERN,
                "maxLength": super::tools::LONGEST_TOOL_NAME
            }),
        ),
        (
            "Tool/properties/description",
            json!({
                "pattern": NOT_BLANK,
                "maxLength": super::tools::LONGEST_TOOL_DESCRIPTION
            }),
        ),
        (
            "Tool/properties/input_schema",
            json!({
                "type": "object",
                "required": ["type"],
                "properties": { "type": { "const": "object" } }
            }),
        ),
        (
            "Ours/properties/resources",
            json!({
                "propertyNames": {"pattern": RESOURCE},
                "maxProperties": MAX_RESOURCES,
                "additionalProperties": {"type": "string", "pattern": RESOURCE_URI, "maxLength": LONGEST_URI}
            }),
        ),
        (
            "Ours/properties/thread_events",
            json!({"maxItems": MAX_THREAD_EVENTS}),
        ),
        (
            "ThreadEvent/properties/event",
            json!({"pattern": EVENT, "maxLength": LONGEST_EVENT_NAME}),
        ),
        (
            "ThreadEvent/properties/arguments",
            json!({
                "propertyNames": {"pattern": ARGUMENT, "maxLength": LONGEST_ARGUMENT_NAME},
                "maxProperties": MAX_ARGUMENTS,
                "additionalProperties": {
                    "type": ["string", "number", "boolean"],
                    "pattern": ARGUMENT_TEXT,
                    "maxLength": LONGEST_ARGUMENT,
                },
            }),
        ),
        (
            "Reads/anyOf/1/items",
            json!({"minLength": 1, "pattern": r"^[^\u0000-\u001f\u007f-\u009f]+$"}),
        ),
        (
            "Panel/properties/opens",
            json!({"enum": ["file", "change", null]}),
        ),
        ("Account/properties/authorize", address()),
        ("Account/properties/token", address()),
        (
            "Account/properties/client",
            json!({"pattern": PLAIN, "maxLength": 500}),
        ),
        (
            "Account/properties/scopes/items",
            json!({"pattern": PLAIN, "maxLength": 500}),
        ),
        (
            "Account/properties/scopes",
            json!({"maxItems": 100, "uniqueItems": false}),
        ),
        (
            "Account/properties/hosts",
            json!({"propertyNames": host, "additionalProperties": word, "minProperties": 1, "maxProperties": 16}),
        ),
        (
            "Account/properties",
            json!({"commands": {"type": "object", "propertyNames": {"pattern": NAME}, "additionalProperties": {"$ref": "#/definitions/Command"}}}),
        ),
        ("Who/properties/url", address()),
        (
            "Who/properties/pointer",
            json!({"pattern": POINTER, "maxLength": 500}),
        ),
        (
            "Command",
            json!({"oneOf": [
                {"required": ["npm", "since"], "properties": {"npm": text, "since": text, "github": false, "version": false, "get": false},
                    "if": has("npm", json!({"pattern": r"\$\{SYSTEM\}"})),
                    "then": has("file", json!({"type": ["string", "object"]})),
                    "else": {"properties": {"file": {"type": "null"}}}},
                {"required": ["github", "since", "file"], "properties": {"github": text, "since": text, "npm": false, "version": false, "get": false, "file": {"type": "object"}}},
                {"required": ["version", "get"], "properties": {"version": text, "get": {"type": "object"}, "npm": false, "github": false, "since": false, "file": false}},
            ]}),
        ),
        (
            "Command/properties/npm",
            json!({"pattern": PACKAGE, "maxLength": 200}),
        ),
        ("Command/properties/github", json!({"pattern": REPOSITORY})),
        ("Command/properties/since", json!({"pattern": VERSION})),
        ("Command/properties/version", json!({"pattern": VERSION})),
        ("Command/properties/get", of_a_system),
        ("Command/properties/git", git),
        (
            "Command/properties/files",
            json!({"propertyNames": {"pattern": PATH, "maxLength": 100}}),
        ),
        (
            "Command/properties/env",
            json!({"propertyNames": {"pattern": VARIABLE}}),
        ),
        (
            "Command/properties/env/additionalProperties",
            json!({"maxLength": 500}),
        ),
        (
            "FileInside/anyOf/1",
            json!({"propertyNames": {"pattern": SYSTEM}, "minProperties": 1}),
        ),
        ("Download/properties/url", address()),
        (
            "Download/properties/sha256",
            json!({"pattern": "^[0-9a-f]{64}$"}),
        ),
        (
            "Download/properties/file",
            json!({"pattern": PATH, "maxLength": 100}),
        ),
        ("Server/properties/requires", json!({"maxItems": 8})),
        (
            "Needed/properties/from",
            json!({"pattern": r"^https://\S*$"}),
        ),
        (
            "Needed/properties/version",
            json!({"pattern": r"^[0-9]+(\.[0-9]+)*$"}),
        ),
        ("Needed/properties/name", programs.clone()),
        ("Names/anyOf/0", programs.clone()),
        ("Names/anyOf/1", json!({"minItems": 1, "maxItems": 16})),
        ("Names/anyOf/1/items", programs),
    ] {
        also(&mut all, &format!("/definitions/{at}"), more);
    }
    let ours = json!({"$ref": "#/definitions/Ours"});
    also(
        &mut all,
        "",
        json!({
            "type": "object",
            "required": ["name", "description", "extensions"],
            "properties": {
                "$schema": {"type": "string"},
                "name": {"type": "string", "pattern": NAME},
                "description": {"type": "string"},
                "homepage": {"type": "string"},
                "extensions": {"type": "object", "required": ["tools.meh"], "properties": {"tools.meh": ours}},
            },
        }),
    );
    all
}
