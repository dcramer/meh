mod samples;

use crate::{
    ArtifactMenuItem, DeviceLoad, GatewayStatus, PhoneView, SearchResults, ThreadArtifactsSheet,
};
use meh_testing::generated_file_is_current;
use schemars::{SchemaGenerator, generate::SchemaSettings};
use serde_json::Value;
use std::collections::BTreeMap;

const SWIFT: &str = "../../ios/Meh/PhoneApi.swift";
const KOTLIN: &str = "../../android/app/src/main/java/tools/meh/phone/PhoneApi.kt";

const RESERVED: [&str; 31] = [
    "as",
    "break",
    "case",
    "class",
    "continue",
    "default",
    "do",
    "else",
    "extension",
    "for",
    "fun",
    "func",
    "if",
    "import",
    "in",
    "init",
    "is",
    "let",
    "object",
    "operator",
    "return",
    "self",
    "static",
    "super",
    "switch",
    "try",
    "val",
    "var",
    "when",
    "where",
    "while",
];

enum Type {
    Struct(Vec<Field>),
    Choice(Vec<String>),
    Union(Vec<Variant>),
}

struct Variant {
    tag: String,
    fields: Vec<Field>,
}

struct Field {
    name: String,
    its: Item,
}

enum Kind {
    Text,
    Flag,
    Integer,
    Number,
    Named(String),
    List(Box<Item>),
    Map(Box<Item>),
}

struct Item {
    kind: Kind,
    is_optional: bool,
}

fn camel_case(name: &str) -> String {
    let mut words = name.split('_');
    let first = words.next().unwrap_or_default().to_owned();
    words.fold(first, |all, word| all + &capitalized(word))
}

fn capitalized(word: &str) -> String {
    let (first, rest) = word.split_at(1);
    first.to_uppercase() + rest
}

fn types_of(adds: impl FnOnce(&mut SchemaGenerator)) -> BTreeMap<String, Type> {
    let settings = SchemaSettings::draft2020_12().for_serialize();
    let mut generator = settings.into_generator();
    adds(&mut generator);
    let types = generator.take_definitions(true).into_iter();
    types.map(|(name, its)| (name, type_of(&its))).collect()
}

fn phone_types() -> BTreeMap<String, Type> {
    types_of(|all| {
        all.subschema_for::<GatewayStatus>();
        all.subschema_for::<PhoneView>();
        all.subschema_for::<DeviceLoad>();
        all.subschema_for::<SearchResults>();
        all.subschema_for::<ArtifactMenuItem>();
        all.subschema_for::<ThreadArtifactsSheet>();
    })
}

fn type_of(schema: &Value) -> Type {
    if let Some(variants) = schema["oneOf"].as_array() {
        return Type::Union(variants.iter().map(variant_of).collect());
    }
    if let Some(choices) = schema["enum"].as_array() {
        let choices = choices.iter().map(|it| it.as_str().expect("a name"));
        return Type::Choice(choices.map(str::to_owned).collect());
    }
    Type::Struct(fields_of(schema))
}

fn variant_of(schema: &Value) -> Variant {
    let tag = schema["properties"]["type"]["const"].as_str();
    let mut fields = fields_of(schema);
    fields.retain(|field| field.name != "type");
    Variant {
        tag: tag
            .expect("an enum with fields needs serde(tag = \"type\")")
            .into(),
        fields,
    }
}

fn fields_of(schema: &Value) -> Vec<Field> {
    let Some(fields) = schema["properties"].as_object() else {
        unsupported(schema)
    };
    let required = schema["required"].as_array();
    let is_always_sent = |name: &str| required.is_some_and(|all| all.iter().any(|it| it == name));
    let mut fields: Vec<_> = fields
        .iter()
        .map(|(name, its)| {
            assert!(
                is_always_sent(name),
                "send null instead of leaving out {name}"
            );
            assert!(!RESERVED.contains(&&**name), "{name} is a reserved word");
            Field {
                name: name.to_owned(),
                its: item_of(its),
            }
        })
        .collect();
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    fields
}

fn item_of(schema: &Value) -> Item {
    let choices = match (schema["anyOf"].as_array(), schema["type"].as_array()) {
        (Some(all), _) => all.clone(),
        (None, Some(all)) => {
            let with = |its: &Value| {
                let mut schema = schema.clone();
                schema["type"] = its.clone();
                schema
            };
            all.iter().map(with).collect()
        }
        (None, None) => vec![schema.clone()],
    };
    let (nulls, kinds): (Vec<_>, Vec<_>) = choices.iter().partition(|its| its["type"] == "null");
    let [kind] = kinds[..] else {
        unsupported(schema)
    };
    Item {
        kind: kind_of(kind),
        is_optional: !nulls.is_empty(),
    }
}

fn kind_of(schema: &Value) -> Kind {
    if let Some(name) = schema["$ref"].as_str() {
        return Kind::Named(name.trim_start_matches("#/$defs/").to_owned());
    }
    match (schema["type"].as_str(), schema["format"].as_str()) {
        (Some("string"), None) => Kind::Text,
        (Some("boolean"), _) => Kind::Flag,
        (Some("integer"), Some("uint8" | "uint32" | "uint64")) => Kind::Integer,
        (Some("number"), Some("float" | "double")) => Kind::Number,
        (Some("array"), _) if schema["items"].is_object() => {
            Kind::List(Box::new(item_of(&schema["items"])))
        }
        (Some("object"), _) if schema["additionalProperties"].is_object() => {
            Kind::Map(Box::new(item_of(&schema["additionalProperties"])))
        }
        _ => unsupported(schema),
    }
}

fn unsupported(schema: &Value) -> ! {
    panic!("codegen.rs can't write this yet: {schema}")
}

impl Field {
    fn in_swift(&self) -> String {
        format!("{}: {}", camel_case(&self.name), self.its.in_swift())
    }

    fn read_in_swift(&self) -> String {
        let (name, kind) = (camel_case(&self.name), self.its.kind.in_swift());
        let read = if self.its.is_optional {
            "decodeIfPresent"
        } else {
            "decode"
        };
        format!("{name}: try its.{read}({kind}.self, forKey: .{name})")
    }

    fn in_kotlin(&self) -> String {
        let (name, its) = (camel_case(&self.name), self.its.in_kotlin());
        let sent_as = match name == self.name {
            true => String::new(),
            false => format!("@SerialName(\"{}\") ", self.name),
        };
        format!("{sent_as}val {name}: {its}")
    }
}

impl Item {
    fn in_swift(&self) -> String {
        self.kind.in_swift() + self.or_null()
    }

    fn in_kotlin(&self) -> String {
        self.kind.in_kotlin() + self.or_null()
    }

    fn or_null(&self) -> &'static str {
        if self.is_optional { "?" } else { "" }
    }
}

impl Kind {
    fn in_swift(&self) -> String {
        match self {
            Self::Text => "String".to_owned(),
            Self::Flag => "Bool".to_owned(),
            Self::Integer => "Int".to_owned(),
            Self::Number => "Double".to_owned(),
            Self::Named(name) => name.clone(),
            Self::List(item) => format!("[{}]", item.in_swift()),
            Self::Map(item) => format!("[String: {}]", item.in_swift()),
        }
    }

    fn in_kotlin(&self) -> String {
        match self {
            Self::Text => "String".to_owned(),
            Self::Flag => "Boolean".to_owned(),
            Self::Integer => "Long".to_owned(),
            Self::Number => "Double".to_owned(),
            Self::Named(name) => name.clone(),
            Self::List(item) => format!("List<{}>", item.in_kotlin()),
            Self::Map(item) => format!("Map<String, {}>", item.in_kotlin()),
        }
    }
}

fn lines(all: impl IntoIterator<Item = String>) -> String {
    all.into_iter().map(|line| line + "\n").collect()
}

fn swift(name: &str, its: &Type) -> String {
    match its {
        Type::Struct(fields) => {
            let fields = lines(fields.iter().map(|it| format!("    var {}", it.in_swift())));
            format!("struct {name}: Decodable, Hashable, Sendable {{\n{fields}}}\n")
        }
        Type::Choice(choices) => {
            let choices = lines(choices.iter().map(|sent_as| match camel_case(sent_as) {
                name if name == *sent_as => format!("    case {}", swift_case(&name)),
                name => format!("    case {name} = \"{sent_as}\""),
            }));
            format!("enum {name}: String, Codable, Sendable {{\n{choices}}}\n")
        }
        Type::Union(variants) => swift_union(name, variants),
    }
}

fn swift_case(name: &str) -> String {
    match RESERVED.contains(&name) {
        true => format!("`{name}`"),
        false => name.to_owned(),
    }
}

fn swift_union(name: &str, variants: &[Variant]) -> String {
    let cases = lines(variants.iter().map(|Variant { tag, fields }| {
        let fields: Vec<_> = fields.iter().map(Field::in_swift).collect();
        match fields.is_empty() {
            true => format!("    case {}", swift_case(&camel_case(tag))),
            false => format!(
                "    case {}({})",
                swift_case(&camel_case(tag)),
                fields.join(", ")
            ),
        }
    }));
    let fields = variants.iter().flat_map(|variant| &variant.fields);
    let mut keys: Vec<_> = fields.map(|field| camel_case(&field.name)).collect();
    keys.push("type".to_owned());
    keys.sort();
    keys.dedup();
    let keys = keys.join(", ");
    let reads = lines(variants.iter().map(|Variant { tag, fields }| {
        let case = camel_case(tag);
        let fields: Vec<_> = fields.iter().map(Field::read_in_swift).collect();
        let fields = fields.join(",\n                ");
        match fields.is_empty() {
            true => format!("        case \"{tag}\": self = .{case}"),
            false => format!(
                "        case \"{tag}\":
            self = .{case}(
                {fields}
            )"
            ),
        }
    }));
    format!(
        "enum {name}: Decodable, Hashable, Sendable {{
{cases}
    private enum Key: CodingKey {{
        case {keys}
    }}

    init(from decoder: any Decoder) throws {{
        let its = try decoder.container(keyedBy: Key.self)
        let type = try its.decode(String.self, forKey: .type)
        switch type {{
{reads}        default:
            throw DecodingError.dataCorruptedError(forKey: .type, in: its, debugDescription: \"{name} has no \\(type)\")
        }}
    }}
}}
"
    )
}

fn kotlin(name: &str, its: &Type) -> String {
    match its {
        Type::Struct(fields) => {
            format!(
                "@Serializable\ndata class {name}({})\n",
                kotlin_fields(fields, "")
            )
        }
        Type::Choice(choices) => {
            let choices = lines(choices.iter().map(|sent_as| {
                let name = capitalized(&camel_case(sent_as));
                format!("    @SerialName(\"{sent_as}\") {name},")
            }));
            format!("@Serializable\nenum class {name} {{\n{choices}}}\n")
        }
        Type::Union(variants) => {
            let variants: Vec<_> = variants.iter().map(|it| kotlin_variant(name, it)).collect();
            let variants = variants.join("\n");
            format!("@Serializable\nsealed interface {name} {{\n{variants}}}\n")
        }
    }
}

fn kotlin_variant(of: &str, Variant { tag, fields }: &Variant) -> String {
    let name = capitalized(&camel_case(tag));
    let its = match fields.is_empty() {
        true => format!("data object {name}"),
        false => format!("data class {name}({})", kotlin_fields(fields, "    ")),
    };
    format!("    @Serializable\n    @SerialName(\"{tag}\")\n    {its} : {of}\n")
}

fn kotlin_fields(fields: &[Field], indent: &str) -> String {
    let fields = fields
        .iter()
        .map(|field| format!("\n{indent}    {}", field.in_kotlin()));
    fields.collect::<Vec<_>>().join(",") + "\n" + indent
}

fn written(write: fn(&str, &Type) -> String) -> String {
    let types = phone_types();
    let types: Vec<_> = types.iter().map(|(name, its)| write(name, its)).collect();
    types.join("\n")
}

#[test]
fn the_mobile_apps_have_these_types() {
    generated_file_is_current(SWIFT, &written(swift));
    let imports =
        "import kotlinx.serialization.SerialName\nimport kotlinx.serialization.Serializable";
    let kotlin = written(kotlin);
    generated_file_is_current(
        KOTLIN,
        &format!("package tools.meh.phone\n\n{imports}\n\n{kotlin}"),
    );
}

#[test]
#[should_panic(expected = "send null instead of leaving out note")]
fn a_field_thats_left_out_is_refused() {
    #[derive(serde::Serialize, schemars::JsonSchema)]
    struct Said {
        #[serde(skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    }
    types_of(|all| _ = all.subschema_for::<Said>());
}

#[test]
#[should_panic(expected = "can't write this yet")]
fn a_field_of_either_kind_is_refused() {
    item_of(&serde_json::json!({"anyOf": [{"type": "string"}, {"type": "boolean"}]}));
}

#[test]
fn a_case_named_as_a_swift_keyword_is_escaped() {
    let choice = Type::Choice(vec!["extension".to_owned(), "connector".to_owned()]);
    let choice = swift("Kind", &choice);
    assert!(choice.contains("case `extension`\n"), "{choice}");
    assert!(choice.contains("case connector\n"), "{choice}");
    let variant = Variant {
        tag: "default".to_owned(),
        fields: Vec::new(),
    };
    let union = swift("Kind", &Type::Union(vec![variant]));
    assert!(union.contains("case `default`\n"), "{union}");
}
