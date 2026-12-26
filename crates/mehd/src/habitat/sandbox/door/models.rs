use super::{After, Inside, Next, QUIET_FOR, Why};
use crate::{
    credential_proxy::{CredentialProxy, ProxyRequest, is_uncompressed, track_request_body},
    harness::model_service::ModelService,
    http_response::text_response,
    http_stream::ActivityTracker,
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
use url::Url;

const WEBSOCKET: HeaderValue = HeaderValue::from_static("websocket");
const TOO_QUIET: &str = "nothing came through for too long";

fn wants_a_websocket(headers: &HeaderMap) -> bool {
    let mut all = headers.get_all(UPGRADE).iter();
    all.any(|it| it.as_bytes().eq_ignore_ascii_case(WEBSOCKET.as_bytes()))
}

fn failed(why: &str) -> Response {
    text_response(StatusCode::BAD_GATEWAY, why)
}

impl Inside {
    pub async fn asks_a_model(
        &self,
        service: &ModelService,
        next: &Next,
        mut request: Request<Incoming>,
    ) -> Response {
        let (method, uri) = (request.method(), request.uri());
        if !service.takes(method, uri) {
            let asked = format!("{method} {}", uri.path());
            let refused = self.refuses(&service.host, ENCRYPTED, Why::NotForModels(asked));
            return refused.answer();
        }
        let expected = service.shown_in.value(&self.placeholder);
        let shown = service.shown_in.the_one_in(request.headers());
        if !shown.is_some_and(|shown| is_key(shown, &expected)) {
            let why = "this sandbox has another key for its models";
            return text_response(StatusCode::UNAUTHORIZED, why);
        }
        let key = match self.keeper.model_key(self.lodger.profile).await {
            Ok(key) => key,
            Err(why) => return failed(&why),
        };
        let path = uri.path_and_query().map_or("/", |path| path.as_str());
        let at = Url::parse(&format!("https://{}{path}", service.host));
        let cant = || failed("meh can't reach models from here");
        let (Ok(at), Some(sender)) = (at, self.internet.sender()) else {
            return cant();
        };
        let proxy = CredentialProxy::new(sender, &at, service.sent_with(&key), [key.clone()]);
        let Some(proxy) = proxy else {
            return cant();
        };
        let upgrades =
            wants_a_websocket(request.headers()).then(|| hyper::upgrade::on(&mut request));
        let (mut parts, body) = request.into_parts();
        parts.headers.remove(service.shown_in.header());
        let activity = ActivityTracker::new();
        let request = ProxyRequest {
            method: parts.method,
            headers: &parts.headers,
            body: track_request_body(Body::new(body), &activity),
            upgrade_protocol: upgrades.is_some().then_some(WEBSOCKET),
        };
        let answer = tokio::select! {
            answer = proxy.forward(request) => answer,
            () = activity.wait_idle(QUIET_FOR) => return failed(TOO_QUIET),
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(why) => return failed(&why),
        };
        let status = answer.status();
        if status.is_redirection() {
            return failed("meh doesn't follow where that leads");
        }
        if status == StatusCode::SWITCHING_PROTOCOLS {
            let mut headers = proxy.sanitize_response_headers(&answer);
            let (Some(upgrades), Ok(there)) = (upgrades, answer.upgrade().await) else {
                return failed("that switched to something nobody asked for");
            };
            headers.insert(CONNECTION, HeaderValue::from_static("upgrade"));
            headers.insert(UPGRADE, WEBSOCKET);
            *next.lock().unwrap() = Some((upgrades, After::Joins(Box::new(there))));
            return (status, headers).into_response();
        }
        if !is_uncompressed(answer.headers()) {
            return failed("the answer came in a form meh can't check");
        }
        let idle_activity = activity.clone();
        let ends = async move {
            idle_activity.wait_idle(QUIET_FOR).await;
            TOO_QUIET.to_owned()
        };
        proxy.stream_response(answer, ends, activity)
    }
}
