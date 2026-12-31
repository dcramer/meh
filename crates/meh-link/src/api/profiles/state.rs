use crate::{api::Index, placement};
use meh_proto::{id::ProfileId, profile::Model, quota::Reading};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const NEARLY_NOTHING: f64 = 1.0;
const WHEN_NOBODY_KNOWS: f64 = 50.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Room {
    Left {
        percent: f64,
        window: String,
        as_of_ms: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resets_at_ms: Option<u64>,
    },
    Out {
        until_ms: u64,
    },
    PerUse,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Meter {
    #[serde(flatten)]
    pub reading: Reading,
    #[serde(default)]
    pub left_percent: Option<f64>,
    #[serde(default)]
    pub is_for_any_model: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileState {
    pub needs_sign_in: bool,
    pub room: Room,
    pub meters: Vec<Meter>,
    pub is_limited_by_model: bool,
    pub models: BTreeMap<String, Room>,
}

impl Room {
    pub fn is_out(&self) -> bool {
        matches!(self, Self::Out { .. })
    }

    pub fn has_reset(&self, now_ms: u64) -> bool {
        match self {
            Self::Left { resets_at_ms, .. } => resets_at_ms.is_some_and(|at| at <= now_ms),
            Self::Out { until_ms } => *until_ms <= now_ms,
            Self::PerUse | Self::Unknown => false,
        }
    }

    pub fn rank(&self) -> f64 {
        match self {
            Self::Left { percent, .. } => *percent,
            Self::PerUse | Self::Unknown => WHEN_NOBODY_KNOWS,
            Self::Out { .. } => -1.0,
        }
    }

    fn tightest<'a>(readings: impl IntoIterator<Item = &'a Reading>, now_ms: u64) -> Self {
        let readings = readings.into_iter();
        let left = readings.filter_map(|its| Some((its.left_percent(now_ms)?, its)));
        let Some((percent, tightest)) = left.min_by(|a, b| a.0.total_cmp(&b.0)) else {
            return Self::Unknown;
        };
        match tightest.resets_at_ms {
            Some(until_ms) if percent < NEARLY_NOTHING => Self::Out { until_ms },
            _ => Self::Left {
                percent,
                window: tightest.window.clone(),
                as_of_ms: tightest.as_of_ms,
                resets_at_ms: tightest.resets_at_ms,
            },
        }
    }

    fn of_model(model: &Model, readings: &[Reading], now_ms: u64) -> Self {
        let words = [model.id.to_lowercase(), model.name.to_lowercase()];
        let own = readings.iter().filter(|reading| {
            let limit = reading.limit_name().to_lowercase();
            let names = || limit.split(" and ");
            let is_in = |word: &String| names().any(|its| its.contains(word) || word.contains(its));
            !reading.is_general() && words.iter().any(|word| !word.is_empty() && is_in(word))
        });
        Self::tightest(own, now_ms)
    }
}

fn for_any_model(readings: &[Reading], now_ms: u64) -> Vec<&Reading> {
    let general: Vec<_> = readings.iter().filter(|its| its.is_general()).collect();
    if !general.is_empty() {
        return general;
    }
    let limited_by = |limit: &str| {
        let its = readings.iter().filter(|its| its.limit == limit);
        its.collect::<Vec<_>>()
    };
    let room = |limit: &str| Room::tightest(limited_by(limit), now_ms).rank();
    let limits = readings.iter().map(|its| its.limit.as_str());
    let most = limits.reduce(|a, b| if room(b) > room(a) { b } else { a });
    most.map_or_else(Vec::new, limited_by)
}

fn needs_sign_in(index: &Index, profile: ProfileId) -> bool {
    if let Some(its) = index.state.profiles.get(&profile)
        && its.account.is_oauth_provider()
        && let Some(key) = its.account.provider_key()
    {
        return index.oauth_expired.contains(&key);
    }
    let workers = index.workers.iter();
    let mut could = workers
        .filter(|(id, _)| placement::could_run(index, **id, profile))
        .peekable();
    could.peek().is_some() && could.all(|(_, info)| !info.is_signed_in_any_habitat(profile))
}

impl ProfileState {
    pub(in crate::api) fn of(index: &Index, id: ProfileId, now_ms: u64) -> Option<Self> {
        let pays_per_use = index.state.pays_per_use(index.state.profiles.get(&id)?);
        let readings = index.quotas.get(&id).map_or(&[][..], |all| all);
        let general = for_any_model(readings, now_ms);
        let models = index.models.get(&id).into_iter().flat_map(|its| &its.all);
        let models = models.map(|its| {
            let room = Room::of_model(&its.model, readings, now_ms);
            (its.model.id.clone(), room)
        });
        let meters = readings.iter().map(|its| Meter {
            reading: its.clone(),
            left_percent: its.left_percent(now_ms),
            is_for_any_model: general.contains(&its),
        });
        Some(Self {
            needs_sign_in: needs_sign_in(index, id),
            meters: meters.collect(),
            room: match pays_per_use {
                true => Room::PerUse,
                false => Room::tightest(general, now_ms),
            },
            is_limited_by_model: !pays_per_use && !readings.iter().any(Reading::is_general),
            models: models.filter(|(_, room)| *room != Room::Unknown).collect(),
        })
    }

    pub fn known_room(&self, now_ms: u64) -> Option<Room> {
        if matches!(self.room, Room::Left { .. } | Room::Out { .. }) {
            return Some(self.room.clone());
        }
        let general = self.meters.iter().filter(|its| its.is_for_any_model);
        let room = Room::tightest(general.map(|its| &its.reading), now_ms);
        (room != Room::Unknown).then_some(room)
    }

    pub fn room_of(&self, model: &str) -> Room {
        self.models.get(model).cloned().unwrap_or_default()
    }

    pub fn has_a_limit_for_each_model(&self) -> bool {
        self.is_limited_by_model && !self.models.is_empty()
    }

    pub fn tighter_room_of(&self, model: &str) -> Option<&Room> {
        let own = self.models.get(model)?;
        (self.has_a_limit_for_each_model() || own.rank() < self.room.rank()).then_some(own)
    }

    pub fn room_with(&self, model: &str) -> &Room {
        let own = self.models.get(model);
        own.filter(|_| self.is_limited_by_model)
            .unwrap_or(&self.room)
    }
}
