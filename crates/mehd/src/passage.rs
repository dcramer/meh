use crate::{
    gateway::{Gateway, random},
    worktree::Remote,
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
use meh_link::client::Client;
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
}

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
            Self::Here(gateway) => gateway.carries(gateway.id(), repository),
            Self::There(client) => {
                let asked = client.get(&format!("/link/git/{repository}")).await;
                asked.unwrap_or_default()
            }
        }
    }

    async fn carry(&self, errand: Errand) -> Response {
        let failed = |error: String| said(StatusCode::BAD_GATEWAY, error);
        match self {
            Self::Here(gateway) => {
                let carried = gateway.carry(gateway.id(), errand).await;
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
    porter.way.carry(errand).await
}
