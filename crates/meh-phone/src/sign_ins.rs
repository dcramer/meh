use crate::profiles;
use meh_client::sign_ins;
use meh_link::{
    api::{Index, sign_ins::SignInTo},
    shared::Whose,
};
use meh_proto::id::{DeviceId, ProfileId};
use serde_json::json;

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

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::mock::{Mock, Pacing, Scenario};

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
}
