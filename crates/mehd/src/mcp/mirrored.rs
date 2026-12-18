use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

const MARK: &str = "x-mcp-header";
const LARGEST_INTEGER: u64 = (1 << 53) - 1;

#[derive(Debug, PartialEq)]
struct Mirrored {
    at: Vec<String>,
    header: HeaderName,
}

pub fn check(tool: &Value) -> Result<(), String> {
    all(tool).map(drop)
}

pub fn headers(tool: &Value, arguments: &Value) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    for Mirrored { at, header } in all(tool)? {
        let found = at.iter().try_fold(arguments, |value, key| value.get(key));
        let value = match found {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Bool(yes)) => yes.to_string(),
            Some(Value::Number(number)) => whole(number)
                .ok_or_else(|| format!("{} has to be a whole number, under 2^53", at.join(".")))?,
            _ => continue,
        };
        headers.insert(header, encoded(&value));
    }
    Ok(headers)
}

fn whole(number: &serde_json::Number) -> Option<String> {
    if let Some(number) = number.as_i64() {
        return (number.unsigned_abs() <= LARGEST_INTEGER).then(|| number.to_string());
    }
    let number = number.as_f64()?;
    (number.fract() == 0.0 && number.abs() <= LARGEST_INTEGER as f64)
        .then(|| format!("{number:.0}"))
}

pub fn encoded(value: &str) -> HeaderValue {
    let is_plain = value
        .bytes()
        .all(|byte| byte == b'\t' || (b' '..=b'~').contains(&byte))
        && value.trim_matches([' ', '\t']) == value
        && !(value.starts_with("=?base64?") && value.ends_with("?="));
    let text = if is_plain {
        value.to_owned()
    } else {
        format!("=?base64?{}?=", STANDARD.encode(value))
    };
    HeaderValue::try_from(text).expect("only visible ASCII is left")
}

fn all(tool: &Value) -> Result<Vec<Mirrored>, String> {
    let mut found = vec![];
    look(&tool["inputSchema"], Some(&[]), &mut found)?;
    Ok(found)
}

fn look(schema: &Value, at: Option<&[String]>, found: &mut Vec<Mirrored>) -> Result<(), String> {
    if let Value::Array(several) = schema {
        return several.iter().try_for_each(|one| look(one, None, found));
    }
    let Value::Object(parts) = schema else {
        return Ok(());
    };
    if let Some(name) = parts.get(MARK) {
        found.push(read(name, &schema["type"], at, found)?);
    }
    for (key, part) in parts {
        match (key.as_str(), part) {
            (MARK | "default" | "examples" | "enum" | "const", _) => {}
            ("properties", Value::Object(properties)) => {
                for (name, property) in properties {
                    let at = at.map(|at| [at, std::slice::from_ref(name)].concat());
                    look(property, at.as_deref(), found)?;
                }
            }
            (
                "patternProperties" | "dependentSchemas" | "$defs" | "definitions",
                Value::Object(schemas),
            ) => schemas
                .values()
                .try_for_each(|schema| look(schema, None, found))?,
            _ => look(part, None, found)?,
        }
    }
    Ok(())
}

fn read(
    name: &Value,
    kind: &Value,
    at: Option<&[String]>,
    found: &[Mirrored],
) -> Result<Mirrored, String> {
    let at = at.filter(|at| !at.is_empty());
    let at = at.ok_or_else(|| format!("{name} is for something that isn't always in one place"))?;
    let header = name
        .as_str()
        .filter(|name| !name.is_empty())
        .and_then(|name| HeaderName::try_from(format!("Mcp-Param-{name}")).ok())
        .ok_or_else(|| format!("{name} can't be in a header's name"))?;
    let kinds = match kind {
        Value::Array(several) => several.iter().filter(|kind| **kind != "null").collect(),
        one => vec![one],
    };
    let is_simple = |kind: &&Value| {
        ["string", "integer", "boolean"]
            .iter()
            .any(|it| *kind == it)
    };
    if kinds.is_empty() || !kinds.iter().all(is_simple) {
        return Err(format!("{name} is for {kind}, which can't be in a header"));
    }
    if found.iter().any(|other| other.header == header) {
        return Err(format!("{name} is used twice"));
    }
    Ok(Mirrored {
        at: at.to_vec(),
        header,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(schema: Value) -> Value {
        json!({"name": "run", "inputSchema": schema})
    }

    #[test]
    fn parameters_go_in_headers_from_exactly_where_they_are() {
        let tool = tool(json!({"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "deep": {"type": "object", "properties": {
                "size": {"type": ["integer", "null"], "x-mcp-header": "Size"},
            }},
            "dry": {"type": "boolean", "x-mcp-header": "Dry"},
            "left-out": {"type": "string", "x-mcp-header": "Left-Out"},
            "x-mcp-header": {"type": "string", "default": {"x-mcp-header": "data"}},
        }}));
        let arguments = json!({
            "region": "us-west1", "deep": {"size": 42.0}, "dry": false, "left-out": null,
        });
        let sent = headers(&tool, &arguments).unwrap();
        let sent: Vec<_> = sent
            .iter()
            .map(|(name, value)| (name.as_str(), value.to_str().unwrap()))
            .collect();
        for expected in [
            ("mcp-param-region", "us-west1"),
            ("mcp-param-size", "42"),
            ("mcp-param-dry", "false"),
        ] {
            assert!(sent.contains(&expected), "{sent:?}");
        }
        assert_eq!(sent.len(), 3);
        for wrong in [json!(1.5), json!(9_007_199_254_740_992_u64)] {
            assert!(headers(&tool, &json!({"deep": {"size": wrong}})).is_err());
        }
    }

    #[test]
    fn a_tool_that_breaks_the_rules_isnt_used() {
        let text = |name: Value| json!({"type": "string", "x-mcp-header": name});
        let property = |schema: Value| json!({"properties": {"a": schema}});
        for wrong in [
            property(text(json!(""))),
            property(text(json!("two words"))),
            property(text(json!("a\r\nb"))),
            property(text(json!(7))),
            property(json!({"type": "number", "x-mcp-header": "A"})),
            property(json!({"type": "object", "x-mcp-header": "A"})),
            property(json!({"x-mcp-header": "A"})),
            json!({"properties": {"a": text(json!("Same")), "b": text(json!("same"))}}),
            property(json!({"type": "array", "items": text(json!("A"))})),
            property(json!({"anyOf": [text(json!("A"))]})),
            json!({"$defs": {"a": text(json!("A"))}}),
            json!({"if": property(text(json!("A")))}),
            text(json!("A")),
        ] {
            assert!(check(&tool(wrong.clone())).is_err(), "{wrong}");
        }
        assert!(check(&tool(property(text(json!("Fine"))))).is_ok());
        assert!(check(&json!({"name": "no schema"})).is_ok());
    }

    #[test]
    fn what_a_header_cant_hold_is_encoded() {
        for (value, expected) in [
            ("us-west1", "us-west1"),
            ("", ""),
            ("Hello, 世界", "=?base64?SGVsbG8sIOS4lueVjA==?="),
            (" padded ", "=?base64?IHBhZGRlZCA=?="),
            ("line1\nline2", "=?base64?bGluZTEKbGluZTI=?="),
            ("=?base64?literal?=", "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="),
        ] {
            assert_eq!(encoded(value), expected, "{value}");
        }
    }
}
