pub mod advanced;

use crate::link::{Asked, Link};
use meh_link::{
    api::{
        connectors::{ChangeConnector, RemoveConnector},
        exports::RemoveExport,
        extensions::{PinPage, TurnOption},
        living_artifacts::PinLivingArtifact,
        members::{
            RemoveDevice, ReplaceDevice, ResumeDevice, SettleQuestion, SuspendDevice, TurnScope,
        },
        profiles::{GroupProfile, RemoveProfile, RenameProfile},
        projects::RemoveProject,
        provider_keys::{TurnKeysAgent, TurnKeysModels},
        settings::{Change, ChangeSettings, SetHeardAs, SetWord},
        updates::UseChannel,
    },
    shared::{State, setting::CantSet},
};
use serde::{Deserialize, Serialize};

macro_rules! wanted {
    ($($request:ident),* $(,)?) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Wanted {
            Changes(Vec<Change>),
            $($request($request)),*
        }

        $(impl From<$request> for Wanted {
            fn from(asked: $request) -> Self {
                Self::$request(asked)
            }
        })*

        impl Wanted {
            pub fn show(&self, state: &mut State, now_ms: u64) -> Result<(), CantSet> {
                match self {
                    Self::Changes(changes) => {
                        let mut changes = changes.iter();
                        changes.try_for_each(|change| state.show(change, now_ms))
                    }
                    $(Self::$request(asked) => state.show(asked, now_ms)),*
                }
            }

            #[expect(clippy::disallowed_methods, reason = "the queue sends it")]
            pub fn send(self, link: &Link) -> Asked<()> {
                match self {
                    Self::Changes(changes) => link.set(ChangeSettings { changes }),
                    $(Self::$request(asked) => link.set(asked)),*
                }
            }
        }
    };
}

wanted!(
    UseChannel,
    SuspendDevice,
    ResumeDevice,
    TurnScope,
    SettleQuestion,
    RemoveDevice,
    ReplaceDevice,
    RemoveProject,
    RenameProfile,
    GroupProfile,
    RemoveProfile,
    ChangeConnector,
    RemoveConnector,
    RemoveExport,
    TurnKeysAgent,
    TurnKeysModels,
    SetWord,
    SetHeardAs,
    PinPage,
    PinLivingArtifact,
    TurnOption,
);

impl Wanted {
    pub fn seen_in(self, state: &State) -> Self {
        match self {
            Self::ResumeDevice(asked) => asked.seen_in(state).into(),
            Self::SettleQuestion(asked) => asked.seen_in(state).into(),
            other => other,
        }
    }
}

impl From<Change> for Wanted {
    fn from(change: Change) -> Self {
        match change {
            Change::KeyAgent {
                key,
                agent,
                profile,
                on,
            } => Self::TurnKeysAgent(TurnKeysAgent {
                key,
                agent,
                profile,
                on,
            }),
            Change::KeyModels { key, models, on } => {
                Self::TurnKeysModels(TurnKeysModels { key, models, on })
            }
            Change::Word { word, on } => Self::SetWord(SetWord { word, on }),
            Change::HeardAs { word, heard, on } => Self::SetHeardAs(SetHeardAs { word, heard, on }),
            change => Self::Changes(vec![change]),
        }
    }
}

impl From<Vec<Change>> for Wanted {
    fn from(changes: Vec<Change>) -> Self {
        Self::Changes(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::{Endpoint as _, Scope};
    use meh_link::{keys::DeviceKey, pairing::DeviceKind, shared::Device};
    use meh_proto::{
        id::{DeviceId, KeyId, ProfileId},
        profile::Harness,
    };

    #[test]
    fn a_change_to_a_key_goes_by_the_request_that_a_phone_may_make() {
        let key = KeyId::made_at(1);
        let turns = Wanted::from(Change::KeyAgent {
            key,
            agent: Harness::Codex,
            profile: ProfileId::made_at(1),
            on: false,
        });
        assert!(matches!(turns, Wanted::TurnKeysAgent(its) if its.key == key && !its.on));
        let models = Wanted::from(Change::KeyModels {
            key,
            models: ["glm".to_owned()].into(),
            on: true,
        });
        assert!(matches!(models, Wanted::TurnKeysModels(its) if its.key == key && its.on));
        let scopes = [TurnKeysAgent::SCOPE, TurnKeysModels::SCOPE];
        assert_eq!(scopes, [Scope::Manage; 2]);
    }

    #[test]
    fn a_change_to_words_goes_by_the_request_that_a_phone_may_make() {
        let added = Wanted::from(Change::Word {
            word: "Cramer".into(),
            on: true,
        });
        assert!(matches!(added, Wanted::SetWord(its) if its.word == "Cramer" && its.on));
        let heard = Wanted::from(Change::HeardAs {
            word: "Cramer".into(),
            heard: "Kramer".into(),
            on: true,
        });
        assert!(
            matches!(heard, Wanted::SetHeardAs(its) if its.word == "Cramer" && its.heard == "Kramer" && its.on)
        );
        assert_eq!([SetWord::SCOPE, SetHeardAs::SCOPE], [Scope::Manage; 2]);
    }

    #[test]
    fn a_switch_shows_at_once_and_only_an_app_may_turn_it() {
        assert_eq!(TurnScope::SCOPE, Scope::App);
        let device = DeviceId::made_at(1);
        let mut state = State::default();
        let phone = Device::new(
            "phone".into(),
            DeviceKind::Phone,
            DeviceKey::generate().public(),
        );
        state.devices.insert(device, phone);
        let scope = Scope::Manage;
        for on in [false, true] {
            let turns = Wanted::from(TurnScope { device, scope, on });
            turns.show(&mut state, 1).unwrap();
            assert_eq!(state.devices[&device].switches(), [(scope, on)].into());
        }
    }
}
