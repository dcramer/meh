use crate::gateway::{GatewayError, base::work::Failed};

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Trouble {
    #[error("{0} isn't signed in. Sign in under Settings > Extensions")]
    SignedOut(&'static str),
    #[error("couldn't reach {0}")]
    Unreachable(&'static str),
    #[error("{0} is rate limiting meh, so this may be out of date")]
    Limited(&'static str),
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    NotFound(String),
}

pub type Result<T> = std::result::Result<T, Trouble>;

impl From<Trouble> for GatewayError {
    fn from(trouble: Trouble) -> Self {
        Self::Worker(trouble.to_string().into())
    }
}

impl From<Trouble> for Failed {
    fn from(trouble: Trouble) -> Self {
        GatewayError::from(trouble).into()
    }
}
