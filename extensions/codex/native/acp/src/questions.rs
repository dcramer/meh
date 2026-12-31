use agent_client_protocol_schema::v2::{
    AgentRequest, CancelRequestNotification, ClientResponse, CreateElicitationRequest,
    ElicitationAction, ElicitationContentValue, ElicitationFormMode, ElicitationMode,
    ElicitationPropertySchema, ElicitationSchema, ElicitationSessionScope, EnumOption, Error,
    RequestId, StringPropertySchema,
};
use meh_acp_client::Message;
use meh_acp_extensions::{AgentQuestion, MetaExtension};
use meh_harness::elicitation::{FormRequest, parse_form_request};
use serde_json::{Map, Value, json};

const ANSWER: &str = "answer";
const OTHER: &str = "answer_other";
const RECOMMENDED: &str = "(Recommended)";

struct Asked {
    request: Value,
    is_form: bool,
    waits_for: Vec<(i64, String)>,
    answers: Map<String, Value>,
}

#[derive(Default)]
pub struct Questions {
    session: String,
    last_id: i64,
    asked: Vec<Asked>,
    replied: Vec<(Value, bool)>,
}

pub struct Reply {
    pub request: Value,
    pub result: Value,
}

impl Questions {
    pub fn new(session: &str) -> Self {
        Self {
            session: session.to_owned(),
            ..Self::default()
        }
    }

    pub fn has_replied(&self) -> bool {
        !self.replied.is_empty() && !self.is_half_answered()
    }

    fn is_half_answered(&self) -> bool {
        self.asked.iter().any(|asked| !asked.answers.is_empty())
    }

    pub fn is_open(&self) -> bool {
        !self.asked.is_empty() || !self.replied.is_empty()
    }

    fn elicits(
        &mut self,
        schema: ElicitationSchema,
        message: &str,
    ) -> (i64, CreateElicitationRequest) {
        self.last_id += 1;
        let scope = ElicitationSessionScope::new(self.session.clone());
        let mode = ElicitationMode::Form(ElicitationFormMode::new(scope, schema));
        (
            self.last_id,
            CreateElicitationRequest::new(mode, message.to_owned()),
        )
    }

    pub fn form(
        &mut self,
        request: Value,
        params: &Value,
        is_active: bool,
    ) -> Result<Message, Box<Reply>> {
        let action = match parse_form_request(params) {
            FormRequest::Form(_) if is_active => None,
            FormRequest::Form(_) => Some("cancel"),
            _ => Some("decline"),
        };
        let schema = action.is_none().then(|| to_schema(params)).flatten();
        let Some(schema) = schema else {
            let action = action.unwrap_or("decline");
            let result = form_result(action, Value::Null);
            return Err(Box::new(Reply { request, result }));
        };
        let (id, form) = self.elicits(schema, text_of(params, "message"));
        self.asked.push(Asked {
            request,
            is_form: true,
            waits_for: vec![(id, String::new())],
            answers: Map::new(),
        });
        Ok(to_message(id, form))
    }

    pub fn user_input(&mut self, request: Value, questions: &[Value]) -> Vec<Message> {
        let (mut waits_for, mut messages) = (vec![], vec![]);
        for question in questions {
            let options = question["options"].as_array().into_iter().flatten();
            let choices = options.filter_map(|option| option["label"].as_str());
            let text = text_of(question, "question");
            let (id, asked) = self.elicits(one_question(text, choices, None), text);
            messages.push(to_message(
                id,
                asked.meta(AgentQuestion { waits: true }.to_meta()),
            ));
            waits_for.push((id, text_of(question, "id").to_owned()));
        }
        self.asked.push(Asked {
            request,
            is_form: false,
            waits_for,
            answers: Map::new(),
        });
        messages
    }

    pub fn without_waiting(&mut self, question: &str, choices: &[String]) -> Message {
        let choices = choices.iter().map(String::as_str);
        let first = choices.clone().next().map(str::to_owned);
        let (id, asked) = self.elicits(one_question(question, choices, first), question);
        to_message(id, asked.meta(AgentQuestion { waits: false }.to_meta()))
    }

    pub fn answered(&mut self, id: i64, result: Result<ClientResponse, Error>) -> Option<Reply> {
        let is_its = |asked: &Asked| asked.waits_for.iter().any(|(its, _)| *its == id);
        let at = self.asked.iter().position(is_its)?;
        let Ok(ClientResponse::CreateElicitationResponse(response)) = result else {
            self.asked.remove(at);
            return None;
        };
        let action = response.action;
        let result = if self.asked[at].is_form {
            match action {
                ElicitationAction::Accept(accepted) => {
                    form_result("accept", json!(accepted.content))
                }
                ElicitationAction::Decline => form_result("decline", Value::Null),
                _ => form_result("cancel", Value::Null),
            }
        } else {
            let asked = &mut self.asked[at];
            let its = asked.waits_for.iter().position(|(its, _)| *its == id)?;
            let (_, name) = asked.waits_for.remove(its);
            let text = answer_of(action);
            asked.answers.insert(name, json!({"answers": [text]}));
            if !asked.waits_for.is_empty() {
                return None;
            }
            json!({"answers": asked.answers})
        };
        let asked = self.asked.remove(at);
        self.replied.push((asked.request.clone(), asked.is_form));
        Some(Reply {
            request: asked.request,
            result,
        })
    }

    pub fn was_not_replied(&mut self, request: &Value) {
        self.replied.retain(|(its, _)| its != request);
    }

    pub fn resolved(&mut self, request: &Value) -> (Vec<Message>, bool) {
        let its = self.asked.extract_if(.., |asked| asked.request == *request);
        let cancelled = its.flat_map(cancels).collect();
        let had = self.replied.len();
        self.was_not_replied(request);
        (cancelled, self.has_confirmed(had))
    }

    pub fn took_user_input(&mut self) -> bool {
        let had = self.replied.len();
        self.replied.retain(|(_, is_form)| *is_form);
        self.has_confirmed(had)
    }

    fn has_confirmed(&self, had: usize) -> bool {
        had > 0 && self.replied.is_empty() && !self.is_half_answered()
    }

    pub fn cancel_forms(&mut self) -> (Vec<Message>, Vec<Reply>) {
        let (mut messages, mut replies) = (vec![], vec![]);
        let forms = self.asked.extract_if(.., |asked| asked.is_form);
        for form in forms.collect::<Vec<_>>().into_iter().rev() {
            replies.push(cancels_form(&form));
            messages.extend(cancels(form));
        }
        replies.reverse();
        (messages, replies)
    }

    pub fn ends(&mut self) -> (Vec<Message>, Vec<Reply>) {
        let asked = std::mem::take(&mut self.asked);
        let mut messages = vec![];
        let mut replies = vec![];
        for asked in asked.into_iter().rev() {
            if asked.is_form {
                replies.push(cancels_form(&asked));
            }
            messages.extend(cancels(asked));
        }
        replies.reverse();
        self.replied.clear();
        (messages, replies)
    }
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn to_message(id: i64, request: CreateElicitationRequest) -> Message {
    Message::Request {
        id: RequestId::Number(id),
        request: Box::new(AgentRequest::CreateElicitationRequest(Box::new(request))),
    }
}

fn cancels(asked: Asked) -> Vec<Message> {
    let ids = asked.waits_for.into_iter().map(|(id, _)| id);
    let cancel = |id| CancelRequestNotification::new(RequestId::Number(id));
    ids.rev().map(|id| Message::Cancel(cancel(id))).collect()
}

fn cancels_form(asked: &Asked) -> Reply {
    Reply {
        request: asked.request.clone(),
        result: form_result("cancel", Value::Null),
    }
}

fn form_result(action: &str, content: Value) -> Value {
    json!({"action": action, "content": content, "_meta": null})
}

fn answer_of(action: ElicitationAction) -> String {
    let ElicitationAction::Accept(accepted) = action else {
        return String::new();
    };
    let mut content = accepted.content.unwrap_or_default();
    let text = content.swap_remove(ANSWER);
    match text.or_else(|| content.swap_remove(OTHER)) {
        Some(ElicitationContentValue::String(text)) => text,
        _ => String::new(),
    }
}

fn one_question<'a>(
    question: &str,
    choices: impl Iterator<Item = &'a str>,
    pick: Option<String>,
) -> ElicitationSchema {
    let choices: Vec<_> = choices.map(|label| EnumOption::new(label, label)).collect();
    let answer = StringPropertySchema::new().title(question.to_owned());
    if choices.is_empty() {
        return ElicitationSchema::new().property(ANSWER, answer, false);
    }
    let recommended = |choice: &&EnumOption| choice.value.ends_with(RECOMMENDED);
    let recommended = choices.iter().find(recommended);
    let pick = pick.or_else(|| recommended.map(|choice| choice.value.clone()));
    let answer = answer.one_of(choices).default_value(pick);
    ElicitationSchema::new()
        .property(ANSWER, answer, false)
        .property(OTHER, StringPropertySchema::new(), false)
}

fn to_schema(params: &Value) -> Option<ElicitationSchema> {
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
    if part.is_object() && part["type"].is_null() {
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
