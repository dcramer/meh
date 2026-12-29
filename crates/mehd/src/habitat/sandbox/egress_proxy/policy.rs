use super::ProxyState;
use axum::{http::StatusCode, response::Response};
use meh_daemon_common::http_response::text_response;

pub const GITHUB: &str = "github.com";
const MAX_RECORDED_BLOCKS: usize = 256;
const MAX_REPORTED_LEN: usize = 255;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BlockedRequest {
    pub host: String,
    pub port: u16,
    pub why: BlockReason,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum BlockReason {
    #[error("that name leads to this network, not to the internet")]
    NotPublic,
    #[error("this device uses a proxy, so meh can't check where that leads")]
    BehindProxy,
    #[error("meh only passes on what git asks")]
    NotGit,
    #[error("a sandbox only pushes to its project's repository, not to {0}")]
    AnotherRepository(String),
    #[error("a sandbox only pushes its own branch, not {0}")]
    AnotherBranch(String),
    #[error("meh can't tell what that push would change")]
    UnreadablePushRefs,
    #[error("meh only passes on what's for models, not {0}")]
    NotForModels(String),
}

impl BlockedRequest {
    pub fn into_response(&self) -> Response {
        text_response(StatusCode::FORBIDDEN, self.why.to_string())
    }
}

fn sanitize_and_truncate(text: &str) -> String {
    let plain = text.chars().filter(|ch| !ch.is_control());
    plain.take(MAX_REPORTED_LEN).collect()
}

impl BlockReason {
    fn truncate(self) -> Self {
        match self {
            Self::AnotherRepository(name) => Self::AnotherRepository(sanitize_and_truncate(&name)),
            Self::AnotherBranch(name) => Self::AnotherBranch(sanitize_and_truncate(&name)),
            Self::NotForModels(request) => Self::NotForModels(sanitize_and_truncate(&request)),
            reason => reason,
        }
    }
}

impl ProxyState {
    pub fn check_push_refs(&self, ref_names: &[String]) -> Result<(), BlockReason> {
        let own = self.host.branch(self.config.thread);
        let own = own.map(|branch| format!("refs/heads/{branch}"));
        let other = ref_names.iter().find(|name| Some(*name) != own.as_ref());
        other.map_or(Ok(()), |name| Err(BlockReason::AnotherBranch(name.clone())))
    }

    pub fn record_blocked(&self, host: &str, port: u16, why: BlockReason) -> BlockedRequest {
        let blocked = BlockedRequest {
            host: sanitize_and_truncate(host),
            port,
            why: why.truncate(),
        };
        let is_new = {
            let mut seen = self.blocked.lock().unwrap();
            seen.len() < MAX_RECORDED_BLOCKS && seen.insert(blocked.clone())
        };
        if is_new {
            self.host.on_blocked(self.config.thread, blocked.clone());
        }
        blocked
    }
}
