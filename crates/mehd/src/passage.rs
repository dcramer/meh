mod pushed;

use crate::{
    gateway::random,
    log_error,
    repository::{Remote, Toward, on_github},
    way::{Way, said},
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
        request::Parts,
    },
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{io, path::Path};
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

    pub fn to(repository: String, rest: &str, parts: Parts, body: Body) -> Self {
        Self {
            method: parts.method,
            repository,
            rest: rest.to_owned(),
            query: parts.uri.query().map(str::to_owned),
            headers: parts.headers,
            body,
        }
    }

    pub async fn would_change(&mut self) -> Option<Vec<String>> {
        if self.headers.contains_key(CONTENT_ENCODING) {
            return None;
        }
        let (names, body) = pushed::changes(std::mem::take(&mut self.body)).await?;
        self.body = body;
        Some(names)
    }

    pub fn is_a_push(&self) -> bool {
        self.rest == "git-receive-pack"
    }
}

pub const UNKNOWN: &str = "meh only passes on what git asks";
pub const UNCLEAR: &str = "meh can't tell what that would change";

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
    pub async fn toward(way: Way, folder: &Path, toward: Toward) -> Option<Self> {
        let folder = folder.to_owned();
        let find = move || on_github(&folder, &toward);
        let remote = meh_telemetry::blocking(find).await.ok().flatten()?;
        if !way.carries(&remote.repository).await {
            return None;
        }
        let passage = Self::open(way, remote).await;
        log_error("couldn't open a way to GitHub", passage)
    }

    async fn open(way: Way, remote: Remote) -> io::Result<Self> {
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
    let path = parts.uri.path().to_owned();
    let Some(rest) = path.strip_prefix(&its) else {
        return said(StatusCode::NOT_FOUND, "this is for another repository");
    };
    let errand = Errand::to(porter.repository, rest, parts, body);
    if !errand.is_known() {
        return said(StatusCode::FORBIDDEN, UNKNOWN);
    }
    porter.way.carry(errand).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{Gateway, http};
    use meh_link::{
        client::{Client, pair},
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
