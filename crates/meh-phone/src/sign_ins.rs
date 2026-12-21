use crate::profiles::{self, Door};
use meh_client::{
    harness::agent_icon,
    link::Link,
    sign_ins::{self, Logo, Row},
};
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
use serde_json::{Value, json};
use std::time::Duration;
use tokio::task::AbortHandle;

const LIMIT: Duration = Duration::from_secs(10 * 60);
const IN_THE_BROWSER: &str = "Finish in your browser";
const MARKS: [&str; 2] = ["github", "sentry"];
const ANY_OTHER: &str = "plug";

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
    let is_wanted = index.wanted_sign_ins.iter().any(|its| its.to == to);
    is_wanted.then(|| match to {
        SignInTo::Connector { connector } => Goes::ToItsPage(connector),
        SignInTo::Profile { profile, on } => Goes::Asks {
            profile,
            device: on.or_else(|| profiles::signs_in_where(index, profile)),
        },
    })
}

fn icon(logo: &Logo) -> String {
    match logo {
        Logo::Agent(harness) => agent_icon(*harness),
        Logo::Extension(icon) if MARKS.contains(&icon.as_str()) => icon.clone(),
        Logo::Extension(_) | Logo::Site(_) => ANY_OTHER.to_owned(),
    }
}

pub fn view(index: &Index, in_browser: Option<Whose>) -> Value {
    let all = sign_ins::rows(index);
    let is_in_browser = |row: &Row| {
        let there = in_browser.map(|connector| SignInTo::Connector { connector });
        there == Some(row.to)
    };
    let line = match &all[..] {
        [only] if is_in_browser(only) => Some(IN_THE_BROWSER.to_owned()),
        all => sign_ins::line(all),
    };
    let rows = all.iter().map(|row| {
        json!({
            "to": id(row.to),
            "name": row.name,
            "icon": icon(&row.logo),
            "says": row.words(),
            "in_browser": is_in_browser(row),
        })
    });
    json!({"line": line, "rows": rows.collect::<Vec<_>>()})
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
    shows(started.await?.url);
    let Ok(back) = tokio::time::timeout(LIMIT, door.wait()).await else {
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
    use std::path::Path;
    use tokio::{io::AsyncWriteExt as _, net::TcpStream};

    async fn index() -> Index {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        link.index().await.unwrap()
    }

    #[tokio::test]
    async fn each_account_is_a_row_that_leads_to_its_own_sign_in() {
        let mut index = index().await;
        let view = super::view(&index, None);
        assert_eq!(view["line"], "Sign in to 2 accounts");
        let rows = view["rows"].as_array().unwrap();
        let shown = |what: &str| -> Vec<_> { rows.iter().map(|row| row[what].clone()).collect() };
        assert_eq!(shown("name"), ["Work Claude on studio", "Linear"]);
        assert_eq!(shown("icon"), ["agent-claude", "plug"]);

        let to: Vec<_> = shown("to")
            .iter()
            .map(|to| named(to.as_str().unwrap()).unwrap())
            .collect();
        let (SignInTo::Profile { profile, on }, SignInTo::Connector { connector }) = (to[0], to[1])
        else {
            panic!("a profile and a connector: {to:?}");
        };
        let asks = Goes::Asks {
            profile,
            device: on,
        };
        assert_eq!(goes(&index, to[0]), Some(asks));
        assert_eq!(goes(&index, to[1]), Some(Goes::ToItsPage(connector)));

        index.wanted_sign_ins.remove(0);
        assert_eq!(goes(&index, to[0]), None, "it's signed in already");
        assert_eq!(super::view(&index, None)["line"], "Sign in to Linear");
        let view = super::view(&index, Some(connector));
        assert_eq!(view["line"], IN_THE_BROWSER);
        assert_eq!(view["rows"][0]["in_browser"], true);
    }

    #[tokio::test]
    async fn a_connector_is_signed_in_once_its_page_comes_back() {
        let mock = Mock::new(Scenario::SignIns, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        let index = link.index().await.unwrap();
        let connector = index.wanted_sign_ins.iter().find_map(|its| match its.to {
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
        let view = view(&link.index().await.unwrap(), None);
        assert_eq!(view["line"], "Sign in to Work Claude on studio");
    }

    #[test]
    fn the_phone_has_the_mark_of_every_extension_it_names() {
        let icons = Path::new(env!("CARGO_MANIFEST_DIR"));
        let icons = icons.join("../../ios/Meh/Assets.xcassets/Icons");
        for icon in MARKS.into_iter().chain([ANY_OTHER]) {
            let drawing = icons.join(format!("{icon}.imageset/{icon}.svg"));
            assert!(drawing.exists(), "{icon} isn't in the phone's icons");
        }
    }
}
