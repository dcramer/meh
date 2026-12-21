use super::{Inside, QUIET_FOR, Target};
use crate::{commands::door::HOP_BY_HOP, way::said};
use axum::{
    body::Body,
    http::{HeaderMap, Request, StatusCode, Uri},
    response::Response,
};
use hyper::{
    body::Incoming,
    client::conn::http1::{SendRequest, handshake},
};
use hyper_util::rt::TokioIo;
use tokio::{net::TcpStream, time::timeout};

async fn asks(there: TcpStream) -> hyper::Result<SendRequest<Incoming>> {
    let (asks, connection) = handshake(TokioIo::new(there)).await?;
    tokio::spawn(connection);
    Ok(asks)
}

fn only_whats_for_it(headers: &mut HeaderMap) {
    for name in &HOP_BY_HOP {
        headers.remove(name);
    }
}

impl Inside {
    pub async fn passes_on(&self, to: &Target, mut request: Request<Incoming>) -> Response {
        let there = match self.reaches(to).await {
            Ok(there) => there,
            Err(refused) => return refused,
        };
        let path = request.uri().path_and_query();
        *request.uri_mut() = path.map_or_else(Uri::default, |path| path.clone().into());
        only_whats_for_it(request.headers_mut());
        let answers = async { asks(there).await?.send_request(request).await };
        let why = match timeout(QUIET_FOR, answers).await {
            Ok(Ok(mut answer)) => {
                only_whats_for_it(answer.headers_mut());
                return answer.map(Body::new);
            }
            Ok(Err(why)) => why.to_string(),
            Err(_) => "it said nothing for too long".to_owned(),
        };
        let why = format!("couldn't reach {}: {why}", to.host);
        said(StatusCode::BAD_GATEWAY, why)
    }
}
