use super::NewVersion;
use crate::{
    api::{Handout, Index, Step, WorkerInfo},
    release::{Version, name as version_name},
};
use meh_proto::id::DeviceId;
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeMap;

pub type Updates = BTreeMap<DeviceId, UpdateState>;
pub type Percent = u8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    Update,
    TryAgain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failing {
    NotSent,
    NotInstalled,
    DidntWork,
    RolledBack,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "when", rename_all = "snake_case")]
pub enum Again {
    At { at_ms: u64 },
    WithinADay,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Updating {
    Ready {
        version: String,
        is_same_number: bool,
    },
    Out {
        version: String,
    },
    Downloads {
        version: String,
    },
    Installs {
        version: String,
    },
    Arriving {
        version: String,
        percent: Percent,
    },
    Waits {
        version: String,
        after: Option<DeviceId>,
        again_ms: Option<u64>,
    },
    Sending {
        version: String,
        percent: Percent,
    },
    Restarting {
        version: String,
    },
    Proving,
    Failed {
        version: String,
        how: Failing,
        why: String,
        #[serde(default, deserialize_with = "if_known")]
        again: Option<Again>,
        at_ms: Option<u64>,
    },
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateState {
    pub is: Updating,
    #[serde(deserialize_with = "if_known")]
    pub can: Option<Act>,
    pub when_its_back: bool,
}

fn if_known<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    from: D,
) -> Result<Option<T>, D::Error> {
    let said = Option::<Value>::deserialize(from)?;
    Ok(said.and_then(|said| serde_json::from_value(said).ok()))
}

fn read(version: &str) -> Option<Version> {
    version.parse().ok()
}

impl Updating {
    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Ready { version, .. }
            | Self::Out { version }
            | Self::Downloads { version }
            | Self::Installs { version }
            | Self::Arriving { version, .. }
            | Self::Waits { version, .. }
            | Self::Sending { version, .. }
            | Self::Restarting { version }
            | Self::Failed { version, .. } => Some(version),
            Self::Proving | Self::Unknown => None,
        }
    }

    pub fn why_it_failed(&self) -> Option<String> {
        let Updating::Failed {
            version, how, why, ..
        } = self
        else {
            return None;
        };
        Some(match how {
            Failing::RolledBack => {
                let version = version_name(version);
                format!("{version} {why}, so meh rolled it back.")
            }
            _ => why.clone(),
        })
    }

    pub fn failure(&self) -> Option<String> {
        let Updating::Failed {
            version,
            how,
            again,
            ..
        } = self
        else {
            return None;
        };
        let (why, version) = (self.why_it_failed()?, version_name(version));
        let said = match how {
            Failing::RolledBack => why,
            Failing::DidntWork => format!("{version} didn't work. {why}"),
            Failing::NotSent => format!("{version} couldn't be sent. {why}"),
            Failing::NotInstalled | Failing::Unknown => format!("{version} is out. {why}"),
        };
        Some(match (how, again) {
            (_, None | Some(Again::At { .. })) => said,
            (Failing::RolledBack, _) => format!("{said} It'll try again within a day."),
            _ => format!("{said}. It'll try again within a day."),
        })
    }

    fn by_the_gateway(info: &WorkerInfo, handout: &Handout) -> Self {
        let Handout {
            version,
            step,
            percent,
            after,
            problem,
            again_ms,
        } = handout.clone();
        match (step, problem) {
            (Step::Arriving, _) => Self::Arriving { version, percent },
            (Step::Sending, _) => Self::Sending { version, percent },
            (Step::Ready, _) => Self::Ready {
                is_same_number: read(&info.update.release) == read(&version),
                version,
            },
            (Step::Waiting | Step::Other, Some(why)) => Self::Failed {
                version,
                how: Failing::NotSent,
                why,
                again: again_ms.map(|at_ms| Again::At { at_ms }),
                at_ms: None,
            },
            (Step::Waiting | Step::Other, None) => Self::Waits {
                version,
                after,
                again_ms,
            },
        }
    }

    pub fn by_itself(new: &NewVersion, is_automatic: bool) -> Self {
        let version = new.version.clone();
        let Some(why) = new.rolled_back.clone().or_else(|| new.problem.clone()) else {
            return match (new.was_sent, is_automatic) {
                (true, _) => Self::Installs { version },
                (false, true) => Self::Downloads { version },
                (false, false) => Self::Out { version },
            };
        };
        let how = match (&new.rolled_back, new.is_given_up()) {
            (Some(_), _) => Failing::RolledBack,
            (None, true) => Failing::DidntWork,
            (None, false) => Failing::NotInstalled,
        };
        let downloads_again = is_automatic && !new.was_sent;
        let tries_again = match how {
            Failing::RolledBack => downloads_again,
            _ => new.again_ms.is_some() && !new.is_given_up() && (downloads_again || new.was_sent),
        };
        Self::Failed {
            version,
            how,
            why,
            again: tries_again.then_some(Again::WithinADay),
            at_ms: new.failed_ms,
        }
    }

    fn can(&self, new: Option<&NewVersion>) -> Option<Act> {
        match self {
            Self::Ready { .. } | Self::Out { .. } => Some(Act::Update),
            Self::Waits { again_ms, .. } => again_ms.map(|_| Act::TryAgain),
            Self::Failed {
                how: Failing::NotSent,
                again,
                ..
            } => again.map(|_| Act::TryAgain),
            Self::Failed { .. } => {
                let is_given_up = new.is_some_and(NewVersion::is_given_up);
                (!is_given_up).then_some(Act::TryAgain)
            }
            _ => None,
        }
    }
}

impl UpdateState {
    pub fn of(index: &Index, device: DeviceId, handout: Option<&Handout>) -> Option<Self> {
        let info = index.workers.get(&device)?;
        let new = info.update.next.as_ref();
        let goes_on = |is| {
            Some(Self {
                is,
                ..Self::default()
            })
        };
        if info.update.is_restarting {
            let version = new.map(|new| new.version.clone());
            let version = version.or_else(|| handout.map(|its| its.version.clone()));
            let version = version.unwrap_or_default();
            return goes_on(Updating::Restarting { version });
        }
        if info.update.is_proving && info.online {
            return goes_on(Updating::Proving);
        }
        let is = match (handout, new) {
            (Some(handout), _) => Updating::by_the_gateway(info, handout),
            (None, new) => Updating::by_itself(new?, !index.state.no_updates),
        };
        Some(Self {
            can: is.can(new).filter(|_| info.online),
            when_its_back: !info.online && !matches!(is, Updating::Ready { .. }),
            is,
        })
    }

    pub fn has_failed(&self) -> bool {
        matches!(self.is, Updating::Failed { .. }) && !self.when_its_back
    }

    pub fn goes_by_itself(&self) -> bool {
        use Updating::{Arriving, Downloads, Installs, Sending, Waits};
        let goes = matches!(
            self.is,
            Arriving { .. } | Downloads { .. } | Installs { .. } | Sending { .. } | Waits { .. }
        );
        goes && !self.when_its_back
    }
}

impl Index {
    pub fn update_of(&self, device: DeviceId) -> Option<UpdateState> {
        match &self.updates {
            Some(updates) => updates.get(&device).cloned(),
            None => {
                let handouts = self.handouts.as_ref();
                let handout = handouts.and_then(|all| all.get(&device));
                UpdateState::of(self, device, handout)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_a_newer_gateway_offers_or_says_about_the_next_try_doesnt_hide_the_rest() {
        let failed = |again: Value, can: &str| {
            let is = json!({
                "step": "failed", "version": "0.4.4", "how": "not_sent", "why": "no", "again": again,
            });
            serde_json::from_value::<UpdateState>(json!({"is": is, "can": can})).unwrap()
        };
        let again = |update: &UpdateState| match &update.is {
            Updating::Failed { again, .. } => *again,
            _ => panic!("{update:?}"),
        };
        let newer = failed(json!({"when": "tonight"}), "postpone");
        assert_eq!((again(&newer), newer.can), (None, None));
        let known = failed(json!({"when": "at", "at_ms": 7}), "try_again");
        assert_eq!(again(&known), Some(Again::At { at_ms: 7 }));
        assert_eq!(known.can, Some(Act::TryAgain));
        let sent = serde_json::to_value(&known).unwrap();
        assert_eq!(serde_json::from_value::<UpdateState>(sent).unwrap(), known);
    }
}
