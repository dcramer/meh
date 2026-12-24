use crate::{
    gateway::{
        Gateway, agent_file, ask_connector, enclosed, github, go_through_door, hand_on_stream,
    },
    mcp::{Answer, answer_of_the_gateway, gateway_lost},
    passage::{Errand, back, there},
};
use axum::{
    body::Body,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        ErrorCode, Problem,
        agents::{AgentFile, AskForAgent},
        door::{AskThroughDoor, FROM_THE_SERVICE},
        files::{About, GetEnclosed},
        mcp::AskConnector,
        moving::DATABASE,
    },
    client::{Client, ClientError},
};
use serde_json::{Value, json};

const ONLY: u64 = 1;
const GATEWAY_IS_OLDER: &str = "your gateway has to update first";

pub fn said(status: StatusCode, words: impl Into<String>) -> Response {
    (status, format!("{}\n", words.into())).into_response()
}

pub struct ThroughDoor {
    pub asked: AskThroughDoor,
    pub method: Method,
    pub headers: HeaderMap,
    pub body: Body,
}

pub struct NotSent {
    pub why: String,
    pub may_work_later: bool,
}

#[derive(Clone)]
pub enum Way {
    Here(Gateway),
    There(Client),
}

fn broke_off(sent: Result<reqwest::Response, ClientError>) {
    if let Err(error) = sent {
        tracing::warn!("exception.message" = %error, "a stream broke off");
    }
}

impl Way {
    pub async fn carries(&self, repository: &str) -> bool {
        match self {
            Self::Here(gateway) => github::carries(gateway, gateway.id(), repository),
            Self::There(client) => {
                let asked = client.get(&format!("/link/git/{repository}")).await;
                asked.unwrap_or_default()
            }
        }
    }

    pub async fn skills(&self, sum: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Here(gateway) => gateway
                .own_skills(sum)
                .await
                .map_err(|error| error.to_string()),
            Self::There(client) => {
                let sent = client.bytes(&format!("/link/skills/{sum}")).await;
                sent.map(|(_, pack)| pack)
                    .map_err(|error| error.to_string())
            }
        }
    }

    pub async fn agent(&self, asked: AskForAgent) -> Result<AgentFile, String> {
        match self {
            Self::Here(gateway) => {
                let file = agent_file(gateway, asked).await;
                file.map_err(|error| error.to_string())
            }
            Self::There(client) => match client.get(&asked.path()).await {
                Err(ClientError::Refused {
                    code: ErrorCode::UnknownRequest,
                    ..
                }) => Err(GATEWAY_IS_OLDER.to_owned()),
                answer => answer.map_err(|error| error.to_string()),
            },
        }
    }

    pub async fn database(&self) -> Result<Body, String> {
        match self {
            Self::Here(_) => Err("this device is the gateway already".to_owned()),
            Self::There(client) => {
                let sent = client.download(DATABASE).await;
                let sent = sent.map_err(|error| error.to_string())?;
                Ok(Body::from_stream(sent.bytes_stream()))
            }
        }
    }

    pub async fn connector(&self, asked: AskConnector, method: &str, params: Value) -> Answer {
        let is_a_call = method == "tools/call";
        let client = match self {
            Self::Here(gateway) => {
                return ask_connector(gateway, gateway.id(), asked, method, params).await;
            }
            Self::There(client) => client,
        };
        let message = json!({"jsonrpc": "2.0", "id": ONLY, "method": method, "params": params});
        let path = asked.path();
        let sent = client.message(&path, message.to_string().into_bytes());
        match sent.await {
            Ok(response) => answer_of_the_gateway(response, ONLY, is_a_call).await,
            Err(ClientError::Lost) => Err(gateway_lost(is_a_call)),
            Err(ClientError::Refused {
                code: ErrorCode::UnknownRequest,
                ..
            }) => Err(GATEWAY_IS_OLDER.into()),
            Err(error) => Err(error.to_string().into()),
        }
    }

    pub async fn hand_on(&self, to: &str, body: Body) {
        match self {
            Self::Here(gateway) => hand_on_stream(gateway, gateway.id(), to, body).await,
            Self::There(client) => {
                let body = reqwest::Body::wrap_stream(body.into_data_stream());
                let path = format!("/link/streams/{to}");
                let sent = client.carry(Method::POST, &path, HeaderMap::new(), body);
                broke_off(sent.await);
            }
        }
    }

    pub async fn hand_on_live(&self, to: &str, body: Body) {
        match self {
            Self::Here(gateway) => hand_on_stream(gateway, gateway.id(), to, body).await,
            Self::There(client) => {
                let body = reqwest::Body::wrap_stream(body.into_data_stream());
                broke_off(
                    client
                        .carry_live(&format!("/link/streams/{to}"), body)
                        .await,
                );
            }
        }
    }

    pub async fn enclosed(&self, asked: GetEnclosed) -> Result<(About, Body), NotSent> {
        match self {
            Self::Here(gateway) => {
                let sent = enclosed(gateway, gateway.id(), asked).await;
                sent.map_err(|error| {
                    let failure = Failure::from(error);
                    let kinds = [FailureKind::Unreachable, FailureKind::TimedOut];
                    let may_work_later = kinds.contains(&failure.kind);
                    let why = failure.words;
                    NotSent {
                        why,
                        may_work_later,
                    }
                })
            }
            Self::There(client) => {
                let coming = client.coming(&asked.path()).await;
                let coming = coming.map_err(|error| NotSent {
                    may_work_later: error.is_no_answer(),
                    why: error.to_string(),
                })?;
                let about = coming.about.clone();
                let bytes = coming.into_response().bytes_stream();
                Ok((about, Body::from_stream(bytes)))
            }
        }
    }

    pub async fn through_door(&self, errand: ThroughDoor) -> Response {
        let ThroughDoor {
            asked,
            method,
            headers,
            body,
        } = errand;
        let client = match self {
            Self::Here(gateway) => {
                let errand = ThroughDoor {
                    asked,
                    method,
                    headers,
                    body,
                };
                return go_through_door(gateway.clone(), gateway.id(), None, errand).await;
            }
            Self::There(client) => client,
        };
        let has_a_body = !axum::body::HttpBody::is_end_stream(&body);
        let body = match has_a_body {
            true => reqwest::Body::wrap_stream(body.into_data_stream()),
            false => reqwest::Body::default(),
        };
        let carried = client.carry(method, &asked.path(), headers, body).await;
        match carried {
            Ok(answer) if answer.headers().contains_key(FROM_THE_SERVICE) => {
                let (status, headers) = (answer.status(), answer.headers().clone());
                let body = Body::from_stream(answer.bytes_stream());
                (status, headers, body).into_response()
            }
            Ok(answer) => {
                let status = match answer.status() {
                    StatusCode::FORBIDDEN => StatusCode::FORBIDDEN,
                    _ => StatusCode::BAD_GATEWAY,
                };
                let words = answer.text().await.unwrap_or_default();
                said(status, whats_wrong(&words))
            }
            Err(error) => said(StatusCode::BAD_GATEWAY, error.to_string()),
        }
    }

    pub async fn carry(&self, errand: Errand) -> Response {
        let failed = |error: String| said(StatusCode::BAD_GATEWAY, error);
        match self {
            Self::Here(gateway) => {
                let carried = github::carry(gateway.clone(), gateway.id(), None, errand).await;
                carried.unwrap_or_else(|error| failed(error.to_string()))
            }
            Self::There(client) => {
                let path = format!("/link/git/{}/{}", errand.repository, errand.path());
                let body = reqwest::Body::wrap_stream(errand.body.into_data_stream());
                let headers = there(&errand.headers);
                let carried = client.carry(errand.method, &path, headers, body).await;
                carried.map_or_else(|error| failed(error.to_string()), back)
            }
        }
    }
}

fn whats_wrong(words: &str) -> String {
    match serde_json::from_str::<Problem>(words) {
        Ok(Problem {
            code: Some(ErrorCode::UnknownRequest),
            ..
        }) => GATEWAY_IS_OLDER.to_owned(),
        Ok(problem) => problem.error,
        Err(_) => words.trim().to_owned(),
    }
}
