use super::{
    mind::{Does, Mind},
    network::{Asked, listen, thinks_if_told_to},
};
use axum::{
    Json, Router,
    extract::State,
    http::{
        HeaderMap, StatusCode, Uri,
        header::{AUTHORIZATION, CONTENT_TYPE},
    },
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

pub struct Account {
    pub key: String,
    pub is_out: bool,
    pub models: Value,
    pub refused: Vec<String>,
    heard: Vec<Asked>,
}

type Its = (Arc<Mutex<Account>>, Mind);

pub struct PretendOpenai {
    pub url: String,
    pub account: Arc<Mutex<Account>>,
}

impl PretendOpenai {
    pub async fn with(mind: Mind) -> Self {
        let account = Arc::new(Mutex::new(Account {
            key: "made-up".to_owned(),
            is_out: false,
            models: json!({"models": [], "data": []}),
            refused: vec![],
            heard: vec![],
        }));
        let app = Router::new()
            .route("/v1/responses", post(respond))
            .route("/v1/models", get(list))
            .with_state((account.clone(), mind));
        let (listener, address) = listen().await;
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self {
            url: format!("http://{address}/v1"),
            account,
        }
    }

    pub fn heard(&self) -> Vec<Asked> {
        std::mem::take(&mut self.account.lock().unwrap().heard)
    }

    pub fn conversations(&self) -> Vec<String> {
        let account = self.account.lock().unwrap();
        let heard = account.heard.iter();
        heard
            .map(|asked| asked.request["input"].to_string())
            .collect()
    }
}

async fn list(State((account, _)): State<Its>) -> Json<Value> {
    Json(account.lock().unwrap().models.clone())
}

async fn respond(
    State((account, mind)): State<Its>,
    uri: Uri,
    headers: HeaderMap,
    Json(request): Json<Value>,
) -> Response {
    let key = headers.get(AUTHORIZATION).and_then(|key| key.to_str().ok());
    let paid_with = key.unwrap_or_default().to_owned();
    {
        let mut account = account.lock().unwrap();
        if paid_with != format!("Bearer {}", account.key) {
            account.refused.push(paid_with);
            return StatusCode::UNAUTHORIZED.into_response();
        }
        if account.is_out {
            let error = json!({"error": {"code": "subscription_sharing_usage_limit_exceeded",
                "message": "Usage limit exceeded.", "param": null, "type": "invalid_request_error"}});
            return (StatusCode::TOO_MANY_REQUESTS, Json(error)).into_response();
        }
        account.heard.push(Asked {
            path: uri.path().to_owned(),
            paid_with,
            team: None,
            request: request.clone(),
        });
    }
    thinks_if_told_to(&request["input"]).await;
    let said = match mind.does(&request) {
        Does::Uses(name, input) => {
            let (server, name) = match name.rsplit_once("__") {
                Some((server, name)) => (Some(server), name),
                None => (None, &*name),
            };
            json!({"type": "function_call", "id": "f",
                "call_id": format!("call_{}", rand::random::<u32>()), "namespace": server,
                "name": name, "arguments": input.to_string()})
        }
        Does::Says(said) => json!({"type": "message", "role": "assistant", "id": "m",
            "content": [{"type": "output_text", "text": said}]}),
    };
    let usage = json!({"input_tokens": 100, "input_tokens_details": {"cached_tokens": 40},
        "output_tokens": 7, "output_tokens_details": {"reasoning_tokens": 0}, "total_tokens": 107});
    let events = [
        json!({"type": "response.created", "response": {"id": "r"}}),
        json!({"type": "response.output_item.done", "output_index": 0, "item": said}),
        json!({"type": "response.completed", "response": {"id": "r", "usage": usage}}),
    ];
    let line = |event: &Value| {
        let kind = event["type"].as_str().unwrap();
        format!("event: {kind}\ndata: {event}\n\n")
    };
    let body: String = events.iter().map(line).collect();
    ([(CONTENT_TYPE, "text/event-stream")], body).into_response()
}
