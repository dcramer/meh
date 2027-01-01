use super::{
    Around, Html, PageDestination, PromptTarget, View,
    html_page::{MAX_PROMPT_CHARS, MAX_SOURCE_LEN},
};
use crate::schema::{also, written};
use serde_json::{Value, json};

const THREAD: &str = "^[0-7][0-9A-HJKMNP-TV-Z]{25}$";
const PAGE_ID: &str = "^[a-z0-9-]{1,40}$";

pub fn schema() -> Value {
    let mut all = written::<View>("What an extension draws", |generator| {
        let _ = generator.subschema_for::<PromptTarget>();
        let _ = generator.subschema_for::<PageDestination>();
        generator.subschema_for::<Around>()
    });
    let is_there =
        |field: &str, its: Value| json!({"required": [field], "properties": {field: its}});
    let both = json!({"allOf": [is_there("thread", json!({"type": "string"})),
        is_there("open", json!({"not": {"type": "null"}}))]});
    let destination_exclusive = json!({"allOf": [{
        "if": is_there("destination", json!({"type": "object"})),
        "then": {"properties": {"open": {"type": "null"}, "thread": {"type": "null"}}},
    }]});
    let no_ask = json!({"properties": {"ask": {"type": "null"}}});
    let button = json!({"$ref": "#/definitions/Button"});
    let action = json!({"type": "object", "additionalProperties": false, "required": ["does"],
        "properties": {"does": {"type": "string"}, "about": true}});
    let prompt = json!({"$ref": "#/definitions/PromptTarget"});
    let destination = json!({"$ref": "#/definitions/PageDestination"});
    let non_blank = json!({"minLength": 1, "pattern": "\\S"});
    for (at, more) in [
        ("Row", json!({"not": both})),
        ("Row", destination_exclusive),
        (
            "Row/properties/buttons",
            json!({"items": {"allOf": [button, no_ask]}}),
        ),
        (
            "Button/properties",
            json!({"action": action, "link": {"type": "string"}, "copy": {"type": "string"}, "prompt": prompt, "destination": destination, "sign_in": {"const": true}}),
        ),
        (
            "Button",
            json!({"oneOf": [
                {"required": ["action"]},
                {"required": ["link"]},
                {"required": ["copy"]},
                {"required": ["prompt"]},
                {"required": ["destination"]},
                {"required": ["sign_in"]},
            ]}),
        ),
        (
            "PageDestination/properties/page",
            json!({"pattern": PAGE_ID}),
        ),
        ("RowTiming/properties/start_ms", json!({"minimum": 0.0})),
        ("RowTiming/properties/duration_ms", json!({"minimum": 0.0})),
        (
            "PromptTarget/properties/text",
            json!({"minLength": 1, "maxLength": MAX_PROMPT_CHARS, "pattern": "\\S"}),
        ),
        (
            "PromptTarget/properties/source",
            json!({
                "minLength": 1,
                "maxLength": MAX_SOURCE_LEN,
                "pattern": "^[^\u{0000}-\u{001f}\u{007f}-\u{009f}]*[^\\s\u{0000}-\u{001f}\u{007f}-\u{009f}][^\u{0000}-\u{001f}\u{007f}-\u{009f}]*$"
            }),
        ),
        ("Stat/properties/label", non_blank.clone()),
        ("Stat/properties/value", non_blank),
        (
            "ChartSeries/properties/values/items",
            json!({"minimum": 0.0}),
        ),
        ("GraphBox/properties/thread", json!({"pattern": THREAD})),
        (
            "GraphBox",
            json!({"anyOf": [is_there("thread", json!({"type": "string"})), {"required": ["title"]}]}),
        ),
        (
            "Html/properties/text",
            json!({"maxLength": Html::MAX_TEXT_CHARS}),
        ),
        (
            "Search/properties/open",
            json!({"type": ["object", "null"]}),
        ),
    ] {
        also(&mut all, &format!("/definitions/{at}"), more);
    }
    let definitions = all["definitions"].as_object_mut();
    for (name, its) in definitions.into_iter().flatten() {
        if its["type"] == "object" && !["Around", "Html"].contains(&&**name) {
            also(its, "", json!({"additionalProperties": false}));
        }
    }
    let kinds = all
        .pointer_mut("/definitions/View/oneOf")
        .and_then(Value::as_array_mut);
    for its in kinds.into_iter().flatten() {
        if its["properties"]["view"]["const"] == "column" {
            let nothing_around = json!({"properties": {"up": false, "trail": false, "search": false, "updated_ms": false, "data": false}});
            let child = json!({"allOf": [{"$ref": "#/definitions/View"}, nothing_around]});
            also(its, "/properties/children", json!({"items": child}));
        }
        if its["properties"]["view"]["const"] == "rows" {
            also(
                its,
                "/properties/total_ms",
                json!({"exclusiveMinimum": 0.0}),
            );
            also(
                its,
                "",
                json!({"allOf": [{
                    "if": {
                        "required": ["rows"],
                        "properties": {
                            "rows": {
                                "contains": {
                                    "required": ["timing"],
                                    "properties": {"timing": {"type": "object"}},
                                }
                            }
                        }
                    },
                    "then": {"required": ["total_ms"], "properties": {"total_ms": {"type": "number"}}},
                }]}),
            );
        }
        if its["properties"]["view"]["const"] == "table" {
            let wide = |many: u32| {
                let all = json!({"minItems": many, "maxItems": many});
                json!({"properties": {"head": all, "rows": {"items": all}}})
            };
            let widths = [2, 3, 4, 5].map(wide);
            also(its, "", json!({"anyOf": widths}));
        }
        if its["properties"]["view"]["const"] == "stats" {
            also(
                its,
                "/properties/stats",
                json!({"minItems": 1, "maxItems": 6}),
            );
        }
        if its["properties"]["view"]["const"] == "chart" {
            also(
                its,
                "/properties/labels",
                json!({"minItems": 2, "maxItems": 120}),
            );
            also(
                its,
                "/properties/series",
                json!({"minItems": 1, "maxItems": 4}),
            );
            also(its, "/properties/markers", json!({"maxItems": 12}));
        }
    }
    let parts = ["View", "Around"].map(|its| json!({"$ref": format!("#/definitions/{its}")}));
    also(&mut all, "", json!({"allOf": parts}));
    all
}
