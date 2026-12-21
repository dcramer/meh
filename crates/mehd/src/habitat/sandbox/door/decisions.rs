use super::{ENCRYPTED, Inside};
use crate::{
    harness::model_service::{GetsToItsModels, is_a_model_service, is_or_is_under},
    way::said,
};
use axum::{http::StatusCode, response::Response};
use meh_link::sites::{Says, is_a_name};

pub const GITHUB: &str = "github.com";
const ONLY_DOWNLOADS: &str = "codeload.github.com";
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
    #[error("that isn't the name of a site")]
    NotAName,
    #[error("this site isn't on the list for sandboxes")]
    NotListed,
    #[error("this device has to update meh to follow the rule for this site")]
    UnknownRule,
    #[error("this site isn't open on that port")]
    AnotherPort,
    #[error("a sandbox only reaches sites over https")]
    NotEncrypted,
    #[error("a sandbox gets here only through meh")]
    OnlyThroughMeh,
    #[error("that name leads to this network, not to the internet")]
    NotPublic,
    #[error("this device uses a proxy, so meh can't check where that leads")]
    CantBeChecked,
    #[error("the connection was for another site than it said")]
    AnotherName,
    #[error("meh only passes on what git asks")]
    NotGit,
    #[error("a sandbox only gets to its project's repository, not to {0}")]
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
        said(StatusCode::FORBIDDEN, self.why.to_string())
    }
}

pub enum Wants<'a> {
    Tunnel,
    Repository(&'a str),
    ToPush(&'a [String]),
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
    pub fn decides(&self, host: &str, port: u16, wants: &Wants<'_>) -> Result<(), Refused> {
        let why = match wants {
            Wants::Tunnel => self.why_not_there(host, port),
            Wants::Repository(name) => (!name.eq_ignore_ascii_case(&self.lodger.repository))
                .then(|| Why::AnotherRepository((*name).to_owned())),
            Wants::ToPush(names) => {
                let own = self.keeper.branch(self.lodger.thread);
                let own = own.map(|branch| format!("refs/heads/{branch}"));
                let mut names = names.iter();
                let other = names.find(|name| Some(*name) != own.as_ref());
                other.map(|name| Why::AnotherBranch(name.clone()))
            }
        };
        match why {
            Some(why) => Err(self.refuses(host, port, why)),
            None => Ok(()),
        }
    }

    pub fn refuses_unencrypted(&self, host: &str, port: u16) -> Refused {
        let why = self.why_not_there(host, ENCRYPTED);
        self.refuses(host, port, why.unwrap_or(Why::NotEncrypted))
    }

    fn why_not_there(&self, host: &str, port: u16) -> Option<Why> {
        if !is_a_name(host) {
            return Some(Why::NotAName);
        }
        if let GetsToItsModels::Itself(own) = self.lodger.models
            && own.hosts.contains(&host)
        {
            return (port != ENCRYPTED).then_some(Why::AnotherPort);
        }
        let is_githubs = is_or_is_under(host, GITHUB) && host != ONLY_DOWNLOADS;
        if is_githubs || is_a_model_service(host) {
            return Some(Why::OnlyThroughMeh);
        }
        match self.keeper.sites().says(host, port) {
            Says::Tunnel => None,
            Says::NotListed => Some(Why::NotListed),
            Says::AnotherPort => Some(Why::AnotherPort),
            Says::Unknown => Some(Why::UnknownRule),
        }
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
