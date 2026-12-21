use crate::devices::{Percent, Shows};
use meh_link::api::{
    Index,
    updates::{Of, Stage, Updating},
};
use meh_proto::id::DeviceId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Device(DeviceId),
    App,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub what: What,
    pub shows: Shows,
    pub words: String,
}

impl Row {
    fn new(what: What, name: &str, shows: Shows) -> Self {
        let words = match shows {
            Shows::Ready | Shows::Waiting => format!("{name} is next"),
            Shows::Sending(_) | Shows::Restarting | Shows::Proving => format!("Updating {name}"),
            Shows::Updated => format!("Updated {name}"),
        };
        Self { what, shows, words }
    }

    pub fn percent(&self) -> Option<Percent> {
        match self.shows {
            Shows::Sending(percent) => Some(percent),
            _ => None,
        }
    }

    pub fn goes_on(&self) -> bool {
        self.shows != Shows::Updated
    }
}

fn how_far(index: &Index, device: DeviceId) -> Shows {
    match index.update_of(device).map(|update| update.is) {
        Some(Updating::Arriving { percent, .. } | Updating::Sending { percent, .. }) => {
            Shows::Sending(percent)
        }
        _ => Shows::Restarting,
    }
}

fn devices(index: &Index) -> Vec<Row> {
    let devices = index.underway.iter().filter_map(|row| {
        let Of::Device { device } = row.of else {
            return None;
        };
        let shows = match row.is {
            Stage::Waits => Shows::Waiting,
            Stage::Going => how_far(index, device),
            Stage::Checking => Shows::Proving,
            Stage::Done => Shows::Updated,
            Stage::Failed | Stage::Unknown => return None,
        };
        let name = index.state.device_name(device);
        Some(Row::new(What::Device(device), &name, shows))
    });
    devices.collect()
}

pub fn rows(current: Option<&Index>, app_updates: bool) -> Vec<Row> {
    let mut rows = current.map(devices).unwrap_or_default();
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
            .map(|row| (&*row.words, row.percent(), row.goes_on()))
            .collect();
        assert_eq!(
            said,
            [
                ("Updating atlas", Some(42), true),
                ("forge is next", None, true),
                ("Updating attic", None, true),
                ("Updated maximus", None, false),
                ("Updating this app", None, true),
            ]
        );
        assert_eq!(shown(&all[..1], None, false)[0].shows, Shows::Restarting);
    }

    #[test]
    fn the_app_still_says_so_when_what_its_gateway_said_is_old() {
        let rows = rows(None, true);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].what, &*rows[0].words),
            (What::App, "Updating this app")
        );
    }

    #[test]
    fn what_failed_is_for_the_rows_that_need_you() {
        assert_eq!(shown(&[("atlas", Stage::Failed)], None, false), []);
        assert_eq!(shown(&[("atlas", Stage::Unknown)], None, false), []);
    }
}
