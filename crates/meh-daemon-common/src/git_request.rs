mod push;

use axum::{
    body::Body,
    http::{
        HeaderMap, HeaderName, Method,
        header::{ACCEPT, CONTENT_ENCODING, CONTENT_TYPE, USER_AGENT},
        request::Parts,
    },
    response::{IntoResponse, Response},
};

const GIT_PROTOCOL: HeaderName = HeaderName::from_static("git-protocol");
const FORWARDED_REQUEST_HEADERS: [HeaderName; 5] = [
    ACCEPT,
    CONTENT_ENCODING,
    CONTENT_TYPE,
    GIT_PROTOCOL,
    USER_AGENT,
];
const FORWARDED_RESPONSE_HEADERS: [HeaderName; 2] = [CONTENT_ENCODING, CONTENT_TYPE];

pub struct GitRequest {
    pub method: Method,
    pub repository: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: HeaderMap,
    pub body: Body,
}

impl GitRequest {
    pub fn path_and_query(&self) -> String {
        let query = self.query.as_deref();
        let query = query.map_or_else(String::new, |query| format!("?{query}"));
        format!("{}{query}", self.path)
    }

    pub fn is_allowed(&self) -> bool {
        let (path, query) = (&*self.path, self.query.as_deref());
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_./".contains(&byte);
        let is_plain = path.bytes().all(plain) && !path.contains("..");
        match (&self.method, path) {
            (&Method::GET, "info/refs") => {
                matches!(
                    query,
                    Some("service=git-upload-pack" | "service=git-receive-pack")
                )
            }
            (&Method::POST, "git-upload-pack" | "git-receive-pack") => query.is_none(),
            (&Method::GET | &Method::POST, _) => is_plain && path.starts_with("info/lfs/"),
            _ => false,
        }
    }

    pub fn new(repository: String, path: &str, parts: Parts, body: Body) -> Self {
        Self {
            method: parts.method,
            repository,
            path: path.to_owned(),
            query: parts.uri.query().map(str::to_owned),
            headers: parts.headers,
            body,
        }
    }

    pub async fn pushed_refs(&mut self) -> Option<Vec<String>> {
        if self.headers.contains_key(CONTENT_ENCODING) {
            return None;
        }
        let (refs, body) = push::read_refs(std::mem::take(&mut self.body)).await?;
        self.body = body;
        Some(refs)
    }

    pub fn is_fetch_discovery(&self) -> bool {
        self.path == "info/refs" && self.query.as_deref() == Some("service=git-upload-pack")
    }

    pub fn is_push(&self) -> bool {
        self.path == "git-receive-pack"
    }
}

pub const NOT_ALLOWED: &str = "meh only passes on what git asks";
pub const UNREADABLE_PUSH: &str = "meh can't tell what that would change";

fn pick_headers(headers: &HeaderMap, names: &[HeaderName]) -> HeaderMap {
    let some = names.iter().filter_map(|name| {
        let value = headers.get(name)?;
        Some((name.clone(), value.clone()))
    });
    some.collect()
}

pub fn request_headers(headers: &HeaderMap) -> HeaderMap {
    pick_headers(headers, &FORWARDED_REQUEST_HEADERS)
}

pub fn forward_response(reply: reqwest::Response) -> Response {
    let (status, headers) = (
        reply.status(),
        pick_headers(reply.headers(), &FORWARDED_RESPONSE_HEADERS),
    );
    let body = Body::from_stream(reply.bytes_stream());
    (status, headers, body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_git_asks_is_passed_on() {
        let is = |method: Method, path: &str| {
            let (rest, query) = path
                .split_once('?')
                .map_or((path, None), |(rest, query)| (rest, Some(query)));
            let request = GitRequest {
                method,
                repository: "acme/api".into(),
                path: rest.into(),
                query: query.map(str::to_owned),
                headers: HeaderMap::new(),
                body: Body::empty(),
            };
            request.is_allowed()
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
