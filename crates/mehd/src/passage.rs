use crate::{
    gateway::{Gateway, ask_connector, github, hand_on_screen, random},
    mcp::{Answer, answer_of_the_gateway, gateway_lost},
    repository::Remote,
};
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode,
        header::{
            ACCEPT, AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE, USER_AGENT, WWW_AUTHENTICATE,
        },
    },
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::{
    api::{ErrorCode, mcp::AskConnector},
    client::{Client, ClientError},
};
use serde_json::{Value, json};
use std::io;
use tokio::{net::TcpListener, task::AbortHandle};

const GIT_PROTOCOL: HeaderName = HeaderName::from_static("git-protocol");
const THERE: [HeaderName; 5] = [
    ACCEPT,
    CONTENT_ENCODING,
    CONTENT_TYPE,
    GIT_PROTOCOL,
    USER_AGENT,
];
const BACK: [HeaderName; 2] = [CONTENT_ENCODING, CONTENT_TYPE];
const KEY: &str = "MEH_PASSAGE_KEY";
const USER: &str = "meh";
const ONLY: u64 = 1;

pub struct Errand {
    pub method: Method,
    pub repository: String,
    pub rest: String,
    pub query: Option<String>,
    pub headers: HeaderMap,
    pub body: Body,
}

impl Errand {
    pub fn path(&self) -> String {
        let query = self.query.as_deref();
        let query = query.map_or_else(String::new, |query| format!("?{query}"));
        format!("{}{query}", self.rest)
    }

    pub fn is_known(&self) -> bool {
        let (rest, query) = (&*self.rest, self.query.as_deref());
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_./".contains(&byte);
        let is_plain = rest.bytes().all(plain) && !rest.contains("..");
        match (&self.method, rest) {
            (&Method::GET, "info/refs") => {
                matches!(
                    query,
                    Some("service=git-upload-pack" | "service=git-receive-pack")
                )
            }
            (&Method::POST, "git-upload-pack" | "git-receive-pack") => query.is_none(),
            (&Method::GET | &Method::POST, _) => is_plain && rest.starts_with("info/lfs/"),
            _ => false,
        }
    }
}

pub const UNKNOWN: &str = "meh only passes on what git asks";

fn only(headers: &HeaderMap, names: &[HeaderName]) -> HeaderMap {
    let some = names.iter().filter_map(|name| {
        let value = headers.get(name)?;
        Some((name.clone(), value.clone()))
    });
    some.collect()
}

pub fn there(headers: &HeaderMap) -> HeaderMap {
    only(headers, &THERE)
}

pub fn back(reply: reqwest::Response) -> Response {
    let (status, headers) = (reply.status(), only(reply.headers(), &BACK));
    let body = Body::from_stream(reply.bytes_stream());
    (status, headers, body).into_response()
}

pub fn said(status: StatusCode, words: impl Into<String>) -> Response {
    (status, format!("{}\n", words.into())).into_response()
}

#[derive(Clone)]
pub enum Way {
    Here(Gateway),
    There(Client),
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
            }) => Err("your gateway has to update first".into()),
            Err(error) => Err(error.to_string().into()),
        }
    }

    pub async fn hand_on(&self, to: &str, body: Body) {
        match self {
            Self::Here(gateway) => hand_on_screen(gateway, gateway.id(), to, body).await,
            Self::There(client) => {
                let body = reqwest::Body::wrap_stream(body.into_data_stream());
                let path = format!("/link/screens/{to}");
                let sent = client.carry(Method::POST, &path, HeaderMap::new(), body);
                if let Err(error) = sent.await {
                    tracing::warn!("exception.message" = %error, "stopped showing a screen");
                }
            }
        }
    }

    async fn carry(&self, errand: Errand) -> Response {
        let failed = |error: String| said(StatusCode::BAD_GATEWAY, error);
        match self {
            Self::Here(gateway) => {
                let carried = github::carry(gateway, gateway.id(), errand).await;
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

pub struct Passage {
    address: String,
    key: String,
    remote: String,
    repository: String,
    serving: AbortHandle,
}

impl Drop for Passage {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

#[derive(Clone)]
struct Porter {
    way: Way,
    repository: String,
    expects: HeaderValue,
}

impl Passage {
    pub async fn open(way: Way, remote: Remote) -> io::Result<Self> {
        let Remote {
            written,
            repository,
        } = remote;
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let (address, key) = (format!("http://{}", listener.local_addr()?), random());
        let expects = format!("Basic {}", STANDARD.encode(format!("{USER}:{key}")));
        let porter = Porter {
            way,
            repository: repository.clone(),
            expects: expects.try_into().map_err(io::Error::other)?,
        };
        let router = Router::new().fallback(take).with_state(porter);
        let serving = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self {
            address,
            key,
            remote: written,
            repository,
            serving: serving.abort_handle(),
        })
    }

    pub fn settings(&self) -> Vec<String> {
        let (at, remote, repository) = (&self.address, &self.remote, &self.repository);
        let ours = format!("url.{at}/{repository}.git");
        let helper = format!("credential.{at}.helper");
        let settings = [
            format!("{ours}.insteadOf={remote}"),
            format!("{ours}.pushInsteadOf={remote}"),
            format!("http.{at}/.proxy="),
            format!("{helper}="),
            format!(
                "{helper}=!f() {{ test \"$1\" = get && printf 'username={USER}\\npassword=%s\\n' \"${KEY}\"; }}; f"
            ),
        ];
        let settings = settings.into_iter();
        settings.flat_map(|it| ["-c".to_owned(), it]).collect()
    }

    pub fn key(&self) -> (&'static str, &str) {
        (KEY, &self.key)
    }
}

async fn take(State(porter): State<Porter>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if parts.headers.get(AUTHORIZATION) != Some(&porter.expects) {
        let ask = [(WWW_AUTHENTICATE, "Basic realm=\"meh\"")];
        return (StatusCode::UNAUTHORIZED, ask).into_response();
    }
    let its = format!("/{}.git/", porter.repository);
    let Some(rest) = parts.uri.path().strip_prefix(&its) else {
        return said(StatusCode::NOT_FOUND, "this is for another repository");
    };
    let errand = Errand {
        method: parts.method,
        repository: porter.repository,
        rest: rest.to_owned(),
        query: parts.uri.query().map(str::to_owned),
        headers: parts.headers,
        body,
    };
    if !errand.is_known() {
        return said(StatusCode::FORBIDDEN, UNKNOWN);
    }
    porter.way.carry(errand).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::http;
    use meh_link::{
        client::pair,
        keys::DeviceKey,
        pairing::{DeviceKind, Introduction},
    };
    use meh_proto::id::DeviceId;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
    };

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hook_gets_to_its_repository_and_nothing_else_of_the_gateway() {
        let folder = meh_testing::Folder::new();
        let (own, key) = (DeviceId::made_at(1), DeviceKey::generate());
        let gateway = Gateway::open(&folder, own, key, "atlas").unwrap();
        let here = ["127.0.0.1:0".parse().unwrap()];
        let listening = http::serve(gateway.clone(), &here).await.unwrap();
        let address = listening[0].to_string();
        let code = gateway.new_code().code.0.parse().unwrap();
        let key = DeviceKey::generate();
        let introduction = Introduction {
            id: DeviceId::made_at(2),
            key: key.public(),
            name: "gpu-01".into(),
            kind: DeviceKind::Computer,
        };
        let paired = pair(&address, &code, false, introduction).await.unwrap().0;
        let way = Way::There(Client::new(paired, key).unwrap());
        let remote = Remote {
            written: "https://github.com/acme/api.git".into(),
            repository: "acme/api".into(),
        };
        let passage = Passage::open(way, remote).await.unwrap();
        let at = passage.address.strip_prefix("http://").unwrap();
        let key = STANDARD.encode(format!("{USER}:{}", passage.key));
        for up in ["..", "%2e%2e", ".%2E"] {
            let path = format!("/acme/api.git/{up}/{up}/{up}/{up}/v1/index");
            let ask = format!(
                "GET {path} HTTP/1.1\r\nhost: meh\r\nauthorization: Basic {key}\r\nconnection: close\r\n\r\n"
            );
            let mut hook = TcpStream::connect(at).await.unwrap();
            hook.write_all(ask.as_bytes()).await.unwrap();
            let mut said = String::new();
            hook.read_to_string(&mut said).await.unwrap();
            assert!(said.starts_with("HTTP/1.1 403"), "{path}: {said}");
            assert!(said.contains("only passes on what git asks"), "{said}");
        }
    }

    #[test]
    fn only_what_git_asks_is_passed_on() {
        let is = |method: Method, path: &str| {
            let (rest, query) = path
                .split_once('?')
                .map_or((path, None), |(rest, query)| (rest, Some(query)));
            let errand = Errand {
                method,
                repository: "acme/api".into(),
                rest: rest.into(),
                query: query.map(str::to_owned),
                headers: HeaderMap::new(),
                body: Body::empty(),
            };
            errand.is_known()
        };
        assert!(is(Method::GET, "info/refs?service=git-upload-pack"));
        assert!(is(Method::POST, "git-receive-pack"));
        assert!(is(Method::POST, "info/lfs/objects/batch"));
        assert!(!is(Method::GET, "info/refs"));
        assert!(!is(Method::GET, "settings"));
        assert!(!is(Method::DELETE, "info/lfs/locks"));
        for path in ["info/lfs/../../../web", "info/lfs/%2e%2e/web"] {
            assert!(!is(Method::POST, path), "{path}");
        }
    }
}
