use crate::{
    devices::{Percent, Shows},
    words,
};
use meh_link::api::{
    Index,
    updates::{Of, Stage, Updating},
};
use meh_proto::{id::DeviceId, profile::Harness};
use std::{collections::BTreeMap, fmt};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Device(DeviceId),
    Agent(Harness),
    Extension(String),
    Skills(String),
    App,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub what: What,
    pub shows: Shows,
    pub words: String,
    pub on: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Turning,
    Waiting,
}

impl fmt::Display for What {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(device) => write!(out, "{device}"),
            Self::Agent(agent) => write!(out, "agent-{}", agent.slug()),
            Self::Extension(extension) => write!(out, "extension-{extension}"),
            Self::Skills(repository) => write!(out, "skills-{repository}"),
            Self::App => write!(out, "app"),
        }
    }
}

impl Row {
    fn new(what: What, name: &str, shows: Shows) -> Self {
        let when = match what {
            What::Agent(_) => "when idle",
            _ => "soon",
        };
        let words = match shows {
            Shows::Ready | Shows::Waiting => format!("{name} updates {when}"),
            Shows::Sending(_) | Shows::Restarting | Shows::Proving => format!("Updating {name}"),
            Shows::Updated => format!("Updated {name}"),
        };
        let on = None;
        Self {
            what,
            shows,
            words,
            on,
        }
    }

    pub fn percent(&self) -> Option<Percent> {
        match self.shows {
            Shows::Sending(percent) => Some(percent),
            _ => None,
        }
    }

    pub fn beside(&self) -> Option<String> {
        let percent = self.percent().map(|percent| format!("{percent}%"));
        percent.or_else(|| self.on.clone())
    }

    pub fn aloud(&self) -> String {
        match self.beside() {
            Some(beside) => format!("{}, {beside}", self.words),
            None => self.words.clone(),
        }
    }

    fn mark(&self) -> Option<Mark> {
        match self.shows {
            Shows::Sending(_) | Shows::Restarting | Shows::Proving => Some(Mark::Turning),
            Shows::Ready | Shows::Waiting => Some(Mark::Waiting),
            Shows::Updated => None,
        }
    }
}

pub fn mark(rows: &[Row]) -> Option<Mark> {
    let marks = rows.iter().filter_map(Row::mark);
    marks.min_by_key(|mark| match mark {
        Mark::Turning => 0,
        Mark::Waiting => 1,
    })
}

fn how_far(index: &Index, device: DeviceId) -> Shows {
    match index.update_of(device).map(|update| update.is) {
        Some(Updating::Arriving { percent, .. } | Updating::Sending { percent, .. }) => {
            Shows::Sending(percent)
        }
        _ => Shows::Restarting,
    }
}

fn waits_after(index: &Index, device: DeviceId) -> Option<String> {
    let Updating::Waits { after, .. } = index.update_of(device)?.is else {
        return None;
    };
    let after = index.state.devices.get(&after?)?;
    Some(after.name.clone())
}

fn shows(stage: &Stage) -> Option<Shows> {
    match stage {
        Stage::Waits => Some(Shows::Waiting),
        Stage::Going => Some(Shows::Restarting),
        Stage::Checking => Some(Shows::Proving),
        Stage::Done => Some(Shows::Updated),
        Stage::Failed | Stage::Unknown => None,
    }
}

pub(crate) fn on_devices(index: &Index, on: &[DeviceId]) -> Option<String> {
    match on {
        [] => None,
        [only] if index.state.devices.contains_key(only) => Some(index.state.device_name(*only)),
        several => Some(words::count(several.len() as u64, "device")),
    }
}

fn agents(index: &Index) -> Vec<Row> {
    let mut all = BTreeMap::<Harness, Vec<(Shows, DeviceId)>>::new();
    for row in &index.underway {
        if let (Of::Agent { agent, on }, Some(shows)) = (&row.of, shows(&row.is)) {
            all.entry(*agent).or_default().push((shows, *on));
        }
    }
    let rows = all.into_iter().filter_map(|(agent, on)| {
        let rank = |shows: &Shows| match shows {
            Shows::Updated => 2,
            Shows::Waiting | Shows::Ready => 1,
            _ => 0,
        };
        let shows = on.iter().map(|(shows, _)| *shows).min_by_key(rank)?;
        let there = on.iter().filter(|(its, _)| *its == shows);
        let there: Vec<_> = there.map(|(_, device)| *device).collect();
        Some(Row {
            on: on_devices(index, &there),
            ..Row::new(What::Agent(agent), agent.name(), shows)
        })
    });
    rows.collect()
}

pub(crate) fn repository_name(index: &Index, repository: &str) -> String {
    let known = index.skills.get(repository).map(|its| its.name.clone());
    let known = known.filter(|name| !name.is_empty());
    known.unwrap_or_else(|| repository.to_owned())
}

fn all_of(index: &Index) -> Vec<Row> {
    let (mut devices, mut others) = (vec![], vec![]);
    for row in &index.underway {
        let Some(shows) = shows(&row.is) else {
            continue;
        };
        match &row.of {
            Of::Device { device } => {
                let shows = match row.is {
                    Stage::Going => how_far(index, *device),
                    _ => shows,
                };
                let name = index.state.device_name(*device);
                let mut its = Row::new(What::Device(*device), &name, shows);
                let after = waits_after(index, *device).filter(|_| shows == Shows::Waiting);
                if let Some(after) = after {
                    its.words = format!("{name} updates after {after}");
                }
                devices.push(its);
            }
            Of::Extension { extension } => {
                let name = index.state.extension_name(extension);
                others.push(Row::new(What::Extension(extension.clone()), &name, shows));
            }
            Of::Skills { repository } => {
                let name = repository_name(index, repository);
                others.push(Row::new(What::Skills(repository.clone()), &name, shows));
            }
            Of::Agent { .. } | Of::Unknown => {}
        }
    }
    devices.extend(agents(index));
    devices.extend(others);
    devices
}

pub fn rows(current: Option<&Index>, app_updates: bool) -> Vec<Row> {
    let mut rows = current.map(all_of).unwrap_or_default();
    let app = app_updates.then(|| Row::new(What::App, "this app", Shows::Restarting));
    rows.extend(app);
    rows
}

pub fn has_updated(index: &Index, of: &Of) -> bool {
    let mut rows = index.underway.iter();
    rows.any(|row| row.of == *of && row.is == Stage::Done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::updates::{Underway, UpdateState},
        keys::DeviceKey,
        pairing::DeviceKind,
        shared::Device,
    };

    fn shown(stages: &[(&str, Stage)], sending: Option<Percent>, app: bool) -> Vec<Row> {
        let mut index = Index::default();
        for (at, (name, is)) in (1..).zip(stages) {
            let device = DeviceId::made_at(at);
            let key = DeviceKey::generate().public();
            let its = Device::new((*name).into(), DeviceKind::Computer, key);
            index.state.devices.insert(device, its);
            index.underway.push(Underway {
                of: Of::Device { device },
                is: is.clone(),
            });
            let is = sending.map(|percent| Updating::Sending {
                version: "0.4.4".into(),
                percent,
            });
            let update = is.map(|is| UpdateState {
                is,
                ..UpdateState::default()
            });
            let updates = index.updates.get_or_insert_default();
            updates.extend(update.map(|update| (device, update)));
        }
        rows(Some(&index), app)
    }

    #[test]
    fn each_device_says_how_far_it_is() {
        let all = [
            ("atlas", Stage::Going),
            ("forge", Stage::Waits),
            ("attic", Stage::Checking),
            ("maximus", Stage::Done),
        ];
        let rows = shown(&all, Some(42), true);
        let said: Vec<_> = rows
            .iter()
            .map(|row| (&*row.words, row.beside(), row.mark()))
            .collect();
        assert_eq!(
            said,
            [
                (
                    "Updating atlas",
                    Some("42%".to_owned()),
                    Some(Mark::Turning)
                ),
                ("forge updates soon", None, Some(Mark::Waiting)),
                ("Updating attic", None, Some(Mark::Turning)),
                ("Updated maximus", None, None),
                ("Updating this app", None, Some(Mark::Turning)),
            ]
        );
        assert_eq!(shown(&all[..1], None, false)[0].shows, Shows::Restarting);
    }

    #[test]
    fn a_device_says_which_one_it_waits_for() {
        let mut index = Index::default();
        let [atlas, forge] = [(1, "atlas"), (2, "forge")].map(|(at, name)| {
            let device = DeviceId::made_at(at);
            let key = DeviceKey::generate().public();
            let its = Device::new(name.into(), DeviceKind::Computer, key);
            index.state.devices.insert(device, its);
            device
        });
        index.underway.push(Underway {
            of: Of::Device { device: forge },
            is: Stage::Waits,
        });
        let mut says = |after| {
            let is = Updating::Waits {
                version: "0.4.4".into(),
                after,
                again_ms: None,
            };
            let update = UpdateState {
                is,
                ..UpdateState::default()
            };
            index.updates = Some([(forge, update)].into());
            rows(Some(&index), false)[0].words.clone()
        };
        assert_eq!(says(Some(atlas)), "forge updates after atlas");
        assert_eq!(says(None), "forge updates soon");
        assert_eq!(says(Some(DeviceId::made_at(3))), "forge updates soon");
    }

    #[test]
    fn the_app_still_says_so_when_what_its_gateway_said_is_old() {
        let rows = rows(None, true);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (&rows[0].what, &*rows[0].words),
            (&What::App, "Updating this app")
        );
    }

    #[test]
    fn what_failed_is_for_the_rows_that_need_you() {
        assert_eq!(shown(&[("atlas", Stage::Failed)], None, false), []);
        assert_eq!(shown(&[("atlas", Stage::Unknown)], None, false), []);
    }

    #[test]
    fn an_agent_is_one_row_that_says_where_it_goes_on() {
        let mut index = Index::default();
        let names = ["atlas", "forge", "attic"];
        let ids = names.map(|name| {
            let id = DeviceId::made_at(name.len() as u64 + u64::from(name.as_bytes()[1]));
            let key = DeviceKey::generate().public();
            let its = Device::new(name.into(), DeviceKind::Computer, key);
            index.state.devices.insert(id, its);
            id
        });
        let agent = Harness::Codex;
        let mut says = |stages: [Stage; 3]| {
            let all = ids.into_iter().zip(stages);
            let all = all.map(|(on, is)| Underway {
                of: Of::Agent { agent, on },
                is,
            });
            index.underway = all.collect();
            let rows = rows(Some(&index), false);
            assert_eq!(rows.len(), 1);
            (rows[0].aloud(), mark(&rows))
        };
        let (codex, turning) = (
            |on: &str| format!("Updating Codex, {on}"),
            Some(Mark::Turning),
        );
        let one = says([Stage::Waits, Stage::Going, Stage::Done]);
        assert_eq!(one, (codex("forge"), turning));
        let two = says([Stage::Going, Stage::Going, Stage::Waits]);
        assert_eq!(two, (codex("2 devices"), turning));
        let waits = says([Stage::Done, Stage::Waits, Stage::Done]);
        assert_eq!(
            waits,
            ("Codex updates when idle, forge".into(), Some(Mark::Waiting))
        );
        let done = says([Stage::Done, Stage::Done, Stage::Done]);
        assert_eq!(done, ("Updated Codex, 3 devices".into(), None));
    }

    #[test]
    fn extensions_and_skills_have_rows_like_devices_have() {
        let mut index = Index::default();
        for (of, is) in [
            (
                Of::Extension {
                    extension: "sentry".into(),
                },
                Stage::Done,
            ),
            (
                Of::Skills {
                    repository: "acme/skills".into(),
                },
                Stage::Going,
            ),
        ] {
            index.underway.push(Underway { of, is });
        }
        let rows = rows(Some(&index), false);
        let said: Vec<_> = rows.iter().map(|row| &*row.words).collect();
        let sentry = format!("Updated {}", index.state.extension_name("sentry"));
        assert_eq!(said, [&*sentry, "Updating acme/skills"]);
    }
}
