#[cfg(test)]
mod tests;

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{
    Client, ClientBuilder, RequestBuilder, Response,
    header::{AUTHORIZATION, HeaderMap, HeaderName, HeaderValue},
    redirect::Policy,
};
use url::{Origin, Url};

const MOST_HOPS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectPolicy {
    Never,
    SameOrigin,
    AnywhereWithoutTheKey,
}

#[derive(Debug, thiserror::Error)]
pub enum AuthHttpError {
    #[error("that key can't be sent")]
    NotAHeader,
    #[error("that key is for another address")]
    Elsewhere,
    #[error(transparent)]
    Failed(#[from] reqwest::Error),
}

impl AuthHttpError {
    #[must_use]
    pub fn without_url(self) -> Self {
        match self {
            Self::Failed(error) => Self::Failed(error.without_url()),
            other => other,
        }
    }

    pub fn is_connect(&self) -> bool {
        matches!(self, Self::Failed(error) if error.is_connect())
    }
}

#[derive(Clone, Debug)]
pub struct ScopedHttpClient {
    client: Client,
    follows: RedirectPolicy,
}

#[derive(Clone)]
pub struct OriginBoundClient {
    client: Client,
    origin: Origin,
    headers: HeaderMap,
}

fn only_there() -> Policy {
    Policy::custom(|attempt| {
        let hops = attempt.previous();
        let first = hops.first().map(Url::origin);
        match first == Some(attempt.url().origin()) && hops.len() < MOST_HOPS {
            true => attempt.follow(),
            false => attempt.stop(),
        }
    })
}

impl ScopedHttpClient {
    pub fn made(builder: ClientBuilder, follows: RedirectPolicy) -> reqwest::Result<Self> {
        let policy = match follows {
            RedirectPolicy::Never => Policy::none(),
            RedirectPolicy::SameOrigin => only_there(),
            RedirectPolicy::AnywhereWithoutTheKey => Policy::limited(MOST_HOPS),
        };
        let client = builder.redirect(policy).build()?;
        Ok(Self { client, follows })
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn with(
        &self,
        its: &Url,
        headers: impl IntoIterator<Item = (HeaderName, String)>,
    ) -> Result<OriginBoundClient, AuthHttpError> {
        let mut all = HeaderMap::new();
        for (name, value) in headers {
            if self.follows == RedirectPolicy::AnywhereWithoutTheKey && name != AUTHORIZATION {
                return Err(AuthHttpError::Elsewhere);
            }
            let value = HeaderValue::try_from(value);
            let mut value = value.map_err(|_| AuthHttpError::NotAHeader)?;
            value.set_sensitive(true);
            all.insert(name, value);
        }
        Ok(OriginBoundClient {
            client: self.client.clone(),
            origin: its.origin(),
            headers: all,
        })
    }

    pub fn with_bearer(&self, its: &Url, key: &str) -> Result<OriginBoundClient, AuthHttpError> {
        self.with(its, [(AUTHORIZATION, format!("Bearer {key}"))])
    }

    pub fn with_basic(
        &self,
        its: &Url,
        name: &str,
        password: &str,
    ) -> Result<OriginBoundClient, AuthHttpError> {
        let both = STANDARD.encode(format!("{name}:{password}"));
        self.with(its, [(AUTHORIZATION, format!("Basic {both}"))])
    }
}

impl OriginBoundClient {
    pub async fn sends(&self, asks: RequestBuilder) -> Result<Response, AuthHttpError> {
        let mut request = asks.build()?;
        if request.url().origin() != self.origin {
            let error = AuthHttpError::Elsewhere;
            meh_telemetry::report!(error, "a key was about to go somewhere else");
            return Err(error);
        }
        for (name, value) in &self.headers {
            request.headers_mut().insert(name, value.clone());
        }
        Ok(self.client.execute(request).await?)
    }
}
