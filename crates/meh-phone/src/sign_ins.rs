use crate::profiles;
use meh_client::{door::Door, link::Link, sign_ins};
use meh_link::{
    api::{
        Hidden, Index,
        connectors::{FinishSignIn, StartSignIn},
        sign_ins::SignInTo,
    },
    client::ClientError,
    shared::Whose,
};
use meh_proto::id::{DeviceId, ProfileId};
use serde_json::json;
use std::time::Duration;
use tokio::task::AbortHandle;

const LIMIT: Duration = Duration::from_secs(10 * 60);

pub struct InBrowser {
    pub to: Whose,
    pub task: AbortHandle,
}

impl Drop for InBrowser {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Goes {
    Asks {
        profile: ProfileId,
        device: Option<DeviceId>,
    },
    ToItsPage(Whose),
}

pub fn goes(index: &Index, to: SignInTo) -> Option<Goes> {
    let is_wanted = sign_ins::wanted(index).any(|its| its == to);
    is_wanted.then(|| match to {
        SignInTo::Connector { connector } => Goes::ToItsPage(connector),
        SignInTo::Profile { profile, on } => Goes::Asks {
            profile,
            device: on.or_else(|| profiles::signs_in_where(index, profile)),
        },
    })
}

pub fn id(to: SignInTo) -> String {
    json!(to).to_string()
}

pub fn named(id: &str) -> Option<SignInTo> {
    serde_json::from_str(id).ok()
}

pub async fn signs_in(
    link: Link,
    connector: Whose,
    shows: impl FnOnce(String),
) -> Result<(), ClientError> {
    let door = Door::open().await;
    let door = door.map_err(|error| ClientError::GaveUp(error.to_string()))?;
    let redirect = door.redirect();
    let started = link.ask(StartSignIn {
        connector,
        redirect,
    });
    let page = started.await?.url;
    shows(page.clone());
    let Ok(back) = tokio::time::timeout(LIMIT, door.answer_to(&page)).await else {
        return Ok(());
    };
    let back = back.map_err(|error| ClientError::GaveUp(error.to_string()))?;
    let back = Hidden(back);
    link.ask(FinishSignIn { connector, back }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::mock::{Mock, Pacing, Scenario};
    use tokio::{io::AsyncWriteExt as _, net::TcpStream};

    async fn index() -> Index {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        link.index().await.unwrap()
    }

    #[tokio::test]
    async fn each_account_leads_to_its_own_sign_in() {
        let mut index = index().await;
        let all: Vec<_> = sign_ins::wanted(&index).collect();
        let [
            SignInTo::Profile { profile, on },
            SignInTo::Connector { connector },
        ] = all[..]
        else {
            panic!("a profile and a connector: {all:?}");
        };
        let asks = Goes::Asks {
            profile,
            device: on,
        };
        assert_eq!(goes(&index, all[0]), Some(asks));
        assert_eq!(goes(&index, all[1]), Some(Goes::ToItsPage(connector)));
        index.todos.clear();
        assert_eq!(goes(&index, all[0]), None, "it's signed in already");
    }

    #[tokio::test]
    async fn a_connector_is_signed_in_once_its_page_comes_back() {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        let index = link.index().await.unwrap();
        let connector = sign_ins::wanted(&index).find_map(|to| match to {
            SignInTo::Connector { connector } => Some(connector),
            SignInTo::Profile { .. } => None,
        });
        let visits = |url: String| {
            tokio::spawn(async move {
                let (site, asked) = url
                    .strip_prefix("http://")
                    .unwrap()
                    .split_once('/')
                    .unwrap();
                let mut there = TcpStream::connect(site).await.unwrap();
                let asked = format!("GET /{asked} HTTP/1.1\r\n\r\n");
                there.write_all(asked.as_bytes()).await.unwrap();
            });
        };
        signs_in(link.clone(), connector.unwrap(), visits)
            .await
            .unwrap();
        let index = link.index().await.unwrap();
        let left: Vec<_> = sign_ins::wanted(&index).collect();
        assert!(matches!(left[..], [SignInTo::Profile { .. }]), "{left:?}");
    }
}
