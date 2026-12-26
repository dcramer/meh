use super::file_arguments::TAKES_META_KEY;
use serde_json::{Map, Value, json};

const RESULT: &str = "#/properties/result";
const HOLD_VALUES: [&str; 4] = ["const", "enum", "default", "examples"];
const HOLD_NAMES: [&str; 6] = [
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
    "dependencies",
];

pub fn tool(tool: &Value) -> Value {
    let mut tool = tool.clone();
    if is_wrapped(&tool)
        && let Some(schema) = tool.get_mut("outputSchema")
    {
        *schema = wrapped(schema.take());
    }
    if let Some(meta) = tool.get_mut("_meta").and_then(Value::as_object_mut)
        && meta.remove(TAKES_META_KEY).is_some()
        && meta.is_empty()
        && let Some(all) = tool.as_object_mut()
    {
        all.remove("_meta");
    }
    tool
}

pub fn result(mut result: Value, tool: &Value) -> Value {
    if let Some(found) = result.get_mut("structuredContent")
        && (is_wrapped(tool) || !found.is_object())
    {
        *found = json!({"result": found.take()});
    }
    result
}

fn is_wrapped(tool: &Value) -> bool {
    let schema = &tool["outputSchema"];
    !schema.is_null() && schema["type"] != "object"
}

fn wrapped(schema: Value) -> Value {
    let dialect = schema.get("$schema").filter(|it| it.is_string()).cloned();
    let mut whole = json!({
        "type": "object",
        "properties": {"result": moved(schema)},
        "required": ["result"],
    });
    if let Some(dialect) = dialect {
        whole["$schema"] = dialect;
    }
    whole
}

fn moved(schema: Value) -> Value {
    match schema {
        Value::Array(all) => all.into_iter().map(moved).collect(),
        Value::Object(all) if !has_its_own_address(&all) => {
            let moved = all.into_iter().map(|(key, value)| {
                let value = match (key.as_str(), value) {
                    ("$ref" | "$dynamicRef", Value::String(to)) => match to.strip_prefix('#') {
                        Some(path) if path.is_empty() || path.starts_with('/') => {
                            json!(format!("{RESULT}{path}"))
                        }
                        _ => Value::String(to),
                    },
                    (key, value) if HOLD_VALUES.contains(&key) => value,
                    (key, Value::Object(named)) if HOLD_NAMES.contains(&key) => {
                        let named = named.into_iter();
                        named.map(|(name, schema)| (name, moved(schema))).collect()
                    }
                    (_, value) => moved(value),
                };
                (key, value)
            });
            moved.collect()
        }
        other => other,
    }
}

fn has_its_own_address(schema: &Map<String, Value>) -> bool {
    let id = schema.get("$id").and_then(Value::as_str);
    id.is_some_and(|id| !id.starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema_of(its: Value) -> Value {
        tool(&json!({"name": "a", "outputSchema": its}))["outputSchema"].take()
    }

    #[test]
    fn a_schema_that_isnt_an_object_becomes_one() {
        let list = json!({"type": "array", "items": {"type": "integer"}});
        let whole = |its: Value| {
            json!({
                "type": "object", "properties": {"result": its}, "required": ["result"],
            })
        };
        assert_eq!(schema_of(list.clone()), whole(list));
        let either = json!({"anyOf": [{"type": "object"}, {"type": "null"}]});
        assert_eq!(schema_of(either.clone()), whole(either));
        let object = json!({"type": "object", "properties": {"a": {"$ref": "#/$defs/b"}}});
        assert_eq!(schema_of(object.clone()), object);
        let without = json!({"name": "a"});
        assert_eq!(tool(&without), without);
    }

    #[test]
    fn what_only_meh_needs_to_know_about_a_tool_stays_out_of_it() {
        let takes = json!({"files": ["app"]});
        let marked = json!({"name": "a", "_meta": {TAKES_META_KEY: takes}});
        assert_eq!(tool(&marked), json!({"name": "a"}));
        let also = json!({"name": "a", "_meta": {TAKES_META_KEY: takes, "ui": {}}});
        assert_eq!(tool(&also), json!({"name": "a", "_meta": {"ui": {}}}));
    }

    #[test]
    fn what_a_schema_points_to_in_itself_is_still_there() {
        let tree = json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "array",
            "items": {"anyOf": [{"$ref": "#"}, {"$ref": "#/$defs/$ref"}, {"$ref": "#name"}]},
            "default": [{"$ref": "#/$defs/$ref"}],
            "$defs": {
                "$ref": {"$ref": "other.json#/a"},
                "default": {"$dynamicRef": "#/$defs/$ref"},
                "elsewhere": {"$id": "https://example.com/a", "items": {"$ref": "#/$defs/b"}},
            },
        });
        let whole = schema_of(tree.clone());
        assert_eq!(whole["$schema"], tree["$schema"]);
        let its = &whole["properties"]["result"];
        let places = its["items"]["anyOf"].as_array().unwrap().iter();
        let places: Vec<_> = places.map(|one| &one["$ref"]).collect();
        let expected = [
            "#/properties/result",
            "#/properties/result/$defs/$ref",
            "#name",
        ];
        assert_eq!(places, expected);
        assert_eq!(its["default"], tree["default"], "that's a value");
        let named = &its["$defs"];
        assert_eq!(named["$ref"], tree["$defs"]["$ref"]);
        assert_eq!(named["default"]["$dynamicRef"], expected[1]);
        assert_eq!(named["elsewhere"], tree["$defs"]["elsewhere"]);
    }

    #[test]
    fn a_result_fits_what_its_tool_said() {
        let content = |its: Value| json!({"content": [], "structuredContent": its});
        let plain = json!({"name": "a"});
        for its in [json!([1, 2]), json!("a"), json!(7), Value::Null] {
            let expected = content(json!({"result": its}));
            assert_eq!(result(content(its), &plain), expected);
        }
        let object = json!({"a": 1});
        assert_eq!(result(content(object.clone()), &plain), content(object));
        let either = json!({"name": "a", "outputSchema": {"anyOf": []}});
        assert_eq!(
            result(content(json!({"a": 1})), &either),
            content(json!({"result": {"a": 1}}))
        );
        let without = json!({"content": []});
        assert_eq!(result(without.clone(), &either), without);
    }
}
