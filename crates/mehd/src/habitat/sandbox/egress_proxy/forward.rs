use super::{IDLE_TIMEOUT, ProxyState, Target};
use crate::commands::proxy::HOP_BY_HOP;
use axum::{
    body::Body,
    http::{
        HeaderMap, Request, StatusCode, Uri,
        header::{CONNECTION, TE, TRAILER, UPGRADE},
    },
    response::Response,
};
use hyper::{
    body::Incoming,
    client::conn::http1::{SendRequest, handshake},
};
use hyper_util::rt::TokioIo;
use meh_daemon_common::http_response::text_response;
use tokio::{net::TcpStream, time::timeout};

async fn open_http1_client(upstream: TcpStream) -> hyper::Result<SendRequest<Incoming>> {
    let (sender, connection) = handshake(TokioIo::new(upstream)).await?;
    tokio::spawn(connection);
    Ok(sender)
}

fn strip_hop_by_hop_headers(headers: &mut HeaderMap) {
    let connection_tokens = headers.get_all(CONNECTION).iter();
    let connection_tokens = connection_tokens.filter_map(|value| value.to_str().ok());
    let connection_tokens = connection_tokens.flat_map(|value| value.split(','));
    let custom: Vec<_> = connection_tokens
        .filter_map(|name| name.trim().parse().ok())
        .collect();
    let all = custom.into_iter().chain(HOP_BY_HOP);
    for name in all.chain([TE, TRAILER, UPGRADE]) {
        headers.remove(name);
    }
}

impl ProxyState {
    pub async fn forward_http_request(
        &self,
        target: &Target,
        mut request: Request<Incoming>,
    ) -> Response {
        let upstream = match self.connect_upstream(target).await {
            Ok(upstream) => upstream,
            Err(blocked) => return blocked,
        };
        let path = request.uri().path_and_query();
        *request.uri_mut() = path.map_or_else(|| Uri::from_static("/"), |path| path.clone().into());
        strip_hop_by_hop_headers(request.headers_mut());
        let forward = async {
            open_http1_client(upstream)
                .await?
                .send_request(request)
                .await
        };
        let why = match timeout(IDLE_TIMEOUT, forward).await {
            Ok(Ok(mut response)) => {
                strip_hop_by_hop_headers(response.headers_mut());
                return response.map(Body::new);
            }
            Ok(Err(why)) => why.to_string(),
            Err(_) => "it said nothing for too long".to_owned(),
        };
        let why = format!("couldn't reach {}: {why}", target.host);
        text_response(StatusCode::BAD_GATEWAY, why)
    }
}
