use super::{BlockReason, IDLE_TIMEOUT, PendingUpgrade, ProxyState, UpgradeAction};
use crate::{
    harness::model_service::ModelService,
    proxied::{ENCRYPTED, is_key},
};
use axum::{
    body::Body,
    http::{
        HeaderMap, HeaderValue, Request, StatusCode,
        header::{CONNECTION, UPGRADE},
    },
    response::{IntoResponse, Response},
};
use hyper::body::Incoming;
use meh_daemon_common::{
    credential_proxy::{CredentialProxy, ProxyRequest, is_uncompressed, track_request_body},
    http_response::text_response,
    http_stream::ActivityTracker,
};
use url::Url;

const WEBSOCKET: HeaderValue = HeaderValue::from_static("websocket");
const IDLE_TIMEOUT_MESSAGE: &str = "nothing came through for too long";

fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all(UPGRADE).iter();
    values.any(|value| value.as_bytes().eq_ignore_ascii_case(WEBSOCKET.as_bytes()))
}

fn bad_gateway(why: &str) -> Response {
    text_response(StatusCode::BAD_GATEWAY, why)
}

impl ProxyState {
    pub async fn handle_model_request(
        &self,
        service: &ModelService,
        pending: &PendingUpgrade,
        mut request: Request<Incoming>,
    ) -> Response {
        let (method, uri) = (request.method(), request.uri());
        if !service.takes(method, uri) {
            let summary = format!("{method} {}", uri.path());
            let blocked =
                self.record_blocked(&service.host, ENCRYPTED, BlockReason::NotForModels(summary));
            return blocked.into_response();
        }
        let expected = service.shown_in.value(&self.placeholder);
        let provided = service.shown_in.the_one_in(request.headers());
        if !provided.is_some_and(|provided| is_key(provided, &expected)) {
            let why = "this sandbox has another key for its models";
            return text_response(StatusCode::UNAUTHORIZED, why);
        }
        let key = match self.host.model_key(self.config.profile).await {
            Ok(key) => key,
            Err(why) if self.host.model_key_expired(self.config.profile) => {
                return text_response(StatusCode::UNAUTHORIZED, &why);
            }
            Err(why) => return bad_gateway(&why),
        };
        let path = uri.path_and_query().map_or("/", |path| path.as_str());
        let url = Url::parse(&format!("https://{}{path}", service.host));
        let unavailable = || bad_gateway("meh can't reach models from here");
        let (Ok(url), Some(sender)) = (url, self.internet.sender()) else {
            return unavailable();
        };
        let proxy = CredentialProxy::new(sender, &url, service.sent_with(&key), [key.clone()]);
        let Some(proxy) = proxy else {
            return unavailable();
        };
        let on_upgrade =
            is_websocket_upgrade(request.headers()).then(|| hyper::upgrade::on(&mut request));
        let (mut parts, body) = request.into_parts();
        parts.headers.remove(service.shown_in.header());
        let activity = ActivityTracker::new();
        let request = ProxyRequest {
            method: parts.method,
            headers: &parts.headers,
            body: track_request_body(Body::new(body), &activity),
            upgrade_protocol: on_upgrade.is_some().then_some(WEBSOCKET),
        };
        let response = tokio::select! {
            response = proxy.forward(request) => response,
            () = activity.wait_idle(IDLE_TIMEOUT) => return bad_gateway(IDLE_TIMEOUT_MESSAGE),
        };
        let response = match response {
            Ok(response) => response,
            Err(why) => return bad_gateway(&why),
        };
        let status = response.status();
        if status.is_redirection() {
            return bad_gateway("meh doesn't follow where that leads");
        }
        if status == StatusCode::SWITCHING_PROTOCOLS {
            let mut headers = proxy.sanitize_response_headers(&response);
            let (Some(on_upgrade), Ok(upstream)) = (on_upgrade, response.upgrade().await) else {
                return bad_gateway("that switched to something nobody asked for");
            };
            headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
            headers.insert(UPGRADE, WEBSOCKET);
            *pending.lock().unwrap() =
                Some((on_upgrade, UpgradeAction::Tunnel(Box::new(upstream))));
            return (status, headers).into_response();
        }
        if !is_uncompressed(response.headers()) {
            return bad_gateway("the answer came in a form meh can't check");
        }
        let idle_activity = activity.clone();
        let timeout_reason = async move {
            idle_activity.wait_idle(IDLE_TIMEOUT).await;
            IDLE_TIMEOUT_MESSAGE.to_owned()
        };
        proxy.stream_response(response, timeout_reason, activity)
    }
}
