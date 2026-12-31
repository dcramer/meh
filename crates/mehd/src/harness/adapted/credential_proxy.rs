use crate::{harness::model_service::paths_of, runner::ProviderSpec};
use aws_lc_rs::constant_time::verify_slices_are_equal;
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header::AUTHORIZATION},
    response::Response,
};
use meh_daemon_common::{
    credential_proxy::{CredentialProxy, ProxyRequest, is_uncompressed, track_request_body},
    http_response::text_response,
    http_stream::ActivityTracker,
    internet::Internet,
    ports::Block,
};
use meh_proto::extension::Api;
use std::{collections::BTreeMap, io, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{net::TcpListener, task::AbortHandle};
use url::Url;

const QUIET_FOR: Duration = Duration::from_mins(15);
const MOST_AT_ONCE: usize = 32;
const TOO_QUIET: &str = "nothing came through for too long";
const SHOWN_IN: [HeaderName; 3] = [
    AUTHORIZATION,
    HeaderName::from_static("x-api-key"),
    HeaderName::from_static("x-goog-api-key"),
];

pub type TokenLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct Door {
    word: String,
    port: u16,
    serving: AbortHandle,
}

struct Inside {
    word: String,
    service: ProviderSpec,
    internet: Internet,
    space: tokio::sync::Semaphore,
    lookup: Option<(String, TokenLookup)>,
}

fn name(api: Api) -> &'static str {
    match api {
        Api::Messages => "messages",
        Api::Responses => "responses",
        Api::ChatCompletions => "chat_completions",
        Api::Gemini => "gemini",
        Api::PiMessages => "pi_messages",
    }
}

fn is_plain_word(word: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte);
    !word.is_empty() && word.bytes().all(is_fine)
}

fn is_for_models(api: Api, path: &str) -> bool {
    match api {
        Api::Messages | Api::Responses | Api::ChatCompletions | Api::PiMessages => {
            paths_of(api).contains(&path)
        }
        Api::Gemini => {
            let asked = path.strip_prefix(api.path());
            let asked = asked.and_then(|its| its.strip_prefix('/')?.split_once(':'));
            asked.is_some_and(|(model, does)| {
                let answers = matches!(does, "generateContent" | "streamGenerateContent");
                answers && is_plain_word(model)
            })
        }
    }
}

fn may_be_added(query: &str) -> bool {
    query.split('&').all(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        matches!(name, "beta" | "alt") && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

impl Door {
    pub async fn open(
        service: ProviderSpec,
        internet: Internet,
        block: Option<Block>,
    ) -> io::Result<Self> {
        Self::open_live(service, internet, block, None).await
    }

    pub async fn open_live(
        service: ProviderSpec,
        internet: Internet,
        block: Option<Block>,
        lookup: Option<TokenLookup>,
    ) -> io::Result<Self> {
        let listener = match block {
            Some(block) => block.listens().await?,
            None => TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?,
        };
        let port = listener.local_addr()?.port();
        let word = format!("meh-{:032x}", rand::random::<u128>());
        let live_lookup = lookup.and_then(|lookup| {
            (!service.lent_as.is_empty()).then(|| (service.lent_as.clone(), lookup))
        });
        let inside = Arc::new(Inside {
            word: word.clone(),
            service,
            internet,
            space: tokio::sync::Semaphore::new(MOST_AT_ONCE),
            lookup: live_lookup,
        });
        let router = Router::new().fallback(answers).with_state(inside);
        let serves = async { drop(axum::serve(listener, router).await) };
        let serving = tokio::spawn(serves).abort_handle();
        Ok(Self {
            word,
            port,
            serving,
        })
    }

    pub fn url_for(&self, api: Api) -> String {
        format!("http://127.0.0.1:{}/{}", self.port, name(api))
    }

    pub fn word(&self) -> &str {
        &self.word
    }

    pub fn leads_to(&self, apis: &BTreeMap<Api, String>) -> BTreeMap<Api, String> {
        let at = |api: &Api| {
            (
                *api,
                format!("http://127.0.0.1:{}/{}", self.port, name(*api)),
            )
        };
        apis.keys().map(at).collect()
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

async fn answers(State(inside): State<Arc<Inside>>, request: Request) -> Response {
    inside.answers(request).await
}

impl Inside {
    fn leads_to(&self, method: &Method, asked: &Uri) -> Option<Url> {
        let mut apis = self.service.apis.iter();
        let (path, at) = apis.find_map(|(api, at)| {
            let path = asked.path().strip_prefix('/')?.strip_prefix(name(*api))?;
            is_for_models(*api, path).then_some((path, at))
        })?;
        let query = asked.query();
        if method != Method::POST || !query.is_none_or(may_be_added) {
            return None;
        }
        let query = query.map_or_else(String::new, |query| format!("?{query}"));
        Url::parse(&format!("{at}{path}{query}")).ok()
    }

    fn knows(&self, headers: &HeaderMap) -> bool {
        let shown = SHOWN_IN.into_iter().flat_map(|name| headers.get_all(name));
        let mut shown = shown.map(|value| {
            let value = value.as_bytes();
            value.strip_prefix(b"Bearer ").unwrap_or(value)
        });
        let is_it = |word: &[u8]| verify_slices_are_equal(word, self.word.as_bytes()).is_ok();
        shown.next().is_some_and(is_it) && shown.all(is_it)
    }

    async fn answers(&self, request: Request) -> Response {
        let failed = |why: &str| text_response(StatusCode::BAD_GATEWAY, why);
        let (mut parts, body) = request.into_parts();
        if !self.knows(&parts.headers) {
            return text_response(StatusCode::UNAUTHORIZED, "this is for one agent of meh's");
        }
        let Some(at) = self.leads_to(&parts.method, &parts.uri) else {
            return text_response(StatusCode::FORBIDDEN, "that's not for models");
        };
        let Ok(_place) = self.space.try_acquire() else {
            return text_response(StatusCode::SERVICE_UNAVAILABLE, "that's too much at once");
        };
        let key = match &self.lookup {
            Some((name, lookup)) => match lookup(name) {
                Some(token) => token,
                None => {
                    return text_response(
                        StatusCode::UNAUTHORIZED,
                        "this account's sign-in expired or was removed",
                    );
                }
            },
            None => self.service.key.clone(),
        };
        let its_own = self.service.headers.iter();
        let its_own = its_own.filter_map(|(name, is)| Some((name.parse().ok()?, is.clone())));
        let signs_in = (AUTHORIZATION, format!("Bearer {key}"));
        let sender = self.internet.sender();
        let proxy = sender
            .and_then(|sender| CredentialProxy::new(sender, &at, its_own.chain([signs_in]), [key]));
        let Some(proxy) = proxy else {
            return failed("meh can't reach models from here");
        };
        SHOWN_IN
            .iter()
            .for_each(|name| drop(parts.headers.remove(name)));
        let activity = ActivityTracker::new();
        let request = ProxyRequest {
            method: parts.method,
            headers: &parts.headers,
            body: track_request_body(body, &activity),
            upgrade_protocol: None,
        };
        let answer = tokio::select! {
            answer = proxy.forward(request) => answer,
            () = activity.wait_idle(QUIET_FOR) => return failed(TOO_QUIET),
        };
        match answer {
            Err(why) => failed(&why),
            Ok(answer) if answer.status().is_redirection() => {
                failed("meh doesn't follow where that leads")
            }
            Ok(answer) if !is_uncompressed(answer.headers()) => {
                failed("the answer came in a form meh can't check")
            }
            Ok(answer) => {
                let idle_activity = activity.clone();
                let ends = async move {
                    idle_activity.wait_idle(QUIET_FOR).await;
                    TOO_QUIET.to_owned()
                };
                proxy.stream_response(answer, ends, activity)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::tls;
    use reqwest::Client;
    use std::sync::Mutex;

    const REAL: &str = "sk-the-real-one";
    type Heard = Arc<Mutex<Vec<(String, HeaderMap)>>>;

    async fn a_service() -> (Internet, Heard) {
        let heard = Heard::default();
        let hears = heard.clone();
        let answers = move |uri: Uri, headers: HeaderMap| {
            hears.lock().unwrap().push((uri.to_string(), headers));
            async { format!("your key is {REAL}") }
        };
        let at = Internet::serves_over_tls(Router::new().fallback(answers)).await;
        let trusting = tls::internet().tls_danger_accept_invalid_certs(true);
        (Internet::pretend(at, trusting), heard)
    }

    fn acme() -> ProviderSpec {
        let at = |path: &str| format!("https://models.acme.dev{path}");
        ProviderSpec {
            id: "acme".to_owned(),
            name: "Acme".to_owned(),
            key: REAL.to_owned(),
            apis: BTreeMap::from([
                (Api::Messages, at("/api")),
                (Api::ChatCompletions, at("/api/v1")),
                (Api::Gemini, at("/google")),
                (Api::PiMessages, at("/pi/v1")),
            ]),
            ..ProviderSpec::default()
        }
    }

    fn asks(door: &Door, path: &str) -> reqwest::RequestBuilder {
        let at = format!("http://127.0.0.1:{}{path}", door.port);
        Client::new().post(at).body("{}")
    }

    #[tokio::test]
    async fn the_real_key_is_added_on_the_way_out_and_hidden_on_the_way_back() {
        let (internet, heard) = a_service().await;
        let door = Door::open(acme(), internet, None).await.unwrap();
        let apis = door.leads_to(&acme().apis);
        assert!(apis[&Api::Messages].ends_with("/messages"));
        for (path, leads_to) in [
            (
                "/messages/v1/messages?beta=true",
                "/api/v1/messages?beta=true",
            ),
            (
                "/chat_completions/chat/completions",
                "/api/v1/chat/completions",
            ),
            (
                "/gemini/v1beta/models/one:streamGenerateContent?alt=sse",
                "/google/v1beta/models/one:streamGenerateContent?alt=sse",
            ),
            ("/pi_messages/messages", "/pi/v1/messages"),
        ] {
            let asked = asks(&door, path).bearer_auth(door.word());
            let answer = asked.header("x-api-key", door.word()).send().await.unwrap();
            assert_eq!(answer.status(), StatusCode::OK, "{path}");
            assert!(!answer.text().await.unwrap().contains(REAL));
            let (asked, headers) = heard.lock().unwrap().pop().unwrap();
            assert!(asked.ends_with(leads_to), "{asked}");
            assert_eq!(headers[AUTHORIZATION], format!("Bearer {REAL}"));
            let has_the_word = |value: &axum::http::HeaderValue| {
                value
                    .to_str()
                    .is_ok_and(|value| value.contains(door.word()))
            };
            assert!(!headers.values().any(has_the_word));
        }
    }

    #[tokio::test]
    async fn a_provider_that_wants_a_session_gets_mehs_and_not_the_agents() {
        let (internet, heard) = a_service().await;
        let service = ProviderSpec {
            headers: [("x-acme-session".to_owned(), "mehs".to_owned())].into(),
            ..acme()
        };
        let door = Door::open(service, internet, None).await.unwrap();
        let asked = asks(&door, "/messages/v1/messages").bearer_auth(door.word());
        let asked = asked.header("x-acme-session", "the-agents");
        let asked = asked.header("connection", "x-acme-session, authorization");
        assert_eq!(asked.send().await.unwrap().status(), StatusCode::OK);
        let (_, headers) = heard.lock().unwrap().pop().unwrap();
        let all: Vec<_> = headers.get_all("x-acme-session").iter().collect();
        assert_eq!(all, ["mehs"]);
    }

    #[tokio::test]
    async fn only_its_own_agent_gets_through_and_only_to_models() {
        let (internet, heard) = a_service().await;
        let door = Door::open(acme(), internet, None).await.unwrap();
        let path = "/messages/v1/messages";
        for asked in [
            asks(&door, path),
            asks(&door, path).bearer_auth("meh-another"),
            asks(&door, path)
                .bearer_auth(door.word())
                .header("x-api-key", "another"),
        ] {
            let status = asked.send().await.unwrap().status();
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
        for odd in [
            "/messages/v1/keys",
            "/messages/v1/messages/batches",
            "/messages/v1/messages?key=mine",
            "/messages/v1/%6dessages",
            "/v1/messages",
            "/responses/responses",
            "/gemini/v1beta/models/../keys:generateContent",
            "/gemini/v1beta/models/one:deleteIt",
        ] {
            let asked = asks(&door, odd).bearer_auth(door.word());
            let status = asked.send().await.unwrap().status();
            assert_eq!(status, StatusCode::FORBIDDEN, "{odd}");
        }
        assert!(heard.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn it_closes_with_its_agent() {
        let (internet, _) = a_service().await;
        let door = Door::open(acme(), internet, None).await.unwrap();
        let asked = asks(&door, "/messages/v1/messages").bearer_auth(door.word());
        drop(door);
        meh_testing::until(
            async || asked.try_clone().unwrap().send().await.is_err(),
            |is_closed| *is_closed,
        )
        .await;
    }

    #[tokio::test]
    async fn door_open_live_rotates_tokens_and_returns_401_when_withdrawn() {
        let (internet, heard) = a_service().await;
        let current = Arc::new(Mutex::new(Some("tok-1".to_owned())));
        let lookup: TokenLookup = {
            let current = current.clone();
            Arc::new(move |name| {
                assert_eq!(name, "provider/key-1");
                current.lock().unwrap().clone()
            })
        };
        let service = ProviderSpec {
            lent_as: "provider/key-1".to_owned(),
            ..acme()
        };
        let door = Door::open_live(service, internet, None, Some(lookup))
            .await
            .unwrap();

        let status = asks(&door, "/messages/v1/messages")
            .bearer_auth(door.word())
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            heard.lock().unwrap().pop().unwrap().1[AUTHORIZATION],
            "Bearer tok-1"
        );

        *current.lock().unwrap() = Some("tok-2".to_owned());
        let status = asks(&door, "/messages/v1/messages")
            .bearer_auth(door.word())
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            heard.lock().unwrap().pop().unwrap().1[AUTHORIZATION],
            "Bearer tok-2"
        );

        *current.lock().unwrap() = None;
        let status = asks(&door, "/messages/v1/messages")
            .bearer_auth(door.word())
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(heard.lock().unwrap().is_empty());
    }
}
