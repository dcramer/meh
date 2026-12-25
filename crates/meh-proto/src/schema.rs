use schemars::{JsonSchema, Schema, SchemaGenerator, generate::SchemaSettings};
use serde_json::{Value, json};

pub(crate) fn written<T: JsonSchema>(
    title: &str,
    also: impl FnOnce(&mut SchemaGenerator) -> Schema,
) -> Value {
    let mut generator = SchemaSettings::draft07().into_generator();
    generator.subschema_for::<T>();
    also(&mut generator);
    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": title,
        "definitions": generator.take_definitions(true),
    })
}

pub(crate) fn also(all: &mut Value, at: &str, more: Value) {
    let its = all.pointer_mut(at);
    let its = its.unwrap_or_else(|| panic!("the schema has no {at}"));
    match (its, more) {
        (Value::Object(its), Value::Object(more)) => its.extend(more),
        (its @ Value::Bool(true), more) => *its = more,
        _ => panic!("{at} can't have more"),
    }
}
