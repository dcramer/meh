use super::{MESSAGES, PLUGIN, now};
use serde_json::{Value, json};
use std::slice::from_ref;

const ONLY_WORDS: [&str; 6] = [
    "$schema",
    "title",
    "description",
    "default",
    "examples",
    "definitions",
];
const AT_MOST: [&str; 4] = ["maxLength", "maximum", "maxItems", "maxProperties"];
const AT_LEAST: [&str; 4] = ["minLength", "minimum", "minItems", "minProperties"];
const LOOKED_INTO: [&str; 10] = [
    "$ref",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "type",
    "enum",
    "const",
    "anyOf",
    "oneOf",
];

struct Both<'a> {
    then: &'a Value,
    now: &'a Value,
    seen: Vec<(&'a Value, &'a Value)>,
}

pub fn breaking_changes(then: &Value, now: &Value) -> Vec<String> {
    let mut both = Both {
        then,
        now,
        seen: vec![],
    };
    both.lost(then, now, "")
}

fn followed<'a>(root: &'a Value, mut its: &'a Value) -> &'a Value {
    while let Some(at) = its["$ref"].as_str() {
        let at = at.trim_start_matches('#');
        its = root
            .pointer(at)
            .unwrap_or_else(|| panic!("there's no {at}"));
    }
    its
}

fn list<'a>(its: &'a Value, name: &str) -> &'a [Value] {
    its[name].as_array().map_or(&[], Vec::as_slice)
}

fn one_or_all(its: &Value) -> &[Value] {
    its.as_array().map_or(from_ref(its), Vec::as_slice)
}

fn values(its: &Value) -> Option<&[Value]> {
    let all = its.get("enum").map(one_or_all);
    all.or_else(|| its.get("const").map(from_ref))
}

fn ways(its: &Value) -> Option<&[Value]> {
    let all = its.get("anyOf").or_else(|| its.get("oneOf"));
    all.map(one_or_all)
}

fn kind(its: &Value) -> Option<&str> {
    its["properties"]["view"]["const"].as_str()
}

impl<'a> Both<'a> {
    fn lost(&mut self, then: &'a Value, now: &'a Value, at: &str) -> Vec<String> {
        let (then, now) = (followed(self.then, then), followed(self.now, now));
        let is_here =
            |its: &(&Value, &Value)| std::ptr::eq(its.0, then) && std::ptr::eq(its.1, now);
        if *then == json!(false) || *now == json!(true) || self.seen.iter().any(is_here) {
            return vec![];
        }
        if *now == json!(false) {
            return vec![format!("{at} is gone")];
        }
        self.seen.push((then, now));
        let mut all = self.fields(then, now, at);
        all.extend(limits(then, now, at));
        all.extend(self.choices(then, now, at));
        for (name, its) in now.as_object().into_iter().flatten() {
            let is_known = [&ONLY_WORDS[..], &AT_MOST, &AT_LEAST, &LOOKED_INTO];
            let is_same = then.get(name) == Some(its);
            if !is_same && name != "allOf" && !is_known.iter().any(|all| all.contains(&&**name)) {
                all.push(format!("{at} has another {name}"));
            }
        }
        for rule in list(now, "allOf") {
            let mut same = list(then, "allOf").iter();
            if !is_only_for_a_new_field(self.then, then, rule)
                && !same.any(|its| self.lost(its, rule, at).is_empty())
            {
                all.push(format!("{at} has a new rule"));
            }
        }
        for rule in list(then, "allOf") {
            let its = followed(self.then, rule);
            let has_fields = rule.get("$ref").is_some() && its.is_object();
            let mut same = list(now, "allOf").iter();
            if has_fields && !same.any(|now| self.lost(rule, now, at).is_empty()) {
                all.push(format!("{at} is without {}", rule["$ref"]));
            }
        }
        self.seen.pop();
        all
    }

    fn fields(&mut self, then: &'a Value, now: &'a Value, at: &str) -> Vec<String> {
        let mut all = vec![];
        for (name, its) in then["properties"].as_object().into_iter().flatten() {
            let at = format!("{at}/{name}");
            match now["properties"].get(name) {
                Some(now) => all.extend(self.lost(its, now, &at)),
                None => all.push(format!("{at} is gone")),
            }
        }
        for name in list(now, "required") {
            if !list(then, "required").contains(name) {
                let name = name.as_str().unwrap_or_default();
                all.push(format!("{at}/{name} is needed now"));
            }
        }
        for (name, more) in [("additionalProperties", "*"), ("items", "0")] {
            let Some(now) = now.get(name) else { continue };
            let at = format!("{at}/{more}");
            match (then.get(name).unwrap_or(&Value::Bool(true)), now) {
                (Value::Array(then), Value::Array(now)) if then.len() == now.len() => {
                    let both = then.iter().zip(now);
                    both.for_each(|(then, now)| all.extend(self.lost(then, now, &at)));
                }
                (then @ (Value::Array(_) | Value::Bool(true)), now) if then != now => {
                    all.push(format!("{at} is limited now"));
                }
                (then, now) => all.extend(self.lost(then, now, &at)),
            }
        }
        all
    }

    fn choices(&mut self, then: &'a Value, now: &'a Value, at: &str) -> Vec<String> {
        let (thens, nows) = match (ways(then), ways(now)) {
            (None, None) => return vec![],
            (thens, nows) => (thens.unwrap_or(from_ref(then)), nows),
        };
        let Some(nows) = nows else {
            return vec![format!("{at} has no choice now")];
        };
        let mut all = vec![];
        for its in thens {
            let its = followed(self.then, its);
            let fits = |now: &&Value| kind(its).is_none() || kind(now) == kind(its);
            let mut each: Vec<_> = nows
                .iter()
                .map(|now| followed(self.now, now))
                .filter(fits)
                .map(|now| self.lost(its, now, at))
                .collect();
            each.sort_by_key(Vec::len);
            match each.into_iter().next() {
                Some(least) => all.extend(least),
                None => all.push(format!("{at} {} is gone", kind(its).unwrap_or_default())),
            }
        }
        all
    }
}

fn matches_only_a_new_field(root: &Value, schema: &Value, cond: &Value) -> bool {
    let schema = followed(root, schema);
    if schema.get("type") == Some(&json!("array")) {
        return cond
            .get("contains")
            .zip(schema.get("items"))
            .is_some_and(|(sub_cond, items)| matches_only_a_new_field(root, items, sub_cond));
    }
    if schema.get("type") != Some(&json!("object")) {
        return false;
    }
    let Some(properties) = schema["properties"].as_object() else {
        return false;
    };
    let required: Vec<_> = list(cond, "required")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let is_closed = schema.get("additionalProperties") == Some(&Value::Bool(false))
        && schema.get("patternProperties").is_none();
    if is_closed && required.iter().any(|name| !properties.contains_key(*name)) {
        return true;
    }
    required.iter().any(|name| {
        cond["properties"]
            .get(*name)
            .zip(properties.get(*name))
            .is_some_and(|(sub_cond, sub_schema)| {
                matches_only_a_new_field(root, sub_schema, sub_cond)
            })
    })
}

fn is_only_for_a_new_field(root: &Value, then: &Value, rule: &Value) -> bool {
    let Some(cond) = rule.get("if") else {
        return false;
    };
    let has_only_if_then = rule
        .as_object()
        .is_some_and(|its| its.keys().all(|k| matches!(k.as_str(), "if" | "then")));
    has_only_if_then && matches_only_a_new_field(root, then, cond)
}

fn limits(then: &Value, now: &Value, at: &str) -> Vec<String> {
    let mut all = vec![];
    let mut missing = |then: Option<&[Value]>,
                       now: Option<&[Value]>,
                       is_in: &dyn Fn(&Value) -> bool| match (then, now) {
        (_, None) => {}
        (None, Some(_)) => all.push(format!("{at} is limited now")),
        (Some(then), Some(_)) => {
            let gone = then.iter().filter(|its| !is_in(its));
            all.extend(gone.map(|its| format!("{at} {its} is gone")));
        }
    };
    let types =
        |its: &Value| -> Vec<Value> { its.get("type").map(one_or_all).unwrap_or(&[]).to_vec() };
    let (then_types, now_types) = (types(then), types(now));
    let some = |all: &[Value]| !all.is_empty();
    missing(
        some(&then_types).then_some(&then_types),
        some(&now_types).then_some(&now_types),
        &|its| {
            now_types.contains(its) || (*its == "integer" && now_types.contains(&json!("number")))
        },
    );
    let now_values = values(now);
    missing(values(then), now_values, &|its| {
        now_values.is_some_and(|all| all.contains(its))
    });
    for (names, sign) in [(AT_MOST, 1.0), (AT_LEAST, -1.0)] {
        for name in names {
            let is = |its: &Value| its[name].as_f64().map(|its| its * sign);
            let is_tighter = match (is(then), is(now)) {
                (_, None) => false,
                (None, Some(now)) => now != -0.0,
                (Some(then), Some(now)) => now < then,
            };
            if is_tighter {
                all.push(format!("{at} has another {name}"));
            }
        }
    }
    all
}

fn with(at: &str, change: impl FnOnce(&mut Value)) -> Vec<String> {
    let then = now(PLUGIN);
    let mut now = then.clone();
    let its = now.pointer_mut(at);
    change(its.unwrap_or_else(|| panic!("there's no {at}")));
    breaking_changes(&then, &now)
}

fn without(at: &str, name: &str) -> Vec<String> {
    with(at, |its| match its {
        Value::Object(its) => drop(its.remove(name).unwrap()),
        Value::Array(its) => drop(its.remove(name.parse().unwrap())),
        _ => panic!("{at}"),
    })
}

#[test]
fn what_is_taken_from_a_schema_or_limited_is_named() {
    const OURS: &str = "/extensions/tools.meh";
    let properties = |of: &str| format!("/definitions/{of}/properties");
    for (lost, is) in [
        (
            without(&properties("Panel"), "opens"),
            format!("{OURS}/panel/opens is gone"),
        ),
        (
            without(&format!("{}/opens/enum", properties("Panel")), "0"),
            format!("{OURS}/panel/opens \"file\" is gone"),
        ),
        (
            without(&properties("Account"), "hosts"),
            format!("{OURS}/account/hosts is gone"),
        ),
        (
            without("/properties", "description"),
            "/description is gone".to_owned(),
        ),
        (
            with("/definitions/Panel", |its| {
                its["required"] = json!(["name"])
            }),
            format!("{OURS}/panel/name is needed now"),
        ),
        (
            with("", |its| {
                its["required"] = json!(["name", "description", "extensions", "$schema"])
            }),
            "/$schema is needed now".to_owned(),
        ),
        (
            with(&format!("{}/client", properties("Account")), |its| {
                its["maxLength"] = json!(20)
            }),
            format!("{OURS}/account/client has another maxLength"),
        ),
        (
            with(&format!("{}/client", properties("Account")), |its| {
                its["pattern"] = json!("^a")
            }),
            format!("{OURS}/account/client has another pattern"),
        ),
        (
            with("/properties/name", |its| its["minLength"] = json!(2)),
            "/name has another minLength".to_owned(),
        ),
        (
            with("", |its| its["additionalProperties"] = json!(false)),
            "/* is limited now".to_owned(),
        ),
        (
            with(&format!("{}/page", properties("Ours")), |its| {
                *its = json!({"$ref": "#/definitions/Panel"});
            }),
            format!("{OURS}/page has no choice now"),
        ),
        (
            with("/definitions/Ours/allOf", |its| {
                its.as_array_mut()
                    .unwrap()
                    .push(json!({"required": ["icon"]}));
            }),
            format!("{OURS} has a new rule"),
        ),
        (
            with("/definitions/Ours/allOf", |its| {
                its.as_array_mut().unwrap().push(json!({
                    "if": {"required": ["scopes"], "properties": {"scopes": {"required": ["read"]}}},
                    "then": {"required": ["icon"]},
                }));
            }),
            format!("{OURS} has a new rule"),
        ),
    ] {
        assert!(lost.contains(&is), "{is}: {lost:#?}");
    }
}

#[test]
fn what_only_grows_is_fine() {
    let new = json!({"type": "string", "maxLength": 3});
    for lost in [
        with("/definitions/Ours/properties/api", |its| {
            its["maximum"] = json!(40)
        }),
        with("/definitions/Page/properties", |its| its["color"] = new),
        with("/definitions/Panel/properties/opens/enum", |its| {
            its.as_array_mut().unwrap().push(json!("commit"));
        }),
        without("/properties/name", "pattern"),
        without("", "required"),
        with("/definitions", |its| {
            its["More"] = json!({"type": "object"})
        }),
        with("/definitions/Ours/allOf", |its| {
            its.as_array_mut().unwrap().push(json!({
                "if": {"required": ["scopes"], "properties": {"scopes": {"required": ["future_scope"]}}},
                "then": {"required": ["icon"]},
            }));
        }),
    ] {
        assert_eq!(lost, Vec::<String>::new());
    }
}

#[test]
fn what_is_taken_from_a_message_is_named() {
    let mut then = now(MESSAGES);
    then["$ref"] = json!("#/definitions/PageRequest");
    let mut now = then.clone();
    let open = now.pointer_mut("/definitions/PageRequest/oneOf/0/properties");
    open.unwrap().as_object_mut().unwrap().remove("target");
    assert!(!breaking_changes(&then, &now).is_empty());
    assert!(breaking_changes(&then, &then).is_empty());
}
