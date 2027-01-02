use crate::{
    Call, Drawn, Extension,
    api::{DRAWS, examples, frozen, package, within},
    has_nested_updated_ms,
    test_runner::{Part, TestRunner},
};
use compat::breaking_changes;
use jsonschema::Validator;
use meh_proto::{
    extension::{self, API, Package, TEST},
    ui::{self, html_page},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

mod compat;

const SINCE_A_SCHEMA: u64 = 16;
const PLUGIN: &str = "plugin.schema.json";
const VIEW: &str = "view.schema.json";
const MESSAGES: &str = "messages.schema.json";

fn folder() -> std::path::PathBuf {
    Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).to_path_buf()
}

fn now(name: &str) -> Value {
    let mut schema = match name {
        PLUGIN => extension::schema(),
        VIEW => ui::schema(),
        MESSAGES => html_page::schema(),
        other => panic!("{other}"),
    };
    schema.sort_all_objects();
    schema
}

#[test]
fn the_schemas_are_what_rust_reads() {
    let writes = std::env::var_os("MEH_WRITE_TYPES").is_some();
    for name in [PLUGIN, VIEW, MESSAGES] {
        let (file, text) = (folder().join(name), format!("{:#}\n", now(name)));
        if writes {
            fs::write(&file, &text).unwrap();
        }
        let is_same = fs::read_to_string(&file).unwrap_or_default() == text;
        assert!(is_same, "{file:?} is old: run mise types");
    }
}

fn checks(schema: &Value) -> Validator {
    jsonschema::draft7::new(schema).unwrap()
}

#[test]
fn messages_of_a_page_and_its_host_fit_the_schema() {
    let of = |name: &str| {
        let mut schema = now(MESSAGES);
        schema["$ref"] = json!(format!("#/definitions/{name}"));
        checks(&schema)
    };
    let (requests, events) = (of("PageRequest"), of("PageEvent"));
    let open = |target: Value| json!({"type": "open", "id": 1, "target": target});
    for (message, is_fine) in [
        (
            open(json!({"kind": "at", "at": null, "replace": true})),
            true,
        ),
        (open(json!({"kind": "thread", "thread": "a"})), true),
        (open(json!({"kind": "link", "link": "https://a.dev"})), true),
        (
            open(
                json!({"kind": "prompt", "text": "Fix it", "source": "sentry:web", "user_activation": true}),
            ),
            true,
        ),
        (open(json!({"kind": "prompt"})), false),
        (open(json!({"kind": "panel", "panel": "files"})), false),
        (open(json!({"kind": "thread"})), false),
        (
            json!({"type": "run_action", "id": 2, "name": "asks", "about": null, "confirm": "Ask?", "user_activation": true}),
            true,
        ),
        (
            json!({"type": "run_action", "id": 2, "name": "asks", "from": "another"}),
            false,
        ),
        (json!({"type": "run_action", "name": "asks"}), false),
        (
            json!({"type": "thread_details", "id": 3, "thread": "a"}),
            true,
        ),
        (json!({"type": "copy", "id": 4, "text": "hello"}), true),
        (json!({"type": "copy", "id": 4}), false),
        (json!({"type": "refresh", "id": 5}), true),
        (json!({"type": "refresh"}), false),
        (json!({"type": "set_state"}), true),
        (json!({"type": "set_state", "value": [1]}), true),
        (
            json!({"type": "key_down", "key": "w", "ctrl": true, "meta": false, "alt": false, "shift": false}),
            true,
        ),
        (json!({"type": "key_up", "key": "Escape"}), true),
        (json!({"type": "pointer_down"}), true),
        (json!({"type": "app"}), false),
        (
            json!({"jsonrpc": "2.0", "id": 1, "method": "ui/open-link"}),
            false,
        ),
    ] {
        assert_eq!(requests.is_valid(&message), is_fine, "{message}");
        let read = html_page::PageRequest::parse(&message.to_string());
        assert_eq!(read.is_ok(), is_fine, "{message}");
    }
    let style = [("--meh-text".to_owned(), "#fff".to_owned())].into();
    for message in [
        html_page::PageEvent::Render {
            at: Some(json!(1)),
            data: json!(null),
            threads: None,
        },
        html_page::PageEvent::ThemeChanged {
            theme: html_page::Theme::Dark,
            style,
        },
        html_page::PageEvent::Resolved {
            id: 1,
            result: None,
        },
        html_page::PageEvent::Rejected {
            id: 1,
            reason: "no".to_owned(),
        },
    ] {
        assert!(events.is_valid(&json!(message)), "{message:?}");
        assert!(!requests.is_valid(&json!(message)), "{message:?}");
    }
}

fn kept(example: &str) -> Package {
    let number = frozen().join(API.to_string());
    package(&number.join("examples").join(example))
}

fn manifest(ours: &Value) -> Value {
    json!({"name": "acme", "description": "Acme", "extensions": {"tools.meh": ours}})
}

fn gateway_takes(manifest: &Value) -> Result<(), String> {
    let mut package = Package::new(manifest.to_string(), "export default 1;");
    let ours = &manifest["extensions"]["tools.meh"];
    let has_widgets = ours["widgets"]
        .as_array()
        .is_some_and(|its| !its.is_empty());
    let has_thread_events = ours["thread_events"].is_array();
    let has_screens = !ours["server"]["screens"].is_null();
    if has_screens {
        package.files = kept("screens").files;
    } else if has_widgets || has_thread_events || ours["resources"].is_object() {
        package.files.insert(
            extension::SERVERS.to_owned(),
            json!({"mcpServers": {"acme": {"type": "http", "url": "https://mcp.acme.dev/mcp"}}})
                .to_string()
                .into(),
        );
    }
    Extension::own(&package)?;
    package.can_be_yours()
}

fn places(of: &Value, at: &str, all: &mut Vec<String>) {
    let inside = |its: &Value, name: &str, all: &mut Vec<String>| {
        let name = name.replace('~', "~0").replace('/', "~1");
        places(its, &format!("{at}/{name}"), all);
    };
    match of {
        Value::Object(its) => {
            if let Some(Value::Object(properties)) = its.get("properties") {
                let named = properties
                    .keys()
                    .map(|name| format!("{at}/properties/{name}"));
                all.extend(named.filter(|its| !its.contains("/allOf/")));
            }
            its.iter().for_each(|(name, its)| inside(its, name, all));
        }
        Value::Array(its) => {
            let its = its.iter().enumerate();
            its.for_each(|(at, its)| inside(its, &at.to_string(), all));
        }
        _ => {}
    }
}

fn is_all_used(schema: &Value, fine: &[Value]) {
    let mut all = Vec::new();
    places(&schema["definitions"], "/definitions", &mut all);
    let is_a_rule = |at: &str| {
        let after = at.trim_start_matches("/definitions/");
        ["/if/", "/then/", "/else/", "/not/", "/allOf/"]
            .iter()
            .any(|its| after.contains(its))
            || (after.starts_with("Command/oneOf") || after.starts_with("Ours/anyOf"))
            || (after.starts_with("View/oneOf") && after.contains("/anyOf/"))
    };
    let mut unused = Vec::new();
    for at in all.iter().filter(|at| !is_a_rule(at)) {
        let mut without = schema.clone();
        *without.pointer_mut(at).unwrap() = Value::Bool(false);
        let without = checks(&without);
        if fine.iter().all(|its| without.is_valid(its)) {
            unused.push(at);
        }
    }
    assert!(unused.is_empty(), "no example has {unused:#?}");
}

fn changed(from: &Value, at: &str, to: Value) -> Value {
    let mut all = from.clone();
    let (parent, name) = at.rsplit_once('/').unwrap();
    let parent = all.pointer_mut(parent).unwrap_or_else(|| panic!("{at}"));
    match (parent, to) {
        (Value::Object(its), Value::Null) => drop(its.remove(name)),
        (Value::Object(its), to) => drop(its.insert(name.to_owned(), to)),
        (its, to) => its[name.parse::<usize>().unwrap()] = to,
    }
    all
}

fn since_nothing(whole: &Value) -> Value {
    let mut all = whole.clone();
    all["account"]["commands"]["acme"]["since"] = Value::Null;
    manifest(&all)
}

fn whole() -> Value {
    json!({
        "api": API,
        "name": "Acme",
        "icon": "box",
        "scopes": {"read": ["src/**"], "changes": true, "threads": true, "say": true, "thread_activity": true, "html": true, "artifacts": true},
        "panel": {"name": "Checks", "icon": "box", "opens": "change"},
        "artifact": {"name": "Share", "icon": "share-2"},
        "hosts": ["share.acme.dev"],
        "page": {"name": "Errors", "icon": "bug", "of": "account"},
        "pages": {
            "traces": {"name": "Traces", "icon": "activity", "of": "account"},
            "board": {"name": "Board", "icon": "layout-grid", "of": "project"},
        },
        "settings": {"writes": true, "exports": "sentry"},
        "options": {"careful": {"name": "Be careful", "about": "Checks twice"}},
        "display": {"experimental": true},
        "widgets": ["get_issue_details"],
        "tools": [
            {
                "name": "publish",
                "description": "Publish an artifact snapshot.",
                "approval": "always",
                "target": "artifact",
                "input_schema": {"type": "object", "properties": {"artifact_id": {"type": "string"}}}
            }
        ],
        "resources": {"board": "acme://board/{repository}"},
        "thread_events": [
            {"event": "ticket.created", "arguments": {"at": "{repository}@{branch}", "urgent": true, "most": 2}},
            {"event": "ticket.closed"},
        ],
        "server": {
            "platform": "mac",
            "check": true,
            "requires": [{"program": ["acme", "acme2"], "app": "Acme", "name": "Acme 2", "version": "4.2", "from": "https://acme.dev/download"}],
        },
        "account": {
            "authorize": "https://acme.dev/oauth/authorize",
            "token": "https://acme.dev/oauth/token",
            "revoke": "https://acme.dev/oauth/revoke",
            "client": "meh",
            "scopes": ["org:read"],
            "who": {"url": "https://api.acme.dev/me", "pointer": "/id"},
            "hosts": {"api.acme.dev": "Bearer", "acme.dev": "Basic token"},
            "commands": {
                "acme": {"npm": "@acme/cli-${SYSTEM}", "since": "1.2.0", "file": "bin/acme", "git": ["api.acme.dev"], "files": {"config.json": "{}"}, "env": {"ACME_HOME": "${FILES}"}},
                "acme2": {"github": "acme/cli", "since": "1.2.0", "file": {"linux-x64": "acme"}},
                "acme3": {"version": "1.2.0", "get": {"darwin-arm64": {"url": "https://acme.dev/acme.tar.gz", "sha256": "0".repeat(64), "file": "bin/acme"}}},
            },
        },
    })
}

fn with_null(its: &Value, at: &str) -> Value {
    let mut all = its.clone();
    *all.pointer_mut(at).unwrap() = Value::Null;
    manifest(&all)
}

fn webhook_relay() -> Value {
    json!({
        "api": API, "name": "Acme Hooks", "webhook_relay": true, "hosts": ["hooks.acme.dev"],
        "account": {
            "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token", "client": "meh",
            "resource": "https://hooks.acme.dev", "hosts": {"hooks.acme.dev": "Bearer"},
        },
    })
}

#[test]
fn a_schema_and_the_gateway_take_and_refuse_the_same_manifests() {
    let schema = now(PLUGIN);
    let its = checks(&schema);
    let whole = whole();
    let named = json!({"name": "Toy", "icon": "box"});
    let mut fine = vec![
        whole.clone(),
        json!({"api": API, "panel": named}),
        json!({"api": API, "name": "Toy", "page": {}}),
        json!({"api": API, "name": "Toy", "page": {"of": "project"}, "scopes": {"read": false}}),
        json!({"api": API, "name": "Toy", "pages": {"traces": {"name": "Traces"}}}),
        json!({"api": API, "panel": {"name": "Toy"}, "scopes": {"read": true}}),
        json!({
            "api": API, "name": "Toy", "scopes": {"artifacts": true},
            "hosts": ["share.acme.dev"], "artifact": {"name": "Share"},
            "account": {
                "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token", "client": "meh",
                "resource": "https://share.acme.dev", "hosts": {"share.acme.dev": "Bearer"},
            },
        }),
        webhook_relay(),
    ];
    let same = |at: &str, to: Value| changed(&whole, at, to);
    fine.extend([
        same("/account/hosts/git.b-c.dev", json!("PRIVATE-TOKEN")),
        same(
            "/account/commands/acme/git",
            json!(["*.acme.dev", "acme.dev"]),
        ),
        same("/account/who", Value::Null),
        same("/account/commands", Value::Null),
        same("/server/requires/0/program", json!("acme")),
        same("/settings", json!({})),
        changed(
            &changed(
                &changed(&whole, "/resources", Value::Null),
                "/thread_events",
                Value::Null,
            ),
            "/server/screens",
            json!({"name": "Acme", "icon": "box"}),
        ),
    ]);
    let fine: Vec<_> = fine.iter().map(manifest).collect();
    let mut odd = Vec::new();
    for one in &fine {
        let refused = its.validate(one).err().map(|why| why.to_string());
        if let Some(why) = gateway_takes(one).err().or(refused) {
            odd.push(format!("{why}, and it's fine: {one}"));
        }
    }
    assert!(odd.is_empty(), "\n{}", odd.join("\n"));
    is_all_used(&schema, &fine);

    let long = "a".repeat(41);
    let wrong = [
        ("/api", json!(10)),
        ("/api", json!("16")),
        ("/api", json!(API + 1)),
        ("/api", Value::Null),
        ("/colour", json!("red")),
        ("/agent", json!({})),
        ("/provider", json!({})),
        ("/scopes/writes", json!(true)),
        ("/scopes/read", json!("src")),
        ("/scopes/read", json!([""])),
        ("/scopes/changes", json!("yes")),
        ("/panel/title", json!("Checks")),
        ("/panel/opens", json!("diff")),
        ("/page/of", json!("thread")),
        ("/page/opens", json!("file")),
        ("/pages/BadKey", json!({"name": "Bad"})),
        ("/pages/traces/name", json!("")),
        ("/pages/traces/name", json!("  ")),
        ("/pages/traces/of", json!("thread")),
        (
            "/pages",
            json!({
                "p1": {"name": "P1"}, "p2": {"name": "P2"}, "p3": {"name": "P3"},
                "p4": {"name": "P4"}, "p5": {"name": "P5"}, "p6": {"name": "P6"},
                "p7": {"name": "P7"}, "p8": {"name": "P8"}, "p9": {"name": "P9"},
            }),
        ),
        ("/settings/reads", json!(true)),
        ("/widgets", json!(["*"])),
        ("/widgets", json!(["bad name"])),
        ("/widgets", json!(["get_issue", "get_issue"])),
        ("/widgets", json!([""])),
        ("/thread_events", json!([{"arguments": {}}])),
        ("/thread_events", json!([{"event": "a b"}])),
        ("/thread_events", json!([{"event": ""}])),
        ("/thread_events", json!([{"event": "a", "when": "b"}])),
        ("/thread_events", json!(vec![json!({"event": "a"}); 5])),
        ("/thread_events/0/arguments", json!({"at": "{thread}"})),
        ("/thread_events/0/arguments", json!({"at": "{branch"})),
        ("/thread_events/0/arguments", json!({"at": ["a"]})),
        ("/thread_events/0/arguments", json!({"at": null})),
        ("/thread_events/0/arguments", json!({"a b": "c"})),
        ("/thread_events/0/arguments", json!({"at": "a".repeat(201)})),
        ("/server/platform", json!("linux")),
        ("/server/runs_on", json!("the_device")),
        ("/server/command", json!("node")),
        ("/server/requires/0/from", json!("http://acme.dev")),
        ("/server/requires/0/from", Value::Null),
        ("/server/requires/0/program", json!([])),
        ("/server/requires/0/program", json!("a/b")),
        ("/server/requires/0/version", json!("4.x")),
        ("/account", Value::Null),
        ("/account/token", Value::Null),
        ("/account/authorize", json!("http://acme.dev/oauth")),
        ("/account/authorize", json!("https://acme.local/oauth")),
        ("/account/authorize", json!("https://acme.dev:444/oauth")),
        ("/account/client", json!("a b")),
        ("/account/scopes", json!([""])),
        ("/account/secret", json!("s")),
        ("/account/who/url", json!("https://localhost/me")),
        ("/account/who/pointer", json!("id")),
        ("/account/hosts", json!({})),
        ("/account/hosts", json!({"acme": "Bearer"})),
        ("/account/hosts", json!({"127.0.0.1": "Bearer"})),
        ("/account/hosts/acme.dev", json!("Bearer to")),
        (
            "/account/commands/Acme",
            json!({"npm": "acme", "since": "1.0.0"}),
        ),
        ("/account/commands/acme/since", Value::Null),
        ("/account/commands/acme/since", json!("1.2")),
        ("/account/commands/acme/file", Value::Null),
        ("/account/commands/acme/npm", json!("acme")),
        ("/account/commands/acme/version", json!("1.2.0")),
        ("/account/commands/acme/npm", json!("Acme")),
        ("/account/commands/acme/git", json!(["*"])),
        ("/account/commands/acme/git", json!(["*.acme.dev"])),
        ("/account/commands/acme/files", json!({"../a": ""})),
        ("/account/commands/acme/env", json!({"MEH_KEY": "1"})),
        ("/account/commands/acme/env", json!({"A-B": "1"})),
        ("/account/commands/acme2/github", json!("acme")),
        ("/account/commands/acme2/file", Value::Null),
        (
            "/account/commands/acme2/file",
            json!({"windows-x64": "acme"}),
        ),
        ("/account/commands/acme3/get", json!({})),
        (
            "/account/commands/acme3/get/darwin-arm64/sha256",
            json!("0"),
        ),
        (
            "/account/commands/acme3/get/darwin-arm64/file",
            json!("../acme"),
        ),
    ];
    let wrong = wrong
        .into_iter()
        .map(|(at, to)| manifest(&changed(&whole, at, to)));
    let named = |name: &str| changed(&fine[1], "/name", json!(name));
    let wrong = wrong.chain([
        named(""),
        named("Acme"),
        named(&long),
        changed(&fine[1], "/name", Value::Null),
        manifest(&json!({"api": API, "panel": {}})),
        manifest(&json!({"api": API, "name": " ", "panel": {}})),
        manifest(&json!({"api": API, "name": "Toy", "page": {"of": "account"}})),
        manifest(&json!({"api": API, "name": "Toy", "pages": {"traces": {"name": "Traces", "of": "account"}}})),
        manifest(&json!({"api": API, "name": "Toy", "pages": {"traces": {}}})),
        manifest(&changed(&whole, "/resources/board", json!("acme://board"))),
        manifest(&changed(&whole, "/resources/board", json!(7))),
        manifest(&changed(&whole, "/resources/board", json!("acme://{repository}/{repository}"))),
        manifest(&changed(&whole, "/resources/Board", json!("acme://{repository}"))),
        manifest(&json!({"api": API, "name": "Toy", "panel": {}, "resources": {"board": "acme://{repository}"}})),
        manifest(&json!({"api": 18, "name": "Toy", "pages": {"traces": {"name": "Traces"}}})),
        manifest(&json!({"api": 19, "name": "Toy", "widgets": ["get_issue_details"]})),
        manifest(&json!({"api": 20, "name": "Toy", "tools": [{"name": "status", "description": "Check status", "approval": "none"}]})),
        manifest(&json!({"api": API, "name": "Toy", "tools": [{"name": "status", "description": "Check status", "approval": "none", "target": "artifact"}]})),
        manifest(&json!({"api": API, "name": "Toy", "tools": [{"name": "BadName", "description": "Check status", "approval": "none"}]})),
        manifest(&json!({"api": API, "name": "Toy", "tools": [{"name": "status", "description": " ", "approval": "none"}]})),
        manifest(&json!({"api": API, "name": "Toy", "tools": [{"name": "status", "description": "Check status", "approval": "none", "input_schema": {"type": "string"}}]})),
        changed(&fine[1], "/description", Value::Null),
        manifest(&changed(&webhook_relay(), "/webhook_relay", json!("yes"))),
        manifest(&changed(&webhook_relay(), "/api", json!(22))),
        manifest(&changed(&webhook_relay(), "/account", Value::Null)),
        manifest(&changed(&webhook_relay(), "/account/resource", Value::Null)),
        manifest(&changed(&webhook_relay(), "/hosts", json!([]))),
        manifest(&changed(
            &webhook_relay(),
            "/account/resource",
            json!("https://hooks.acme.dev/api"),
        )),
        with_null(&webhook_relay(), "/account"),
        with_null(&webhook_relay(), "/account/resource"),
        since_nothing(&whole),
        json!({"name": "acme", "description": "Acme"}),
        json!({"name": "acme", "description": "Acme", "extensions": {}}),
    ]);
    for one in wrong {
        for (who, takes_it) in [
            ("the gateway", gateway_takes(&one).is_ok()),
            ("the schema", its.is_valid(&one)),
        ] {
            if takes_it {
                odd.push(format!("{who} takes {one}"));
            }
        }
    }
    assert!(odd.is_empty(), "\n{}", odd.join("\n"));
}

#[test]
fn what_the_schema_cant_say_or_leaves_out_is_only_this() {
    let its = checks(&now(PLUGIN));
    let whole = whole();
    let panel = json!({"name": "Toy", "icon": "box"});
    let same = |at: &str, to: Value| manifest(&changed(&whole, at, to));
    let only_the_gateway_refuses = [
        same("/account/token", json!("https://acme.org/oauth/token")),
        same("/account/who/url", json!("https://acme.org/me")),
        same("/account/commands/acme/files", json!({"a": "", "a/b": ""})),
        same("/account/commands/acme/files", json!({"a": "${WHAT}"})),
        same("/account/commands/acme/files", json!({"gitconfig": ""})),
        same(
            "/account/commands/acme/env",
            json!({"GIT_CONFIG_COUNT": "1"}),
        ),
        manifest(&json!({"api": API, "name": "Its mcp.json may have tools"})),
        manifest(&changed(
            &webhook_relay(),
            "/hosts",
            json!(["other.acme.dev"]),
        )),
        manifest(
            &json!({"api": API, "name": "Its mcp.json may use it", "panel": {},
            "account": changed(&whole["account"], "/commands", Value::Null)}),
        ),
    ];
    let only_the_schema_refuses = [
        json!({"api": 11, "panel": panel}),
        json!({"api": API, "panel": {"name": "Toy", "draws": ["graph"]}}),
    ];
    for one in only_the_gateway_refuses {
        assert!(gateway_takes(&one).is_err(), "the gateway takes {one}");
        assert!(its.is_valid(&one), "the schema refuses {one}");
    }
    for one in only_the_schema_refuses.iter().map(manifest) {
        assert_eq!(gateway_takes(&one), Ok(()), "{one}");
        assert!(!its.is_valid(&one), "the schema takes {one}");
    }
}

fn examples_draw() -> (Extension, Vec<(Call, Value)>) {
    let its = frozen().join(API.to_string()).join("examples/every-part");
    let test = fs::read_to_string(its.join(TEST)).unwrap();
    let package = package(&its);
    let runner = TestRunner::of(&package, &test).unwrap();
    let big = json!({"files": {"src/cart.ts": {"too_big": true}}});
    let gone = json!({"changes": []});
    let as_is = json!({});
    let lists = json!([["open", "Lists"], ["open", "cart.ts"]]);
    let all = [
        (Part::Panel, &as_is, json!([])),
        (
            Part::Panel,
            &as_is,
            json!([["open", "Words"], ["search", "cart"]]),
        ),
        (Part::Panel, &as_is, json!([["open", "Lists"]])),
        (Part::Panel, &as_is, json!([["open", "What it knows"]])),
        (Part::Panel, &as_is, json!([["open", "src/cart.ts"]])),
        (Part::Panel, &as_is, json!([["open", "HTML"]])),
        (Part::Panel, &as_is, lists.clone()),
        (Part::Panel, &big, lists),
        (Part::Panel, &gone, json!([])),
        (Part::Page, &as_is, json!([])),
    ];
    let drew = all
        .iter()
        .map(|(part, but, steps)| {
            let call = match part {
                Part::Page => Call::Page {
                    page: None,
                    at: Value::Null,
                    reload: false,
                },
                Part::Panel => Call::Panel { at: Value::Null },
                Part::Artifact => Call::Artifact { at: Value::Null },
                Part::Settings => Call::Settings { at: None },
            };
            (call, runner.sample(*part, None, but, steps).unwrap().data)
        })
        .collect();
    (Extension::own(&package).unwrap(), drew)
}

fn signed_artifact_views() -> Vec<Value> {
    let its = frozen()
        .join(API.to_string())
        .join("examples/signed-artifact");
    let all = fs::read_to_string(its.join(DRAWS)).unwrap();
    let all: Vec<Value> = serde_json::from_str(&all).unwrap();
    all.into_iter().map(|its| its["gives"].clone()).collect()
}

#[test]
fn a_schema_and_the_gateway_take_and_refuse_the_same_views() {
    let schema = now(VIEW);
    let its = checks(&schema);
    let (it, drew) = examples_draw();
    let gateway_takes_in = |call: &Call, view: &Value| {
        if has_nested_updated_ms(view) {
            return Err(
                "ui.updated only works on the top-level view, not inside a column".to_owned(),
            );
        }
        let drawn: Drawn = serde_json::from_value(view.clone()).map_err(|why| why.to_string())?;
        it.may_be_drawn(call, &drawn)
    };
    let gateway_takes = |view: &Value| gateway_takes_in(&Call::Panel { at: Value::Null }, view);
    let mut odd = Vec::new();
    for (call, one) in &drew {
        let refused = its.validate(one).err().map(|why| why.to_string());
        if let Some(why) = gateway_takes_in(call, one).err().or(refused) {
            odd.push(format!("{why}, and it's fine: {one}"));
        }
    }
    assert!(odd.is_empty(), "\n{}", odd.join("\n"));
    let drew_values: Vec<_> = drew
        .into_iter()
        .map(|(_, one)| one)
        .chain(signed_artifact_views())
        .collect();
    for one in &drew_values {
        assert_eq!(its.validate(one).err().map(|why| why.to_string()), None);
    }
    is_all_used(&schema, &drew_values);

    let button = json!({"label": "Go", "action": {"does": "goes"}});
    let row = |its: Value| json!({"view": "rows", "rows": [its]});
    let table = |head: Value, rows: Value| json!({"view": "table", "head": head, "rows": rows});
    let around = |its: Value| {
        let mut all = json!({"view": "text", "text": "Fine"});
        all.as_object_mut()
            .unwrap()
            .extend(its.as_object().unwrap().clone());
        all
    };
    let pick =
        json!({"view": "pick", "label": "Days", "choices": [{"label": "A week", "value": 7}]});
    let wrong = [
        json!({}),
        json!("text"),
        json!({"view": "text"}),
        json!({"view": "text", "text": 3}),
        json!({"view": "column", "children": [{"view": "heading"}]}),
        json!({"view": "facts", "rows": [["Branch", "main", "1"]]}),
        json!({"view": "facts", "rows": {"Branch": "main"}}),
        row(json!({"title": "a", "counts": [1]})),
        row(json!({"title": "a", "counts": [1, -1]})),
        row(json!({"title": "a", "indent": -1})),
        row(json!({"title": "a", "trend": [{"value": 1}]})),
        row(json!({"title": "a", "open": {"at": 1}, "thread": "t_1"})),
        row(json!({"title": "a", "destination": {"page": "board"}, "open": {"at": 1}})),
        row(json!({"title": "a", "destination": {"page": "board"}, "thread": "t_1"})),
        row(json!({"title": "a", "destination": {"page": ""}})),
        row(json!({"title": "a", "timing": {"start_ms": -1, "duration_ms": 10}})),
        row(json!({"title": "a", "timing": {"start_ms": 0, "duration_ms": -1}})),
        json!({"view": "rows", "rows": [{"title": "a", "timing": {"start_ms": 0, "duration_ms": 10}}]}),
        json!({"view": "rows", "total_ms": 0, "rows": [{"title": "a"}]}),
        json!({"view": "rows", "total_ms": -5, "rows": [{"title": "a"}]}),
        around(json!({"updated_ms": -1})),
        json!({"view": "column", "children": [around(json!({"updated_ms": 1000}))]}),
        row(json!({"title": "a", "buttons": [changed(&button, "/ask", json!({"label": "Name"}))]})),
        json!({"view": "buttons", "buttons": [{"label": "Go"}]}),
        json!({"view": "buttons", "buttons": [{"action": {"does": "goes"}}]}),
        json!({"view": "buttons", "buttons": [changed(&button, "/ask", json!({}))]}),
        json!({"view": "buttons", "buttons": [{"label": "Go", "prompt": {"text": ""}}]}),
        json!({"view": "buttons", "buttons": [{"label": "Go", "prompt": {"text": "   "}}]}),
        json!({"view": "buttons", "buttons": [{"label": "Go", "prompt": {"text": "Hi", "source": "   "}}]}),
        json!({"view": "buttons", "buttons": [{"label": "Go", "prompt": {"text": "Hi", "source": "a\nb"}}]}),
        json!({"view": "buttons", "buttons": [{"label": "Go", "prompt": {"text": "Hi", "source": "a\u{0000}b"}}]}),
        json!({"view": "buttons", "buttons": [{"label": "Go", "prompt": {"text": "Hi", "source": "a\u{0080}b"}}]}),
        json!({"view": "stats", "stats": []}),
        json!({"view": "stats", "stats": [{"label": " ", "value": "1"}]}),
        json!({"view": "stats", "stats": [{"label": "a", "value": "1"}, {"label": "b", "value": "2"}, {"label": "c", "value": "3"}, {"label": "d", "value": "4"}, {"label": "e", "value": "5"}, {"label": "f", "value": "6"}, {"label": "g", "value": "7"}]}),
        json!({"view": "chart", "labels": ["a"], "series": [{"label": "s", "values": [1]}]}),
        json!({"view": "chart", "labels": ["a", "b"], "series": []}),
        json!({"view": "chart", "labels": ["a", "b"], "series": [{"label": "s", "values": [-1, 2]}]}),
        table(json!(["Page"]), json!([["/"]])),
        table(json!(["1", "2", "3", "4", "5", "6"]), json!([])),
        table(json!(["Page", "Time"]), json!([["/"]])),
        table(json!(["Page", "Time"]), json!([["/", "1", "2"]])),
        table(
            json!(["Page", "Time", "Size"]),
            json!([["/", "1", "2"], ["/", "1"]]),
        ),
        table(json!(["Page", "Time"]), json!([["/", 1.2]])),
        json!({"view": "graph", "boxes": [{"thread": "t_1"}]}),
        json!({"view": "graph", "boxes": [{"thread": "0000000001000000000000000I"}]}),
        json!({"view": "graph", "boxes": [{"thread": "0000000001000000000000000a"}]}),
        json!({"view": "meter", "label": "Covered", "percent": "81"}),
        json!({"view": "shares", "shares": [{"label": "Commands", "value": 3}]}),
        json!({"view": "code", "path": "a.ts", "text": "", "line": -1}),
        json!({"view": "nothing", "text": "It has no title"}),
        json!({"view": "html", "text": "It has no data"}),
        json!({"view": "html", "data": 1, "text": "a".repeat(20_001)}),
        json!({"view": "html", "data": 1, "text": "a", "threads": [{"below": "a"}]}),
        json!({"view": "html", "data": 1, "text": "a", "threads": ["a"]}),
        json!({"view": "column", "children": [{"view": "html", "data": 1, "text": "a"}]}),
        changed(&pick, "/choices", Value::Null),
        changed(&pick, "/choices/0/value", Value::Null),
        changed(&pick, "/create", json!({"label": "New one"})),
        around(json!({"trail": [{"open": null}]})),
        around(json!({"search": {"typed": "a"}})),
        around(json!({"search": {"label": "Find", "open": "a"}})),
    ];
    let only_the_schema_refuses = [
        row(json!({"title": "a", "colour": "red"})),
        row(json!({"title": "a", "buttons": [changed(&button, "/colour", json!("red"))]})),
        json!({"view": "buttons", "buttons": [changed(&button, "/action", json!(3))]}),
        json!({"view": "buttons", "buttons": [changed(&button, "/action", json!({}))]}),
        json!({"view": "buttons", "buttons": [changed(&button, "/action/more", json!(1))]}),
        json!({"view": "graph", "boxes": [{}]}),
        json!({"view": "graph", "boxes": [{"id": "a", "detail": "It has no title"}]}),
        changed(&pick, "/choices/0/colour", json!("red")),
        json!({"view": "column", "children": [around(json!({"up": null}))]}),
        json!({"view": "column", "children": [around(json!({"search": {"label": "Find"}}))]}),
    ];
    for one in only_the_schema_refuses {
        assert_eq!(gateway_takes(&one), Ok(()), "{one}");
        assert!(!its.is_valid(&one), "the schema takes {one}");
    }
    let nobody_refuses = json!({"view": "text", "text": "a", "colour": "red"});
    assert!(its.is_valid(&nobody_refuses) && gateway_takes(&nobody_refuses).is_ok());
    for one in wrong {
        for (who, takes_it) in [
            ("the gateway", gateway_takes(&one).is_ok()),
            ("the schema", its.is_valid(&one)),
        ] {
            if takes_it {
                odd.push(format!("{who} takes {one}"));
            }
        }
    }
    assert!(odd.is_empty(), "\n{}", odd.join("\n"));
}

#[test]
fn nothing_that_an_older_schema_has_is_gone_or_needed_or_limited_now() {
    const ONLY_MEHS: [&str; 4] = ["/options", "/display", "/settings/exports", "/panel/draws"];
    for number in within(&frozen()) {
        for message in ["PageRequest", "PageEvent"] {
            let path = number.join(MESSAGES);
            if number.ends_with("16") {
                continue;
            }
            let then = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
            let [then, now] = [then, now(MESSAGES)].map(|mut its: Value| {
                its["$ref"] = json!(format!("#/definitions/{message}"));
                its
            });
            let lost = breaking_changes(&then, &now);
            assert!(
                lost.is_empty(),
                "{number:?}/{message}: {lost:#?}, and an interface only grows"
            );
        }
        for name in [PLUGIN, VIEW] {
            let then = fs::read_to_string(number.join(name)).unwrap();
            let lost = breaking_changes(&serde_json::from_str(&then).unwrap(), &now(name));
            assert!(
                lost.is_empty(),
                "{number:?}/{name}: {lost:#?}, and an interface only grows"
            );
        }
        let its = checks(&now(PLUGIN));
        for example in examples(&number) {
            let manifest: Value = serde_json::from_str(&package(&example).manifest).unwrap();
            if manifest["extensions"]["tools.meh"]["api"].as_u64() < Some(SINCE_A_SCHEMA) {
                continue;
            }
            let ours = ONLY_MEHS.map(|at| format!("/extensions/tools.meh{at}"));
            let is_there = |at: &&String| manifest.pointer(at).is_some();
            let without = |all, at: &String| changed(&all, at, Value::Null);
            let manifest = ours.iter().filter(is_there).fold(manifest.clone(), without);
            let why = its.validate(&manifest).err().map(|why| why.to_string());
            assert_eq!(why, None, "{example:?}");
        }
    }
}

#[test]
fn a_mistake_in_a_manifest_says_its_place() {
    let whole = whole();
    let said = |at: &str, to: Value| {
        let why = gateway_takes(&manifest(&changed(&whole, at, to))).unwrap_err();
        why.replace("plugin.json can't be read: ", "")
    };
    for (at, to, why) in [
        (
            "/panel/title",
            json!("Checks"),
            "panel.title: unknown field `title`, expected one of",
        ),
        (
            "/scopes/changes",
            json!("yes"),
            "scopes.changes: invalid type: string \"yes\"",
        ),
        (
            "/server/requires/0/from",
            Value::Null,
            "server.requires[0]: missing field `from`",
        ),
        (
            "/account/token",
            Value::Null,
            "account: missing field `token`",
        ),
        (
            "/account/who/url",
            json!(3),
            "account: who.url: invalid type",
        ),
        (
            "/account/commands/acme/since",
            Value::Null,
            "account: commands: acme: each needs npm",
        ),
        (
            "/colour",
            json!("red"),
            "plugin.json: this meh doesn't know colour",
        ),
    ] {
        let said = said(at, to);
        assert!(said.starts_with(why), "{at}: {said}");
    }
    let its = Package::new("{\n  \"name\": \"acme\",\n}", "");
    let why = Extension::own(&its).err().unwrap();
    assert!(why.contains("line 3 column 1"), "{why}");
}

fn for_a_page_of_parts(mut schema: Value) -> Value {
    let definitions = schema["definitions"].as_object_mut().unwrap();
    let button = &mut definitions["Button"];
    let only_in_artifacts = button["properties"].as_object_mut().unwrap();
    assert!(only_in_artifacts.remove("sign_in").is_some());
    let does = button["oneOf"].as_array_mut().unwrap();
    does.retain(|its| its["required"][0] != "sign_in");
    let its_own = ["Html", "ThreadRef"].map(|name| definitions.remove(name));
    assert!(its_own.iter().all(Option::is_some));
    let kinds = definitions["View"]["oneOf"].as_array_mut().unwrap();
    kinds.retain(|its| its["properties"]["view"]["const"] != "html");
    schema
}

#[test]
fn one_set_has_every_part_usual_long_empty_and_failed() {
    let set = fs::read_to_string(folder().join("parts.json")).unwrap();
    let set: Vec<Value> = serde_json::from_str(&set).unwrap();
    let names: BTreeSet<_> = set.iter().map(|page| page["page"].as_str()).collect();
    assert_eq!(names.len(), set.len(), "two pages have one name");
    let schema = for_a_page_of_parts(now(VIEW));
    let checks = checks(&schema);
    let (mut drawn, mut there) = (vec![], BTreeSet::new());
    for its in set.iter().flat_map(|page| page["has"].as_array().unwrap()) {
        let mut all = its["view"].clone();
        let mut part = all["view"].as_str().unwrap().to_owned();
        if let Some(around) = its["around"].as_object() {
            all.as_object_mut().unwrap().extend(around.clone());
            part = "around".to_owned();
        }
        there.insert((part, its["state"].as_str().unwrap()));
        let wrong: Vec<_> = checks.iter_errors(&all).map(|it| it.to_string()).collect();
        assert!(wrong.is_empty(), "{its}: {wrong:#?}");
        drawn.push(all);
    }
    is_all_used(&schema, &drawn);
    let parts = schema["definitions"]["View"]["oneOf"].as_array().unwrap();
    let parts = parts.iter().map(|its| &its["properties"]["view"]["const"]);
    let parts = parts.map(|its| its.as_str().unwrap()).chain(["around"]);
    const CANT_FAIL: [&str; 10] = [
        "column", "heading", "text", "quiet", "markdown", "facts", "buttons", "table", "nothing",
        "around",
    ];
    for part in parts {
        let states = ["usual", "long", "empty", "failed"];
        let states = states
            .iter()
            .filter(|state| **state != "failed" || !CANT_FAIL.contains(&part));
        for state in states {
            let is_there = there.contains(&(part.to_owned(), *state));
            assert!(
                is_there,
                "parts.json has no {part} that is {state}. Once it has, also run \
                 mise android shot parts both and mise ios uitest PageTests"
            );
        }
    }
}
