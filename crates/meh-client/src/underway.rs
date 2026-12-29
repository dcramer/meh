use crate::{
    devices::{Percent, Shows},
    extensions,
    todos::{self, Logo},
};
use meh_link::{
    api::{
        Index,
        updates::{Stage, UpdateProgress, UpdateTarget, Updating},
    },
    release::{Version, name as version_name},
    shared::SkillOrigin,
};
use meh_proto::{id::DeviceId, profile::Harness};
use std::{collections::BTreeMap, fmt};

const WAITS: &str = "Waiting to update";
const GOES: &str = "Updating";
pub(crate) const DONE: &str = "Updated";
pub(crate) const MEH: &str = "meh-face";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Device(DeviceId),
    Agent(Harness),
    NewAgent(Harness),
    Extension(String),
    Skills(SkillOrigin),
    App,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub what: What,
    pub logo: Logo,
    pub name: String,
    pub version: Option<String>,
    pub shows: Shows,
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
            Self::NewAgent(agent) => write!(out, "new-agent-{}", agent.slug()),
            Self::Extension(extension) => write!(out, "extension-{extension}"),
            Self::Skills(from) => write!(out, "skills-{from}"),
            Self::App => write!(out, "app"),
        }
    }
}

impl Row {
    pub fn percent(&self) -> Option<Percent> {
        match self.shows {
            Shows::Sending(percent) => Some(percent),
            _ => None,
        }
    }

    pub fn status(&self) -> String {
        if let Some(on) = &self.on {
            return on.clone();
        }
        match self.shows {
            Shows::Ready | Shows::Waiting => WAITS.to_owned(),
            Shows::Sending(percent) => format!("{percent}%"),
            Shows::Restarting | Shows::Proving => GOES.to_owned(),
            Shows::Updated => DONE.to_owned(),
        }
    }

    pub fn aloud(&self) -> String {
        let goes = self.percent().map(|_| GOES.to_owned());
        let said = [Some(self.name.clone()), self.version.clone(), goes];
        let said = said.into_iter().flatten().chain([self.status()]);
        said.collect::<Vec<_>>().join(", ")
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

fn shows(row: &UpdateProgress) -> Option<Shows> {
    match row.is {
        Stage::Waits => Some(Shows::Waiting),
        Stage::Going => Some(Shows::Restarting),
        Stage::Checking => Some(Shows::Proving),
        Stage::Done if row.installs => Some(Shows::Updated),
        Stage::Done | Stage::Failed | Stage::Unknown => None,
    }
}

fn device_of(row: &UpdateProgress) -> Option<DeviceId> {
    match row.of {
        UpdateTarget::Agent { on, .. } => Some(on),
        _ => None,
    }
}

fn agents(index: &Index) -> Vec<Row> {
    let mut all = BTreeMap::<(Harness, bool), Vec<(Shows, &UpdateProgress)>>::new();
    for row in &index.underway {
        if let (UpdateTarget::Agent { agent, .. }, Some(shows)) = (&row.of, shows(row)) {
            all.entry((*agent, row.installs))
                .or_default()
                .push((shows, row));
        }
    }
    let rows = all.into_iter().filter_map(|((agent, installs), on)| {
        let rank = |shows: &Shows| match shows {
            Shows::Updated => 2,
            Shows::Waiting | Shows::Ready => 1,
            _ => 0,
        };
        let shows = on.iter().map(|(shows, _)| *shows).min_by_key(rank)?;
        let there = on.iter().filter(|(its, _)| *its == shows);
        if installs {
            let there: Vec<_> = there.filter_map(|(_, row)| device_of(row)).collect();
            let does = match shows {
                Shows::Updated => "Installed",
                _ => "Installing",
            };
            return Some(Row {
                what: What::NewAgent(agent),
                logo: Logo::Agent(agent),
                name: format!("{does} {}", agent.name()),
                version: None,
                shows,
                on: Some(todos::which(index, &there)),
            });
        }
        let versions = there.filter_map(|(_, row)| row.version.as_ref());
        let newest = versions.max_by_key(|version| version.parse::<Version>().ok());
        Some(Row {
            what: What::Agent(agent),
            logo: Logo::Agent(agent),
            name: agent.name().to_owned(),
            version: newest.cloned(),
            shows,
            on: None,
        })
    });
    rows.collect()
}

pub(crate) fn source_name(index: &Index, from: &SkillOrigin) -> String {
    let known = index.skill_source(from).map(|its| its.name.clone());
    known.unwrap_or_else(|| from.to_string())
}

fn all_of(index: &Index) -> Vec<Row> {
    let (mut devices, mut others) = (vec![], vec![]);
    for row in &index.underway {
        let Some(shows) = shows(row) else {
            continue;
        };
        let version = row.version.clone();
        match &row.of {
            UpdateTarget::Device { device } => devices.push(Row {
                what: What::Device(*device),
                logo: Logo::Device(*device),
                name: index.state.device_name(*device),
                version: version.map(|its| version_name(&its)),
                shows: match row.is {
                    Stage::Going => how_far(index, *device),
                    _ => shows,
                },
                on: None,
            }),
            UpdateTarget::Extension { extension } => others.push(Row {
                what: What::Extension(extension.clone()),
                logo: Logo::Extension(extensions::icon_of(&index.state, extension)),
                name: index.state.extension_name(extension),
                version,
                shows,
                on: None,
            }),
            UpdateTarget::Skills { from } => others.push(Row {
                what: What::Skills(from.clone()),
                logo: todos::logo_of_skills(index, from),
                name: source_name(index, from),
                version,
                shows,
                on: None,
            }),
            UpdateTarget::Agent { .. } | UpdateTarget::Unknown => {}
        }
    }
    devices.extend(agents(index));
    devices.extend(others);
    devices
}

pub fn rows(current: Option<&Index>, app_goes_to: Option<Version>) -> Vec<Row> {
    let mut rows = current.map(all_of).unwrap_or_default();
    rows.extend(app_goes_to.map(|version| Row {
        what: What::App,
        logo: Logo::Extension(MEH.to_owned()),
        name: "This app".to_owned(),
        version: Some(version.name()),
        shows: Shows::Restarting,
        on: None,
    }));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::{
        api::updates::UpdateState, keys::DeviceKey, pairing::DeviceKind, shared::Device,
    };

    fn shown(stages: &[(&str, Stage)], sending: Option<Percent>, app: Option<Version>) -> Vec<Row> {
        let mut index = Index::default();
        for (at, (name, is)) in (1..).zip(stages) {
            let device = DeviceId::made_at(at);
            let key = DeviceKey::generate().public();
            let its = Device::new((*name).into(), DeviceKind::Computer, key);
            index.state.devices.insert(device, its);
            index.underway.push(UpdateProgress {
                of: UpdateTarget::Device { device },
                is: is.clone(),
                version: Some("0.4.4".into()),
                installs: false,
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
    fn each_device_says_how_far_it_is_until_its_done() {
        let all = [
            ("atlas", Stage::Going),
            ("forge", Stage::Waits),
            ("attic", Stage::Checking),
            ("maximus", Stage::Done),
        ];
        let rows = shown(&all, Some(42), "0.4.4".parse().ok());
        assert_eq!(rows[0].status(), "42%");
        let said: Vec<_> = rows.iter().map(|row| (row.aloud(), row.mark())).collect();
        assert_eq!(
            said,
            [
                (
                    "atlas, 0.4.4, Updating, 42%".to_owned(),
                    Some(Mark::Turning)
                ),
                (
                    "forge, 0.4.4, Waiting to update".to_owned(),
                    Some(Mark::Waiting)
                ),
                ("attic, 0.4.4, Updating".to_owned(), Some(Mark::Turning)),
                ("This app, 0.4.4, Updating".to_owned(), Some(Mark::Turning)),
            ]
        );
        assert_eq!(shown(&all[..1], None, None)[0].shows, Shows::Restarting);
    }

    #[test]
    fn the_app_still_says_so_when_what_its_gateway_said_is_old() {
        let rows = rows(None, "0.4.4".parse().ok());
        assert_eq!(rows.len(), 1);
        assert_eq!((&rows[0].what, &*rows[0].name), (&What::App, "This app"));
    }

    #[test]
    fn what_failed_is_for_the_rows_that_need_you() {
        assert_eq!(shown(&[("atlas", Stage::Failed)], None, None), []);
        assert_eq!(shown(&[("atlas", Stage::Unknown)], None, None), []);
    }

    #[test]
    fn an_agent_that_installs_is_one_row_that_says_where() {
        let mut index = Index::default();
        let ids = [("atlas", 1), ("forge", 2)].map(|(name, at)| {
            let id = DeviceId::made_at(at);
            let key = DeviceKey::generate().public();
            let its = Device::new(name.into(), DeviceKind::Computer, key);
            index.state.devices.insert(id, its);
            id
        });
        let mut says = |stages: [Stage; 2]| {
            let all = ids.into_iter().zip(stages);
            let all = all.map(|(on, is)| UpdateProgress {
                of: UpdateTarget::Agent {
                    agent: Harness::Codex,
                    on,
                },
                is,
                version: Some("0.99.0".into()),
                installs: true,
            });
            index.underway = all.collect();
            let rows = rows(Some(&index), None);
            assert_eq!(rows.len(), 1);
            (rows[0].name.clone(), rows[0].status(), rows[0].aloud())
        };
        let said = |name: &str, on: &str| (name.into(), on.into(), format!("{name}, {on}"));
        let (going, done) = (Stage::Going, Stage::Done);
        let both = says([going.clone(), going.clone()]);
        assert_eq!(both, said("Installing Codex", "2 devices"));
        assert_eq!(
            says([done.clone(), going]),
            said("Installing Codex", "forge")
        );
        assert_eq!(
            says([done.clone(), done]),
            said("Installed Codex", "2 devices")
        );
    }

    #[test]
    fn an_agent_is_one_row_with_the_newest_version_it_goes_to() {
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
            let versions = ["0.99.0", "0.100.0", "0.99.0"];
            let all = ids.into_iter().zip(stages).zip(versions);
            let all = all.map(|((on, is), version)| UpdateProgress {
                of: UpdateTarget::Agent { agent, on },
                is,
                version: Some(version.into()),
                installs: false,
            });
            index.underway = all.collect();
            let rows = rows(Some(&index), None);
            assert!(rows.len() <= 1);
            rows.first().map(|row| (row.aloud(), mark(&rows)))
        };
        let (turning, waiting) = (Some(Mark::Turning), Some(Mark::Waiting));
        let cases = [
            (
                [Stage::Waits, Stage::Going, Stage::Done],
                "0.100.0, Updating",
                turning,
            ),
            (
                [Stage::Going, Stage::Going, Stage::Waits],
                "0.100.0, Updating",
                turning,
            ),
            (
                [Stage::Waits, Stage::Done, Stage::Done],
                "0.99.0, Waiting to update",
                waiting,
            ),
        ];
        for (stages, said, mark) in cases {
            assert_eq!(says(stages), Some((format!("Codex, {said}"), mark)));
        }
        assert_eq!(says([Stage::Done, Stage::Done, Stage::Done]), None);
    }

    #[test]
    fn extensions_and_skills_have_rows_like_devices_have() {
        let mut index = Index::default();
        for (of, is) in [
            (
                UpdateTarget::Extension {
                    extension: "sentry".into(),
                },
                Stage::Going,
            ),
            (
                UpdateTarget::Skills {
                    from: SkillOrigin::Repository("acme/skills".into()),
                },
                Stage::Going,
            ),
        ] {
            index.underway.push(UpdateProgress {
                of,
                is,
                version: None,
                installs: false,
            });
        }
        let rows = rows(Some(&index), None);
        let said: Vec<_> = rows.iter().map(Row::aloud).collect();
        let sentry = format!("{}, Updating", index.state.extension_name("sentry"));
        assert_eq!(said, [&*sentry, "acme/skills, Updating"]);
    }
}
