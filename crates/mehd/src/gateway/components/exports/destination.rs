use super::{
    LONGEST_POST, State,
    wire::{Dialect, Response},
};
use crate::{
    gateway::{
        View,
        base::{
            secrets::SecretId,
            work::{Failed, Next, Then},
        },
        shared::sign_ins,
    },
    internet::at_most,
    now_ms,
};
use meh_link::{
    api::exports::{Destination, GoesTo, key_as_sent},
    keyed,
    shared::ExportTo,
};
use prost::Message;
use reqwest::{
    StatusCode,
    header::{CONTENT_TYPE, RETRY_AFTER},
};

const LONGEST_REASON: usize = 200;
const LARGEST_ANSWER: usize = 4 * 1024;

pub(super) struct Sender {
    http: keyed::Sender,
    to: Destination,
    key: Option<String>,
    host: String,
    pub(super) dialect: Dialect,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Trouble {
    ForNow { why: String, until_ms: Option<u64> },
    WithThis(String),
}

impl From<Trouble> for Failed {
    fn from(trouble: Trouble) -> Self {
        let (why, then) = match trouble {
            Trouble::ForNow { why, until_ms } => {
                (why, until_ms.map_or(Then::LessOften, Then::NotBefore))
            }
            Trouble::WithThis(why) => (why, Then::Next(Next::Usual)),
        };
        Self {
            why: why.into(),
            then,
        }
    }
}

fn for_now(why: String) -> Trouble {
    let until_ms = None;
    Trouble::ForNow { why, until_ms }
}

impl Sender {
    pub(super) fn now(view: &View) -> Option<Result<Self, Trouble>> {
        let goes_to = view.index().state.threads_go_to()?;
        Some(Self::to(view, goes_to))
    }

    fn to(view: &View, goes_to: GoesTo) -> Result<Self, Trouble> {
        let to = goes_to.to();
        let http = match goes_to {
            GoesTo::Yours(_) => view.mine::<State>().http.clone(),
            GoesTo::Extension { .. } => sign_ins::guarded(view)
                .ok_or_else(|| for_now("meh can't reach the internet from here".to_owned()))?,
        };
        let its = to
            .destination()
            .map_err(|error| for_now(error.to_string()))?;
        let key = match &its.key_in {
            None => None,
            Some(name) => {
                let held = view.secrets().get(&SecretId::Export);
                let held = held.ok_or_else(|| for_now(format!("{name} needs its key again")))?;
                Some(key_as_sent(name, held.reveal()))
            }
        };
        Ok(Self {
            http,
            host: its.address.host_str().unwrap_or_default().to_owned(),
            to: its,
            key,
            dialect: match to {
                ExportTo::Sentry { .. } => Dialect::Sentry,
                ExportTo::OpenTelemetry { .. } | ExportTo::Unknown => Dialect::Standard,
            },
        })
    }

    pub(super) async fn post(&self, body: Vec<u8>) -> Result<(), Trouble> {
        let host = &self.host;
        let key = self.to.key_in.clone().zip(self.key.clone());
        let keyed = self.http.with(&self.to.address, key);
        let keyed = keyed.map_err(|error| for_now(error.to_string()))?;
        let asks = self.http.client().post(self.to.address.clone());
        let mut asks = asks.timeout(LONGEST_POST);
        for (name, value) in &self.to.headers {
            asks = asks.header(name, value);
        }
        let asks = asks
            .header(CONTENT_TYPE, "application/x-protobuf")
            .body(body);
        let said = keyed.sends(asks).await.map_err(|error| {
            tracing::warn!("exception.message" = %error.without_url(), "couldn't send a trace");
            for_now(format!("couldn't reach {host}"))
        })?;
        let status = said.status();
        if status.is_success() {
            self.took(&at_most(LARGEST_ANSWER, said).await.unwrap_or_default());
            return Ok(());
        }
        let wait = said.headers().get(RETRY_AFTER).and_then(|wait| {
            let seconds: u64 = wait.to_str().ok()?.trim().parse().ok()?;
            Some(now_ms().saturating_add(seconds.saturating_mul(1000)))
        });
        Err(match status {
            StatusCode::TOO_MANY_REQUESTS => Trouble::ForNow {
                why: format!("{host} is rate limiting meh"),
                until_ms: wait,
            },
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                for_now(format!("{host} didn't accept the key"))
            }
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED => {
                for_now(format!("{host} takes no traces at that address"))
            }
            StatusCode::REQUEST_TIMEOUT => for_now(format!("{host} took too long")),
            _ if status.is_server_error() || status.is_redirection() => Trouble::ForNow {
                why: format!("{host} said {}", status.as_u16()),
                until_ms: wait,
            },
            StatusCode::PAYLOAD_TOO_LARGE => {
                Trouble::WithThis(format!("some of a turn was too large for {host}"))
            }
            _ => {
                let why = at_most(LARGEST_ANSWER, said).await.unwrap_or_default();
                let why = self.without_the_key(&String::from_utf8_lossy(&why));
                let why = why.lines().next().unwrap_or_default().trim();
                let why = &why[..why.floor_char_boundary(LONGEST_REASON)];
                let said = format!("{host} refused a turn: {} {why}", status.as_u16());
                Trouble::WithThis(said.trim_end().to_owned())
            }
        })
    }

    fn without_the_key(&self, said: &str) -> String {
        let key = self.key.as_deref().unwrap_or_default();
        let has_a_scheme = key.contains(' ');
        let parts = key.split_whitespace().skip(usize::from(has_a_scheme));
        parts.fold(said.to_owned(), |said, part| said.replace(part, "[key]"))
    }

    fn took(&self, said: &[u8]) {
        let partly = Response::decode(said).ok().and_then(|said| said.partly);
        if let Some(partly) = partly.filter(|partly| partly.rejected > 0) {
            tracing::warn!(
                rejected = partly.rejected,
                "exception.message" = self.without_the_key(&partly.why),
                "some spans weren't taken"
            );
        }
    }
}
