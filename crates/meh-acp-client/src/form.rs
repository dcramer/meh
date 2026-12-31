use agent_client_protocol_schema::v2::{
    ElicitationPropertySchema, ElicitationSchema, StringPropertySchema,
};
use serde_json::{Value, json};

pub fn to_schema(params: &Value) -> Option<ElicitationSchema> {
    let asked = &params["requestedSchema"];
    let required = asked["required"].as_array().into_iter().flatten();
    let required: Vec<_> = required.filter_map(Value::as_str).collect();
    let mut schema = ElicitationSchema::new();
    for (name, property) in asked["properties"].as_object()? {
        let is_required = required.contains(&name.as_str());
        schema = schema.property(name, to_property(property), is_required);
    }
    Some(schema)
}

fn to_property(asked: &Value) -> ElicitationPropertySchema {
    let mut property = asked.clone();
    let is_list = property["type"] == "array";
    let part = match is_list {
        true => &mut property["items"],
        false => &mut property,
    };
    if let Some(options) = part.get_mut("oneOf").filter(|_| is_list) {
        part["anyOf"] = options.take();
    }
    let has_titles = is_list && part["anyOf"].is_array();
    if part.is_object() && part["type"].is_null() && !has_titles {
        part["type"] = json!("string");
    }
    include_bounds(&mut property);
    serde_json::from_value(property).unwrap_or_else(|_| {
        let title = asked["title"].as_str().map(str::to_owned);
        let about = asked["description"].as_str().map(str::to_owned);
        let text = StringPropertySchema::new().title(title).description(about);
        ElicitationPropertySchema::String(text)
    })
}

fn include_bounds(property: &mut Value) {
    let bound = |property: &Value, key: &str| property[key].as_f64();
    let is_integer = property["type"] == "integer";
    if !is_integer && property["type"] != "number" {
        return;
    }
    let above = bound(property, "exclusiveMinimum").map(|it| match is_integer {
        true => it.floor() + 1.0,
        false => it,
    });
    let below = bound(property, "exclusiveMaximum").map(|it| match is_integer {
        true => it.ceil() - 1.0,
        false => it,
    });
    let lowest = bound(property, "minimum").map(|it| if is_integer { it.ceil() } else { it });
    let highest = bound(property, "maximum").map(|it| if is_integer { it.floor() } else { it });
    let lowest = lowest.into_iter().chain(above).reduce(f64::max);
    let highest = highest.into_iter().chain(below).reduce(f64::min);
    for (key, bound) in [("minimum", lowest), ("maximum", highest)] {
        if let Some(bound) = bound {
            property[key] = match is_integer {
                true => json!(bound as i64),
                false => json!(bound),
            };
        }
    }
}
