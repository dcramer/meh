use meh_proto::{event::EventKind, id::QuestionId};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, VecDeque};

const MULTI_SELECT_HINT: &str = " (pick one, or reply with comma-separated choices)";

#[derive(Clone, Debug, PartialEq)]
pub struct ChoiceOption {
    pub value: Value,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextConstraints {
    pub min_length: Option<usize>,
    pub max_length: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NumberConstraints {
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub exclusive_minimum: Option<f64>,
    pub exclusive_maximum: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArrayConstraints {
    pub min_items: Option<usize>,
    pub max_items: Option<usize>,
    pub unique_items: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    SingleChoice(Vec<ChoiceOption>),
    MultiChoice {
        options: Vec<ChoiceOption>,
        constraints: ArrayConstraints,
    },
    Boolean,
    Integer(NumberConstraints),
    Number(NumberConstraints),
    Text(TextConstraints),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AnswerError {
    #[error("answer does not match any allowed choice")]
    InvalidChoice,
    #[error("answer must be yes or no")]
    InvalidBoolean,
    #[error("answer must be a whole number")]
    InvalidInteger,
    #[error("answer must be a number")]
    InvalidNumber,
    #[error("answer must be at least {0} characters")]
    TooShort(usize),
    #[error("answer must be at most {0} characters")]
    TooLong(usize),
    #[error("answer must be {0}")]
    TooSmall(String),
    #[error("answer must be {0}")]
    TooLarge(String),
    #[error("pick at least {0} choices")]
    TooFewChoices(usize),
    #[error("pick at most {0} choices")]
    TooManyChoices(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormField {
    pub key: String,
    pub other_key: Option<String>,
    pub is_required: bool,
    pub skip_label: Option<String>,
    pub prompt: String,
    pub kind: FieldKind,
    pub choices: Vec<String>,
    pub pick: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FormRequest {
    Form(Vec<FormField>),
    Decline,
    UnsupportedMode,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FormStep {
    Retry(AnswerError),
    Next,
    Complete(Map<String, Value>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormState {
    fields: VecDeque<FormField>,
    error: Option<AnswerError>,
    content: Map<String, Value>,
}

impl FormState {
    pub fn new(fields: Vec<FormField>) -> Self {
        Self {
            fields: fields.into(),
            error: None,
            content: Map::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn current_asked(&self, id: QuestionId) -> Option<EventKind> {
        let field = self.fields.front()?;
        Some(match &self.error {
            Some(error) => field.to_asked_with_error(id, error),
            None => field.to_asked(id),
        })
    }

    pub fn answer(&mut self, text: &str) -> FormStep {
        let Some(field) = self.fields.front() else {
            return FormStep::Complete(std::mem::take(&mut self.content));
        };
        if let Err(error) = field.record_answer(text, &mut self.content) {
            self.error = Some(error.clone());
            return FormStep::Retry(error);
        }
        self.error = None;
        self.fields.pop_front();
        if self.fields.is_empty() {
            FormStep::Complete(std::mem::take(&mut self.content))
        } else {
            FormStep::Next
        }
    }
}

impl FormField {
    pub fn to_asked(&self, id: QuestionId) -> EventKind {
        self.asked_with(id, self.prompt.clone())
    }

    pub fn to_asked_with_error(&self, id: QuestionId, error: &AnswerError) -> EventKind {
        self.asked_with(id, format!("{} ({error})", self.prompt))
    }

    fn asked_with(&self, id: QuestionId, question: String) -> EventKind {
        EventKind::Asked {
            id,
            question,
            choices: self.choices.clone(),
            pick: self.pick,
            blocks: true,
            offer: None,
        }
    }

    pub fn record_answer(
        &self,
        answer: &str,
        content: &mut Map<String, Value>,
    ) -> Result<(), AnswerError> {
        let trimmed = answer.trim();
        if (trimmed.is_empty() && !self.is_required)
            || self
                .skip_label
                .as_deref()
                .is_some_and(|label| trimmed.eq_ignore_ascii_case(label))
        {
            return Ok(());
        }
        match &self.kind {
            FieldKind::SingleChoice(options) => {
                if let Some(option) = match_option(options, trimmed) {
                    content.insert(self.key.clone(), option.value.clone());
                    Ok(())
                } else if let Some(other) = self.other_key.as_ref().filter(|_| !self.is_required) {
                    content.insert(other.clone(), Value::String(answer.to_owned()));
                    Ok(())
                } else {
                    Err(AnswerError::InvalidChoice)
                }
            }
            FieldKind::MultiChoice {
                options,
                constraints,
            } => {
                if let Some(option) = match_option(options, trimmed) {
                    validate_array_len(1, constraints)?;
                    content.insert(self.key.clone(), Value::Array(vec![option.value.clone()]));
                    return Ok(());
                }
                let parts: Vec<&str> = trimmed
                    .split([',', '\n'])
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .collect();
                let mut matched = Vec::new();
                let mut unmatched = Vec::new();
                for part in &parts {
                    match match_option(options, part) {
                        Some(option) => {
                            if !constraints.unique_items || !matched.contains(&option.value) {
                                matched.push(option.value.clone());
                            }
                        }
                        None => unmatched.push(*part),
                    }
                }
                if !matched.is_empty() && unmatched.is_empty() {
                    validate_array_len(matched.len(), constraints)?;
                    content.insert(self.key.clone(), Value::Array(matched));
                    return Ok(());
                }
                if !matched.is_empty()
                    && !unmatched.is_empty()
                    && let Some(other) = &self.other_key
                {
                    validate_array_len(matched.len(), constraints)?;
                    content.insert(self.key.clone(), Value::Array(matched));
                    content.insert(other.clone(), Value::String(unmatched.join(", ")));
                    return Ok(());
                }
                if let Some(other) = self.other_key.as_ref().filter(|_| !self.is_required) {
                    content.insert(other.clone(), Value::String(answer.to_owned()));
                    Ok(())
                } else {
                    Err(AnswerError::InvalidChoice)
                }
            }
            FieldKind::Boolean => match parse_bool(trimmed) {
                Some(value) => {
                    content.insert(self.key.clone(), Value::Bool(value));
                    Ok(())
                }
                None => Err(AnswerError::InvalidBoolean),
            },
            FieldKind::Integer(constraints) => match trimmed.parse::<i64>() {
                Ok(number) => {
                    validate_number(number as f64, constraints)?;
                    content.insert(self.key.clone(), json!(number));
                    Ok(())
                }
                Err(_) => Err(AnswerError::InvalidInteger),
            },
            FieldKind::Number(constraints) => {
                match trimmed.parse::<f64>().ok().filter(|n| n.is_finite()) {
                    Some(number) => {
                        validate_number(number, constraints)?;
                        content.insert(self.key.clone(), json!(number));
                        Ok(())
                    }
                    None => Err(AnswerError::InvalidNumber),
                }
            }
            FieldKind::Text(constraints) => {
                let len = answer.chars().count();
                if let Some(min) = constraints.min_length
                    && len < min
                {
                    return Err(AnswerError::TooShort(min));
                }
                if let Some(max) = constraints.max_length
                    && len > max
                {
                    return Err(AnswerError::TooLong(max));
                }
                content.insert(self.key.clone(), Value::String(answer.to_owned()));
                Ok(())
            }
        }
    }
}

pub fn parse_form_request(params: &Value) -> FormRequest {
    if let Some(mode) = params["mode"].as_str()
        && mode != "form"
    {
        return FormRequest::UnsupportedMode;
    }
    let Some(properties) = params["requestedSchema"]["properties"].as_object() else {
        return FormRequest::Decline;
    };
    if properties.is_empty() {
        return FormRequest::Decline;
    }
    let required: BTreeSet<&str> = params["requestedSchema"]["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut companion_others = BTreeSet::new();
    for (key, schema) in properties {
        if !is_choice_schema(schema) {
            continue;
        }
        let other = format!("{key}_other");
        if let Some(other_schema) = properties.get(&other)
            && is_plain_text_schema(other_schema)
            && !required.contains(other.as_str())
        {
            companion_others.insert(other);
        }
    }
    let mut keys: Vec<&String> = properties
        .keys()
        .filter(|key| !companion_others.contains(key.as_str()))
        .collect();
    keys.sort_by(|left, right| field_order(left).cmp(&field_order(right)));

    let single = keys.len() == 1;
    let message = params["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let fields: Vec<FormField> = keys
        .into_iter()
        .map(|key| {
            let schema = &properties[key];
            let other = format!("{key}_other");
            let other_key = companion_others.contains(&other).then_some(other);
            let is_required = required.contains(key.as_str());
            let allow_skip =
                !single && !is_required && (!required.is_empty() || other_key.is_none());
            build_field(
                key,
                schema,
                other_key,
                is_required,
                allow_skip,
                single.then_some(message).flatten(),
            )
        })
        .collect();
    if fields.is_empty() {
        FormRequest::Decline
    } else {
        FormRequest::Form(fields)
    }
}

pub fn accept_result(content: Map<String, Value>) -> Value {
    json!({"action": "accept", "content": content})
}

pub fn cancel_result() -> Value {
    json!({"action": "cancel"})
}

pub fn decline_result() -> Value {
    json!({"action": "decline"})
}

fn field_order(key: &str) -> (u8, u64, &str) {
    if let Some(rest) = key.strip_prefix('q')
        && !rest.is_empty()
        && let Ok(number) = rest.parse::<u64>()
    {
        return (0, number, key);
    }
    (1, 0, key)
}

fn is_choice_schema(schema: &Value) -> bool {
    schema["oneOf"].is_array()
        || schema["enum"].is_array()
        || schema["type"].as_str() == Some("array")
}

fn is_plain_text_schema(schema: &Value) -> bool {
    matches!(schema["type"].as_str(), None | Some("string"))
        && !schema["oneOf"].is_array()
        && !schema["enum"].is_array()
        && !schema["anyOf"].is_array()
}

fn build_field(
    key: &str,
    schema: &Value,
    other_key: Option<String>,
    is_required: bool,
    allow_skip: bool,
    fallback_message: Option<&str>,
) -> FormField {
    let base_prompt = non_empty_str(&schema["title"])
        .or_else(|| non_empty_str(&schema["description"]))
        .or(fallback_message)
        .unwrap_or(key)
        .to_owned();
    let mut field = if schema["type"].as_str() == Some("array") {
        let items = &schema["items"];
        let options = parse_options(&items["anyOf"])
            .or_else(|| parse_options(&items["oneOf"]))
            .or_else(|| parse_enum(&items["enum"]))
            .unwrap_or_default();
        let choices: Vec<String> = options.iter().map(|o| o.label.clone()).collect();
        let pick = recommended_index(&choices);
        let prompt = if options.len() > 1 {
            format!("{base_prompt}{MULTI_SELECT_HINT}")
        } else {
            base_prompt
        };
        let constraints = ArrayConstraints {
            min_items: parse_usize(&schema["minItems"]),
            max_items: parse_usize(&schema["maxItems"]),
            unique_items: schema["uniqueItems"].as_bool().unwrap_or(false),
        };
        FormField {
            key: key.to_owned(),
            other_key,
            is_required,
            skip_label: None,
            prompt,
            kind: FieldKind::MultiChoice {
                options,
                constraints,
            },
            choices,
            pick,
        }
    } else if let Some(options) =
        parse_options(&schema["oneOf"]).or_else(|| parse_enum(&schema["enum"]))
    {
        let choices: Vec<String> = options.iter().map(|o| o.label.clone()).collect();
        let pick = recommended_index(&choices).or_else(|| default_option_index(&options, schema));
        FormField {
            key: key.to_owned(),
            other_key,
            is_required,
            skip_label: None,
            prompt: base_prompt,
            kind: FieldKind::SingleChoice(options),
            choices,
            pick,
        }
    } else {
        match schema["type"].as_str() {
            Some("boolean") => FormField {
                key: key.to_owned(),
                other_key,
                is_required,
                skip_label: None,
                prompt: base_prompt,
                kind: FieldKind::Boolean,
                choices: vec!["Yes".to_owned(), "No".to_owned()],
                pick: schema["default"].as_bool().map(|yes| usize::from(!yes)),
            },
            Some("integer") => FormField {
                key: key.to_owned(),
                other_key,
                is_required,
                skip_label: None,
                prompt: base_prompt,
                kind: FieldKind::Integer(parse_number_constraints(schema)),
                choices: vec![],
                pick: None,
            },
            Some("number") => FormField {
                key: key.to_owned(),
                other_key,
                is_required,
                skip_label: None,
                prompt: base_prompt,
                kind: FieldKind::Number(parse_number_constraints(schema)),
                choices: vec![],
                pick: None,
            },
            _ => FormField {
                key: key.to_owned(),
                other_key,
                is_required,
                skip_label: None,
                prompt: base_prompt,
                kind: FieldKind::Text(TextConstraints {
                    min_length: parse_usize(&schema["minLength"]),
                    max_length: parse_usize(&schema["maxLength"]),
                }),
                choices: vec![],
                pick: None,
            },
        }
    };
    if allow_skip
        && !field
            .choices
            .iter()
            .any(|choice| choice.eq_ignore_ascii_case("Skip"))
    {
        field.choices.push("Skip".to_owned());
        field.skip_label = Some("Skip".to_owned());
    }
    field
}

fn parse_usize(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|n| usize::try_from(n).ok())
}

fn parse_number_constraints(schema: &Value) -> NumberConstraints {
    NumberConstraints {
        minimum: schema["minimum"].as_f64(),
        maximum: schema["maximum"].as_f64(),
        exclusive_minimum: schema["exclusiveMinimum"].as_f64(),
        exclusive_maximum: schema["exclusiveMaximum"].as_f64(),
    }
}

fn validate_number(value: f64, constraints: &NumberConstraints) -> Result<(), AnswerError> {
    if let Some(min) = constraints.minimum
        && value < min
    {
        return Err(AnswerError::TooSmall(format!("at least {min}")));
    }
    if let Some(min) = constraints.exclusive_minimum
        && value <= min
    {
        return Err(AnswerError::TooSmall(format!("greater than {min}")));
    }
    if let Some(max) = constraints.maximum
        && value > max
    {
        return Err(AnswerError::TooLarge(format!("at most {max}")));
    }
    if let Some(max) = constraints.exclusive_maximum
        && value >= max
    {
        return Err(AnswerError::TooLarge(format!("less than {max}")));
    }
    Ok(())
}

fn validate_array_len(len: usize, constraints: &ArrayConstraints) -> Result<(), AnswerError> {
    if let Some(min) = constraints.min_items
        && len < min
    {
        return Err(AnswerError::TooFewChoices(min));
    }
    if let Some(max) = constraints.max_items
        && len > max
    {
        return Err(AnswerError::TooManyChoices(max));
    }
    Ok(())
}

fn non_empty_str(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn parse_options(value: &Value) -> Option<Vec<ChoiceOption>> {
    let entries = value.as_array()?;
    let options: Vec<ChoiceOption> = entries
        .iter()
        .filter_map(|entry| {
            let constant = entry.get("const")?.clone();
            let label = non_empty_str(&entry["title"])
                .map(str::to_owned)
                .unwrap_or_else(|| value_label(&constant));
            Some(ChoiceOption {
                value: constant,
                label,
            })
        })
        .collect();
    (!options.is_empty()).then_some(options)
}

fn parse_enum(value: &Value) -> Option<Vec<ChoiceOption>> {
    let entries = value.as_array()?;
    let options: Vec<ChoiceOption> = entries
        .iter()
        .map(|entry| ChoiceOption {
            value: entry.clone(),
            label: value_label(entry),
        })
        .collect();
    (!options.is_empty()).then_some(options)
}

fn value_label(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn recommended_index(choices: &[String]) -> Option<usize> {
    choices
        .iter()
        .position(|label| label.starts_with("(Recommended)") || label.ends_with("(Recommended)"))
}

fn default_option_index(options: &[ChoiceOption], schema: &Value) -> Option<usize> {
    let default = schema.get("default")?;
    options.iter().position(|option| &option.value == default)
}

fn match_option<'a>(options: &'a [ChoiceOption], answer: &str) -> Option<&'a ChoiceOption> {
    options
        .iter()
        .find(|option| option.label == answer)
        .or_else(|| {
            options
                .iter()
                .find(|option| value_label(&option.value) == answer)
        })
}

fn parse_bool(answer: &str) -> Option<bool> {
    match answer.to_ascii_lowercase().as_str() {
        "yes" | "true" | "y" | "1" => Some(true),
        "no" | "false" | "n" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_antigravity_ask_question_schema_and_encodes_choices_other_and_mixed() {
        let params = json!({
            "mode": "form",
            "message": "The agent has 2 questions.",
            "requestedSchema": {
                "type": "object",
                "properties": {
                    "q1": {
                        "type": "string",
                        "title": "Tea or Coffee?",
                        "oneOf": [
                            {"const": "1", "title": "(Recommended) Tea"},
                            {"const": "2", "title": "Coffee"}
                        ]
                    },
                    "q1_other": {
                        "type": "string",
                        "title": "Other",
                        "description": "Optional free-form answer to: Tea or Coffee?"
                    },
                    "q2": {
                        "type": "array",
                        "title": "Toppings?",
                        "items": {
                            "anyOf": [
                                {"const": "1", "title": "Milk"},
                                {"const": "2", "title": "Sugar"}
                            ]
                        }
                    },
                    "q2_other": {
                        "type": "string",
                        "title": "Other",
                        "description": "Optional free-form answer to: Toppings?"
                    }
                }
            }
        });

        let FormRequest::Form(fields) = parse_form_request(&params) else {
            panic!("expected form");
        };
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].key, "q1");
        assert_eq!(fields[0].other_key.as_deref(), Some("q1_other"));
        assert_eq!(fields[0].prompt, "Tea or Coffee?");
        assert_eq!(fields[0].choices, ["(Recommended) Tea", "Coffee"]);
        assert_eq!(fields[0].pick, Some(0));

        assert_eq!(fields[1].key, "q2");
        assert_eq!(fields[1].other_key.as_deref(), Some("q2_other"));
        assert!(fields[1].prompt.starts_with("Toppings?"));
        assert!(fields[1].prompt.contains("comma-separated"));
        assert_eq!(fields[1].choices, ["Milk", "Sugar"]);
        assert_eq!(fields[1].pick, None);

        let mut content = Map::new();
        fields[0]
            .record_answer("(Recommended) Tea", &mut content)
            .unwrap();
        fields[1]
            .record_answer("Milk, Sugar", &mut content)
            .unwrap();
        assert_eq!(
            accept_result(content),
            json!({"action": "accept", "content": {"q1": "1", "q2": ["1", "2"]}})
        );

        let mut mixed = Map::new();
        fields[1]
            .record_answer("Milk, oat milk", &mut mixed)
            .unwrap();
        assert_eq!(
            accept_result(mixed),
            json!({"action": "accept", "content": {"q2": ["1"], "q2_other": "oat milk"}})
        );

        let mut custom = Map::new();
        fields[0]
            .record_answer("Matcha latte", &mut custom)
            .unwrap();
        fields[1]
            .record_answer("Oat milk and honey", &mut custom)
            .unwrap();
        assert_eq!(
            accept_result(custom),
            json!({"action": "accept", "content": {"q1_other": "Matcha latte", "q2_other": "Oat milk and honey"}})
        );
    }

    #[test]
    fn orders_numeric_question_keys_past_nine() {
        let mut properties = Map::new();
        for index in [10, 2, 1] {
            properties.insert(
                format!("q{index}"),
                json!({"type": "string", "title": format!("Question {index}")}),
            );
        }
        let params = json!({
            "mode": "form",
            "requestedSchema": {"type": "object", "properties": properties}
        });
        let FormRequest::Form(fields) = parse_form_request(&params) else {
            panic!("expected form");
        };
        let keys: Vec<&str> = fields.iter().map(|field| field.key.as_str()).collect();
        assert_eq!(keys, ["q1", "q2", "q10"]);
    }

    #[test]
    fn rejects_schema_invalid_inputs_and_respects_required_fields() {
        assert_eq!(
            parse_form_request(&json!({"mode": "url", "url": "https://example.com"})),
            FormRequest::UnsupportedMode
        );
        assert_eq!(
            parse_form_request(
                &json!({"mode": "form", "requestedSchema": {"type": "object", "properties": {}}})
            ),
            FormRequest::Decline
        );

        let params = json!({
            "mode": "form",
            "requestedSchema": {
                "type": "object",
                "required": ["confirm", "count", "env"],
                "properties": {
                    "confirm": {"type": "boolean", "title": "Proceed?", "default": true},
                    "count": {"type": "integer", "title": "Replicas"},
                    "env": {"type": "string", "title": "Environment", "enum": ["dev", "prod"], "default": "prod"},
                    "env_other": {"type": "string", "title": "Other"},
                    "note": {"type": "string", "title": "Optional note"}
                }
            }
        });
        let FormRequest::Form(fields) = parse_form_request(&params) else {
            panic!("expected form");
        };
        let by_key = |key: &str| fields.iter().find(|f| f.key == key).unwrap();

        let mut invalid = Map::new();
        assert_eq!(
            by_key("confirm").record_answer("maybe", &mut invalid),
            Err(AnswerError::InvalidBoolean)
        );
        assert_eq!(
            by_key("count").record_answer("three", &mut invalid),
            Err(AnswerError::InvalidInteger)
        );
        assert_eq!(
            by_key("env").record_answer("staging", &mut invalid),
            Err(AnswerError::InvalidChoice)
        );
        assert!(invalid.is_empty());

        let mut content = Map::new();
        by_key("confirm")
            .record_answer("Yes", &mut content)
            .unwrap();
        by_key("count").record_answer("3", &mut content).unwrap();
        by_key("env").record_answer("prod", &mut content).unwrap();
        assert_eq!(by_key("note").choices, ["Skip"]);
        by_key("note").record_answer("Skip", &mut content).unwrap();
        assert_eq!(
            content,
            serde_json::from_value::<Map<String, Value>>(
                json!({"confirm": true, "count": 3, "env": "prod"})
            )
            .unwrap()
        );
    }

    #[test]
    fn enforces_scalar_and_array_schema_constraints() {
        let params = json!({
            "mode": "form",
            "requestedSchema": {
                "type": "object",
                "required": ["name", "retries", "ratio", "tags"],
                "properties": {
                    "name": {"type": "string", "title": "Name", "minLength": 2, "maxLength": 5},
                    "retries": {"type": "integer", "title": "Retries", "minimum": 1, "maximum": 10},
                    "ratio": {"type": "number", "title": "Ratio", "exclusiveMinimum": 0.0, "exclusiveMaximum": 1.0},
                    "tags": {
                        "type": "array",
                        "title": "Tags",
                        "minItems": 2,
                        "maxItems": 2,
                        "uniqueItems": true,
                        "items": {"enum": ["a", "b", "c"]}
                    }
                }
            }
        });
        let FormRequest::Form(fields) = parse_form_request(&params) else {
            panic!("expected form");
        };
        let by_key = |key: &str| fields.iter().find(|f| f.key == key).unwrap();
        let mut out = Map::new();

        assert_eq!(
            by_key("name").record_answer("a", &mut out),
            Err(AnswerError::TooShort(2))
        );
        assert_eq!(
            by_key("name").record_answer("abcdef", &mut out),
            Err(AnswerError::TooLong(5))
        );
        assert!(matches!(
            by_key("retries").record_answer("0", &mut out),
            Err(AnswerError::TooSmall(_))
        ));
        assert!(matches!(
            by_key("retries").record_answer("11", &mut out),
            Err(AnswerError::TooLarge(_))
        ));
        assert!(matches!(
            by_key("ratio").record_answer("0", &mut out),
            Err(AnswerError::TooSmall(_))
        ));
        assert!(matches!(
            by_key("ratio").record_answer("1", &mut out),
            Err(AnswerError::TooLarge(_))
        ));
        assert_eq!(
            by_key("tags").record_answer("a", &mut out),
            Err(AnswerError::TooFewChoices(2))
        );
        assert_eq!(
            by_key("tags").record_answer("a, a", &mut out),
            Err(AnswerError::TooFewChoices(2))
        );
        assert_eq!(
            by_key("tags").record_answer("a, b, c", &mut out),
            Err(AnswerError::TooManyChoices(2))
        );
        assert!(out.is_empty());

        by_key("name").record_answer("app", &mut out).unwrap();
        by_key("retries").record_answer("1", &mut out).unwrap();
        by_key("ratio").record_answer("0.5", &mut out).unwrap();
        by_key("tags").record_answer("a, b", &mut out).unwrap();
        assert_eq!(
            out,
            serde_json::from_value::<Map<String, Value>>(
                json!({"name": "app", "retries": 1, "ratio": 0.5, "tags": ["a", "b"]})
            )
            .unwrap()
        );
    }

    #[test]
    fn form_state_retries_invalid_answers_preserves_prior_answers_and_completes() {
        let params = json!({
            "mode": "form",
            "requestedSchema": {
                "type": "object",
                "required": ["q1", "q2"],
                "properties": {
                    "q1": {"type": "boolean", "title": "Continue?"},
                    "q2": {"type": "integer", "title": "Count"}
                }
            }
        });
        let FormRequest::Form(fields) = parse_form_request(&params) else {
            panic!("expected form");
        };
        let mut form = FormState::new(fields);
        assert!(!form.is_empty());

        let first = form.current_asked(QuestionId::made_at(1)).unwrap();
        assert!(matches!(
            first,
            EventKind::Asked { ref question, .. } if question == "Continue?"
        ));

        assert_eq!(form.answer("yes"), FormStep::Next);
        assert_eq!(
            form.answer("not-a-number"),
            FormStep::Retry(AnswerError::InvalidInteger)
        );
        let retry = form.current_asked(QuestionId::made_at(2)).unwrap();
        assert!(matches!(
            retry,
            EventKind::Asked { ref question, .. }
                if question == "Count (answer must be a whole number)"
        ));

        let FormStep::Complete(content) = form.answer("42") else {
            panic!("expected completion");
        };
        assert!(form.is_empty());
        assert_eq!(form.current_asked(QuestionId::made_at(3)), None);
        assert_eq!(
            accept_result(content),
            json!({"action": "accept", "content": {"q1": true, "q2": 42}})
        );
    }
}
