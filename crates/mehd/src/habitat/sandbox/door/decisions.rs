use super::Inside;
use crate::http_response::text_response;
use axum::{http::StatusCode, response::Response};

pub const GITHUB: &str = "github.com";
const MOST_REMEMBERED: usize = 256;
const LONGEST_REPORTED: usize = 255;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Refused {
    pub host: String,
    pub port: u16,
    pub why: Why,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum Why {
    #[error("that name leads to this network, not to the internet")]
    NotPublic,
    #[error("this device uses a proxy, so meh can't check where that leads")]
    CantBeChecked,
    #[error("meh only passes on what git asks")]
    NotGit,
    #[error("a sandbox only pushes to its project's repository, not to {0}")]
    AnotherRepository(String),
    #[error("a sandbox only pushes its own branch, not {0}")]
    AnotherBranch(String),
    #[error("meh can't tell what that push would change")]
    Unclear,
    #[error("meh only passes on what's for models, not {0}")]
    NotForModels(String),
}

impl Refused {
    pub fn answer(&self) -> Response {
        text_response(StatusCode::FORBIDDEN, self.why.to_string())
    }
}

fn cut(text: &str) -> String {
    let plain = text.chars().filter(|it| !it.is_control());
    plain.take(LONGEST_REPORTED).collect()
}

impl Why {
    fn cut(self) -> Self {
        match self {
            Self::AnotherRepository(name) => Self::AnotherRepository(cut(&name)),
            Self::AnotherBranch(name) => Self::AnotherBranch(cut(&name)),
            Self::NotForModels(asked) => Self::NotForModels(cut(&asked)),
            why => why,
        }
    }
}

impl Inside {
    pub fn may_push(&self, names: &[String]) -> Result<(), Why> {
        let own = self.keeper.branch(self.lodger.thread);
        let own = own.map(|branch| format!("refs/heads/{branch}"));
        let other = names.iter().find(|name| Some(*name) != own.as_ref());
        other.map_or(Ok(()), |name| Err(Why::AnotherBranch(name.clone())))
    }

    pub fn refuses(&self, host: &str, port: u16, why: Why) -> Refused {
        let refused = Refused {
            host: cut(host),
            port,
            why: why.cut(),
        };
        let is_news = {
            let mut before = self.refused.lock().unwrap();
            before.len() < MOST_REMEMBERED && before.insert(refused.clone())
        };
        if is_news {
            self.keeper.refused(self.lodger.thread, refused.clone());
        }
        refused
    }
}
