use axum::{
    body::Body,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use meh_daemon_common::{
    git_request::{GitRequest, forward_response, request_headers},
    http_response::text_response,
    mcp::{Refusal, gateway_lost, gateway_reply},
    service_request::ServiceRequest,
};
use meh_gateway::{
    AgentGateway, Gateway, agent_file, ask_connector, enclosed, github, hand_on_stream,
    join_tunnel, proxy_service_request,
};
use meh_link::{
    api::{
        ErrorCode, Problem,
        agents::{AgentFile, AskForAgent},
        command_proxy::FROM_THE_SERVICE,
        files::GetEnclosed,
        gateway_migration::DATABASE,
        mcp::{AskConnector, ConnectorReply},
    },
    client::{Client, ClientError},
    rpc::{RpcError, RpcErrorKind},
    tunnel::Tunnel,
};
use serde_json::{Value, json};
use std::future::pending;

const REQUEST_ID: u64 = 1;
pub const GATEWAY_IS_OLDER: &str = "your gateway has to update first";

pub struct DownloadError {
    pub message: String,
    pub retryable: bool,
}

#[derive(Clone)]
pub enum GatewayClient {
    Local(Gateway),
    Remote(Client),
}

fn log_broken_stream(sent: Result<reqwest::Response, ClientError>) {
    if let Err(error) = sent {
        tracing::warn!("exception.message" = %error, "a stream broke off");
    }
}

impl GatewayClient {
    pub async fn can_proxy(&self, repository: &str) -> bool {
        match self {
            Self::Local(gateway) => github::carries(gateway, gateway.id(), repository),
            Self::Remote(client) => {
                let asked = client.get(&format!("/link/git/{repository}")).await;
                asked.unwrap_or_default()
            }
        }
    }

    pub async fn download_skills(&self, sum: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Local(gateway) => gateway
                .own_skills(sum)
                .await
                .map_err(|error| error.to_string()),
            Self::Remote(client) => {
                let sent = client.bytes(&format!("/link/skills/{sum}")).await;
                sent.map_err(|error| error.to_string())
            }
        }
    }

    pub async fn download_extension(&self, mark: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Local(gateway) => gateway
                .own_extension(mark)
                .await
                .map_err(|error| error.to_string()),
            Self::Remote(client) => {
                let sent = client.bytes(&format!("/link/extensions/{mark}")).await;
                sent.map_err(|error| error.to_string())
            }
        }
    }

    pub async fn agent_file(&self, asked: AskForAgent) -> Result<AgentFile, String> {
        match self {
            Self::Local(gateway) => {
                let file = agent_file(gateway, asked).await;
                file.map_err(|error| error.to_string())
            }
            Self::Remote(client) => match client.get(&asked.path()).await {
                Err(ClientError::Refused {
                    code: ErrorCode::UnknownRequest,
                    ..
                }) => Err(GATEWAY_IS_OLDER.to_owned()),
                answer => answer.map_err(|error| error.to_string()),
            },
        }
    }

    pub async fn download_database(&self) -> Result<Body, String> {
        match self {
            Self::Local(_) => Err("this device is the gateway already".to_owned()),
            Self::Remote(client) => {
                let sent = client.download(DATABASE).await;
                let sent = sent.map_err(|error| error.to_string())?;
                Ok(Body::from_stream(sent.bytes_stream()))
            }
        }
    }

    pub async fn download_build(&self, sum: &str) -> Result<reqwest::Response, DownloadError> {
        let is_hex_sum = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
        if !is_hex_sum {
            return Err(DownloadError {
                message: "invalid build checksum".to_owned(),
                retryable: false,
            });
        }
        match self {
            Self::Local(_) => Err(DownloadError {
                message: "this device is the gateway already".to_owned(),
                retryable: false,
            }),
            Self::Remote(client) => client
                .download(&format!("/link/builds/{sum}"))
                .await
                .map_err(|error| DownloadError {
                    retryable: error.is_no_answer(),
                    message: error.to_string(),
                }),
        }
    }

    pub async fn call_connector(
        &self,
        asked: AskConnector,
        method: &str,
        params: Value,
    ) -> Result<ConnectorReply, Refusal> {
        let is_a_call = method == "tools/call";
        let client = match self {
            Self::Local(gateway) => {
                return ask_connector(gateway, gateway.id(), asked, method, params).await;
            }
            Self::Remote(client) => client,
        };
        let message =
            json!({"jsonrpc": "2.0", "id": REQUEST_ID, "method": method, "params": params});
        let path = asked.path();
        let sent = client.message(&path, message.to_string().into_bytes());
        match sent.await {
            Ok(response) => gateway_reply(response, REQUEST_ID, is_a_call).await,
            Err(ClientError::Lost) => Err(gateway_lost(is_a_call)),
            Err(ClientError::Refused {
                code: ErrorCode::UnknownRequest,
                ..
            }) => Err(GATEWAY_IS_OLDER.into()),
            Err(error) => Err(error.to_string().into()),
        }
    }

    pub async fn forward_stream(&self, to: &str, body: Body) {
        match self {
            Self::Local(gateway) => hand_on_stream(gateway, gateway.id(), to, body).await,
            Self::Remote(client) => {
                let body = reqwest::Body::wrap_stream(body.into_data_stream());
                let path = format!("/link/streams/{to}");
                let sent = client.carry(Method::POST, &path, HeaderMap::new(), body);
                log_broken_stream(sent.await);
            }
        }
    }

    pub async fn forward_live_stream(&self, to: &str, body: Body) {
        match self {
            Self::Local(gateway) => hand_on_stream(gateway, gateway.id(), to, body).await,
            Self::Remote(client) => {
                let body = reqwest::Body::wrap_stream(body.into_data_stream());
                log_broken_stream(
                    client
                        .carry_live(&format!("/link/streams/{to}"), body)
                        .await,
                );
            }
        }
    }

    pub async fn join_tunnel(&self, to: &str) -> Result<Tunnel, String> {
        match self {
            Self::Local(gateway) => {
                let (begun, outgoing) = Tunnel::begin();
                let (sends, never) = (Body::from_stream(outgoing), Box::pin(pending()));
                let hears = join_tunnel(gateway, gateway.id(), to, sends, never).await;
                let hears = hears.map_err(|error| error.to_string())?;
                Ok(begun.open(hears.into_data_stream()))
            }
            Self::Remote(client) => {
                let joined = client.join_tunnel(to).await;
                joined.map_err(|error| error.to_string())
            }
        }
    }

    pub async fn download_attachment(&self, asked: GetEnclosed) -> Result<Body, DownloadError> {
        match self {
            Self::Local(gateway) => {
                let sent = enclosed(&AgentGateway::new(gateway.clone(), gateway.id()), asked).await;
                sent.map(|(_, body)| body).map_err(|error| {
                    let failure = RpcError::from(error);
                    let kinds = [RpcErrorKind::Unreachable, RpcErrorKind::TimedOut];
                    let retryable = kinds.contains(&failure.kind);
                    let message = failure.words;
                    DownloadError { message, retryable }
                })
            }
            Self::Remote(client) => {
                let coming = client.coming(&asked.path()).await;
                let coming = coming.map_err(|error| DownloadError {
                    retryable: error.is_no_answer(),
                    message: error.to_string(),
                })?;
                let bytes = coming.into_response().bytes_stream();
                Ok(Body::from_stream(bytes))
            }
        }
    }

    pub async fn send_to_service(&self, request: ServiceRequest) -> Response {
        let client = match self {
            Self::Local(gateway) => {
                return proxy_service_request(gateway.clone(), gateway.id(), None, request).await;
            }
            Self::Remote(client) => client,
        };
        let ServiceRequest {
            target,
            method,
            headers,
            body,
        } = request;
        let has_a_body = !axum::body::HttpBody::is_end_stream(&body);
        let body = match has_a_body {
            true => reqwest::Body::wrap_stream(body.into_data_stream()),
            false => reqwest::Body::default(),
        };
        let carried = client.carry(method, &target.path(), headers, body).await;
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
                text_response(status, error_message(&words))
            }
            Err(error) => text_response(StatusCode::BAD_GATEWAY, error.to_string()),
        }
    }

    pub async fn proxy_git(&self, request: GitRequest) -> Response {
        let failed = |error: String| text_response(StatusCode::BAD_GATEWAY, error);
        match self {
            Self::Local(gateway) => {
                let carried = github::carry(gateway.clone(), gateway.id(), None, request).await;
                carried.unwrap_or_else(|error| failed(error.to_string()))
            }
            Self::Remote(client) => {
                let path = format!(
                    "/link/git/{}/{}",
                    request.repository,
                    request.path_and_query()
                );
                let body = reqwest::Body::wrap_stream(request.body.into_data_stream());
                let headers = request_headers(&request.headers);
                let carried = client.carry(request.method, &path, headers, body).await;
                carried.map_or_else(|error| failed(error.to_string()), forward_response)
            }
        }
    }
}

fn error_message(words: &str) -> String {
    match serde_json::from_str::<Problem>(words) {
        Ok(Problem {
            code: Some(ErrorCode::UnknownRequest),
            ..
        }) => GATEWAY_IS_OLDER.to_owned(),
        Ok(problem) => problem.error,
        Err(_) => words.trim().to_owned(),
    }
}
