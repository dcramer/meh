use super::{IDLE_TIMEOUT, ProxyState, Target};
use crate::commands::proxy::remove_hop_by_hop;
use axum::{
    body::Body,
    http::{Request, StatusCode, Uri},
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
        remove_hop_by_hop(request.headers_mut());
        let forward = async {
            open_http1_client(upstream)
                .await?
                .send_request(request)
                .await
        };
        let why = match timeout(IDLE_TIMEOUT, forward).await {
            Ok(Ok(mut response)) => {
                remove_hop_by_hop(response.headers_mut());
                return response.map(Body::new);
            }
            Ok(Err(why)) => why.to_string(),
            Err(_) => "it said nothing for too long".to_owned(),
        };
        let why = format!("couldn't reach {}: {why}", target.host);
        text_response(StatusCode::BAD_GATEWAY, why)
    }
}
