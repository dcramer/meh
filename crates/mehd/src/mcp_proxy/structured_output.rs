use super::tool_arguments::TAKES_META_KEY;
use serde_json::{Map, Value, json};

const RESULT_REF_PREFIX: &str = "#/properties/result";
const LITERAL_VALUE_KEYWORDS: [&str; 4] = ["const", "enum", "default", "examples"];
const SCHEMA_MAP_KEYWORDS: [&str; 6] = [
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
    "dependencies",
];

pub fn normalize_tool(tool: &Value) -> Value {
    let mut tool = tool.clone();
    if needs_object_wrapper(&tool)
        && let Some(schema) = tool.get_mut("outputSchema")
    {
        *schema = wrap_schema_as_object(schema.take());
    }
    if let Some(meta) = tool.get_mut("_meta").and_then(Value::as_object_mut)
        && meta.remove(TAKES_META_KEY).is_some()
        && meta.is_empty()
        && let Some(object) = tool.as_object_mut()
    {
        object.remove("_meta");
    }
    tool
}

pub fn normalize_result(mut result: Value, tool: &Value) -> Value {
    if let Some(content) = result.get_mut("structuredContent")
        && (needs_object_wrapper(tool) || !content.is_object())
    {
        *content = json!({"result": content.take()});
    }
    result
}

fn needs_object_wrapper(tool: &Value) -> bool {
    let schema = &tool["outputSchema"];
    !schema.is_null() && schema["type"] != "object"
}

fn wrap_schema_as_object(schema: Value) -> Value {
    let dialect = schema.get("$schema").filter(|it| it.is_string()).cloned();
    let mut wrapped = json!({
        "type": "object",
        "properties": {"result": rebase_schema_refs(schema)},
        "required": ["result"],
    });
    if let Some(dialect) = dialect {
        wrapped["$schema"] = dialect;
    }
    wrapped
}

fn rebase_schema_refs(schema: Value) -> Value {
    match schema {
        Value::Array(items) => items.into_iter().map(rebase_schema_refs).collect(),
        Value::Object(map) if !has_base_id(&map) => {
            let rewritten = map.into_iter().map(|(key, value)| {
                let value = match (key.as_str(), value) {
                    ("$ref" | "$dynamicRef", Value::String(target)) => {
                        match target.strip_prefix('#') {
                            Some(path) if path.is_empty() || path.starts_with('/') => {
                                json!(format!("{RESULT_REF_PREFIX}{path}"))
                            }
                            _ => Value::String(target),
                        }
                    }
                    (key, value) if LITERAL_VALUE_KEYWORDS.contains(&key) => value,
                    (key, Value::Object(entries)) if SCHEMA_MAP_KEYWORDS.contains(&key) => {
                        let entries = entries.into_iter();
                        entries
                            .map(|(name, schema)| (name, rebase_schema_refs(schema)))
                            .collect()
                    }
                    (_, value) => rebase_schema_refs(value),
                };
                (key, value)
            });
            rewritten.collect()
        }
        other => other,
    }
}

fn has_base_id(schema: &Map<String, Value>) -> bool {
    let id = schema.get("$id").and_then(Value::as_str);
    id.is_some_and(|id| !id.starts_with('#'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema_of(schema: Value) -> Value {
        normalize_tool(&json!({"name": "a", "outputSchema": schema}))["outputSchema"].take()
    }

    #[test]
    fn a_schema_that_isnt_an_object_becomes_one() {
        let list = json!({"type": "array", "items": {"type": "integer"}});
        let wrapped = |inner: Value| {
            json!({
                "type": "object", "properties": {"result": inner}, "required": ["result"],
            })
        };
        assert_eq!(schema_of(list.clone()), wrapped(list));
        let either = json!({"anyOf": [{"type": "object"}, {"type": "null"}]});
        assert_eq!(schema_of(either.clone()), wrapped(either));
        let object = json!({"type": "object", "properties": {"a": {"$ref": "#/$defs/b"}}});
        assert_eq!(schema_of(object.clone()), object);
        let without = json!({"name": "a"});
        assert_eq!(normalize_tool(&without), without);
    }

    #[test]
    fn what_only_meh_needs_to_know_about_a_tool_stays_out_of_it() {
        let takes = json!({"files": ["app"]});
        let marked = json!({"name": "a", "_meta": {TAKES_META_KEY: takes}});
        assert_eq!(normalize_tool(&marked), json!({"name": "a"}));
        let also = json!({"name": "a", "_meta": {TAKES_META_KEY: takes, "ui": {}}});
        assert_eq!(
            normalize_tool(&also),
            json!({"name": "a", "_meta": {"ui": {}}})
        );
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
        let wrapped = schema_of(tree.clone());
        assert_eq!(wrapped["$schema"], tree["$schema"]);
        let inner = &wrapped["properties"]["result"];
        let refs = inner["items"]["anyOf"].as_array().unwrap().iter();
        let refs: Vec<_> = refs.map(|one| &one["$ref"]).collect();
        let expected = [
            "#/properties/result",
            "#/properties/result/$defs/$ref",
            "#name",
        ];
        assert_eq!(refs, expected);
        assert_eq!(inner["default"], tree["default"], "that's a value");
        let defs = &inner["$defs"];
        assert_eq!(defs["$ref"], tree["$defs"]["$ref"]);
        assert_eq!(defs["default"]["$dynamicRef"], expected[1]);
        assert_eq!(defs["elsewhere"], tree["$defs"]["elsewhere"]);
    }

    #[test]
    fn a_result_fits_what_its_tool_said() {
        let content = |value: Value| json!({"content": [], "structuredContent": value});
        let plain = json!({"name": "a"});
        for value in [json!([1, 2]), json!("a"), json!(7), Value::Null] {
            let expected = content(json!({"result": value}));
            assert_eq!(normalize_result(content(value), &plain), expected);
        }
        let object = json!({"a": 1});
        assert_eq!(
            normalize_result(content(object.clone()), &plain),
            content(object)
        );
        let either = json!({"name": "a", "outputSchema": {"anyOf": []}});
        assert_eq!(
            normalize_result(content(json!({"a": 1})), &either),
            content(json!({"result": {"a": 1}}))
        );
        let without = json!({"content": []});
        assert_eq!(normalize_result(without.clone(), &either), without);
    }
}
