use crate::{connectors, words};
use meh_link::{
    api::{
        Index,
        extensions::{
            Check, ExtensionOn, ExtensionState, OnDevice, RunsOn, SettingUp, SetupIs, set_up_by,
        },
        settings::Change,
    },
    place::could_be_picked_by_tag,
};
use meh_proto::{
    extension::{ExtensionId, Fix, Needs, ours_in},
    id::{DeviceId, ThreadId},
};
use std::collections::BTreeSet;

const MOST_NAMED: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Nothing,
    NeedsYou,
    Working,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Says {
    pub mark: Mark,
    pub words: String,
}

impl Says {
    fn new(mark: Mark, words: impl Into<String>) -> Self {
        Self {
            mark,
            words: words.into(),
        }
    }

    fn quietly(words: impl Into<String>) -> Self {
        Self::new(Mark::Nothing, words)
    }
}

pub fn in_the_list(index: &Index, id: ExtensionId) -> Option<Says> {
    if index.state.extensions_off.contains(id.as_str()) {
        return None;
    }
    if let Some(says) = its_account(index, id) {
        return Some(says);
    }
    let state = index.extension(id.as_str());
    let is_worked_on = |(_, its): (DeviceId, &OnDevice)| {
        its.setting_up.is_some_and(|it| it.is == SetupIs::Working)
    };
    if state.needs_setup && state.chosen().any(is_worked_on) {
        return Some(Says::new(Mark::Working, "Setting up"));
    }
    if state.needs_setup {
        return Some(Says::new(Mark::NeedsYou, "Needs setup"));
    }
    Some(Says::quietly(where_it_runs(index, id, &state)?))
}

fn its_account(index: &Index, id: ExtensionId) -> Option<Says> {
    let its = connectors::row_of(index, id.into())?;
    let has_expired = !its.was_never_signed_in && its.waits_for_a_sign_in();
    match (its.wants_sign_in, its.skills.changed()) {
        (Some(words), _) if has_expired => Some(Says::new(Mark::NeedsYou, words)),
        (Some(words), _) => Some(Says::quietly(words)),
        (None, changed) => Some(Says::new(Mark::NeedsYou, changed?.words)),
    }
}

fn where_it_runs(index: &Index, id: ExtensionId, state: &ExtensionState) -> Option<String> {
    let runs_on = state.runs_on.as_ref()?;
    let kept = index.state.extensions.get(id.as_str())?;
    if kept.is_an_agent() && *runs_on == RunsOn::Every {
        return None;
    }
    let needs = needs(index, id);
    let could_run = |its: &OnDevice| !matches!(its.is, ExtensionOn::CantRun { .. });
    if let Some(needs) = needs.filter(|_| !state.on.values().any(could_run)) {
        return Some(needs.words().to_owned());
    }
    let named = |devices: Vec<DeviceId>| match devices.len() {
        0 => "No device".to_owned(),
        n if n > MOST_NAMED => words::count(n as u64, "device"),
        _ => {
            let names = devices.iter().map(|id| index.state.device_name(*id));
            words::all(&names.collect::<Vec<_>>())
        }
    };
    let that = |is: fn(&ExtensionOn) -> bool| {
        let its = state.chosen().filter(|(_, its)| is(&its.is));
        its.map(|(id, _)| id).collect::<Vec<_>>()
    };
    let ready = that(ExtensionOn::is_ready);
    let some_lack_it = !that(|is| is.lacks().is_some()).is_empty();
    Some(match runs_on {
        _ if some_lack_it && !ready.is_empty() => named(ready),
        RunsOn::Only { .. } => named(that(ExtensionOn::is_chosen)),
        runs_on => words_for(runs_on, needs),
    })
}

fn needs(index: &Index, id: ExtensionId) -> Option<Needs> {
    let kept = index.state.extensions.get(id.as_str())?;
    ours_in(&kept.manifest).ok()?.needs
}

fn is_every(runs_on: &RunsOn, needs: Option<Needs>) -> bool {
    match runs_on {
        RunsOn::Every => true,
        RunsOn::Tag { tag } => needs.is_some_and(|needs| needs.tag() == tag),
        RunsOn::Only { .. } => false,
    }
}

fn tags_to_pick(index: &Index, needs: Option<Needs>) -> BTreeSet<String> {
    let could_run = |id: &DeviceId| {
        let info = index.workers.get(id);
        needs.is_none_or(|needs| info.is_some_and(|info| needs.fits(&info.system)))
    };
    index.tags_where(|its| its.on.iter().any(could_run))
}

fn words_for(runs_on: &RunsOn, needs: Option<Needs>) -> String {
    match runs_on {
        RunsOn::Only { .. } => "Only these".to_owned(),
        RunsOn::Tag { tag } if !is_every(runs_on, needs) => format!("Tagged {tag}"),
        RunsOn::Tag { .. } | RunsOn::Every => needs.map_or("Every device", Needs::every).to_owned(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    Nothing,
    SetUp,
    Open(ThreadId),
    CheckAgain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub ticked: Option<bool>,
    pub says: Says,
    pub does: Does,
    pub is_checking: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub words: String,
    pub is_on: bool,
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Where {
    pub words: String,
    runs_on: RunsOn,
    pub every: Choice,
    pub tags: Vec<Choice>,
    pub only: Choice,
    pub devices: Vec<Device>,
}

impl Where {
    pub fn of(index: &Index, id: ExtensionId) -> Option<Self> {
        let state = index.extension(id.as_str());
        let now = state.runs_on.clone()?;
        let needs = needs(index, id);
        let extension = || id.to_string();
        let choice = |runs_on: RunsOn| Choice {
            words: words_for(&runs_on, needs),
            is_on: now == runs_on,
            change: Change::ExtensionRunsOn {
                extension: extension(),
                runs_on,
            },
        };
        let mut tags = tags_to_pick(index, needs);
        if let RunsOn::Tag { tag } = &now {
            tags.insert(tag.clone());
        }
        let tags = tags.into_iter().filter(|tag| could_be_picked_by_tag(tag));
        let tags = tags.map(|tag| (tag.clone(), RunsOn::Tag { tag }));
        let tags = tags.filter(|(_, runs_on)| !is_every(runs_on, needs));
        let tags = tags.map(|(words, runs_on)| Choice {
            words,
            ..choice(runs_on)
        });
        let only = Choice {
            words: "Only these".to_owned(),
            is_on: matches!(now, RunsOn::Only { .. }),
            change: Change::ExtensionOnlyThese {
                extension: extension(),
                from: now.clone(),
                these: state.chosen().map(|(id, _)| id).collect(),
            },
        };
        let is_on = index.state.has_on(id.as_str());
        let begun = set_up_by(index, id.as_str());
        let all = state.on.iter().map(|(device, its)| {
            let is_away = !index.device(*device).is_there();
            let set_up_by = its.setting_up.or_else(|| begun.get(device).copied());
            let is_stuck = state.needs_setup && !is_away;
            let (says, does) = on_a_device(its, set_up_by, is_stuck, is_away && is_on);
            Device {
                id: *device,
                name: index.state.device_name(*device),
                ticked: match its.is {
                    ExtensionOn::CantRun { .. } => None,
                    _ => Some(its.is.is_chosen()),
                },
                says,
                does,
                is_checking: its.check == Check::Running,
            }
        });
        let mut devices: Vec<_> = all.collect();
        devices.sort_by_key(|its| (its.ticked.is_none(), its.name.to_lowercase()));
        Some(Self {
            words: words_for(&now, needs),
            runs_on: now.clone(),
            every: Choice {
                is_on: is_every(&now, needs),
                ..choice(RunsOn::Every)
            },
            tags: tags.collect(),
            only,
            devices,
        })
    }

    pub fn ticks(&self, id: ExtensionId, device: DeviceId, on: bool) -> Change {
        let ticked = self.devices.iter().filter(|its| its.ticked == Some(true));
        Change::ExtensionDevice {
            extension: id.to_string(),
            device,
            on,
            from: self.runs_on.clone(),
            others: ticked.map(|its| its.id).collect::<BTreeSet<_>>(),
        }
    }
}

fn on_a_device(
    its: &OnDevice,
    set_up_by: Option<SettingUp>,
    is_stuck: bool,
    is_away: bool,
) -> (Says, Does) {
    let stuck = match is_stuck {
        true => Mark::NeedsYou,
        false => Mark::Nothing,
    };
    let is_checking = its.check == Check::Running;
    let couldnt = |why: &str| {
        let does = match is_away {
            true => Does::Nothing,
            false => Does::CheckAgain,
        };
        (Says::quietly(format!("Couldn't check: {why}")), does)
    };
    let at_it = set_up_by.filter(|_| its.is.could_be_fixed().is_some());
    match at_it.map(|it| (it.is, Does::Open(it.thread))) {
        Some((SetupIs::Working, opens)) => {
            return (Says::new(Mark::Working, "An agent is on it"), opens);
        }
        Some((SetupIs::NeedsYou, opens)) => {
            return (Says::new(Mark::NeedsYou, "The agent needs you"), opens);
        }
        Some((SetupIs::Stopped, _)) | None => {}
    }
    match &its.is {
        ExtensionOn::Lacks { what, fix } => {
            let says = Says::new(stuck, format!("Needs {what}"));
            let does = match (fix.is_none(), is_away) {
                (false, _) => Does::SetUp,
                (true, false) => Does::CheckAgain,
                (true, true) => Does::Nothing,
            };
            (says, does)
        }
        ExtensionOn::NotChecked { .. } if is_checking => {
            (Says::new(Mark::Working, "Checking"), Does::Nothing)
        }
        ExtensionOn::NotChecked { why } => couldnt(why),
        ExtensionOn::Checking => (Says::new(Mark::Working, "Checking"), Does::Nothing),
        ExtensionOn::CantRun { why } => (Says::quietly(why), Does::Nothing),
        ExtensionOn::Ready { but } => match (&its.check, but) {
            (Check::Failed { why }, _) => couldnt(why),
            (_, Some(but)) if but.fix.is_none() => (Says::quietly(&but.what), Does::Nothing),
            (_, Some(but)) => (Says::quietly(&but.what), Does::SetUp),
            (_, None) => (Says::quietly("Ready"), Does::Nothing),
        },
        ExtensionOn::Unknown if is_away => (Says::quietly("Offline"), Does::Nothing),
        ExtensionOn::Unknown | ExtensionOn::NotChosen => (Says::quietly(""), Does::Nothing),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lacks {
    pub works: bool,
    pub about: String,
    pub fix: Fix,
    pub at_it: Option<(ThreadId, Says)>,
    pub couldnt_check: Option<String>,
}

pub fn lacks(index: &Index, id: ExtensionId, device: DeviceId) -> Option<Lacks> {
    let state = index.extension(id.as_str());
    let its = state.on.get(&device)?;
    let (what, fix) = its.is.could_be_fixed()?;
    let begun = || set_up_by(index, id.as_str()).remove(&device);
    let at_it = its.setting_up.or_else(begun);
    let at_it = at_it.map(|it| {
        let says = match it.is {
            SetupIs::Working => Says::new(Mark::Working, "An agent is on it"),
            SetupIs::NeedsYou => Says::new(Mark::NeedsYou, "The agent needs you"),
            SetupIs::Stopped => Says::quietly("The agent stopped"),
        };
        (it.thread, says)
    });
    Some(Lacks {
        works: its.is.is_ready(),
        about: fix
            .about
            .clone()
            .unwrap_or_else(|| match its.is.is_ready() {
                true => format!("It works. {what}."),
                false => format!("It needs {what}."),
            }),
        fix: fix.clone(),
        at_it,
        couldnt_check: match &its.check {
            Check::Failed { why } => Some(why.clone()),
            Check::Running | Check::Over => None,
        },
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnceAdded {
    SetsUp,
    Waits,
    IsDone,
}

fn could_run(index: &Index, id: ExtensionId) -> Vec<DeviceId> {
    let needs = needs(index, id);
    let could_run = index.workers.iter().filter(|(id, info)| {
        let its = index.state.devices.get(id);
        its.is_some_and(|its| !its.no_threads) && needs.is_none_or(|it| it.fits(&info.system))
    });
    could_run.map(|(id, _)| *id).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SinceAdded {
    Checking,
    Works,
    NeedsYou {
        words: String,
        only_on: Option<DeviceId>,
    },
}

pub fn since_added(index: &Index, id: ExtensionId) -> SinceAdded {
    if works_somewhere(index, id) {
        return SinceAdded::Works;
    }
    let state = index.extension(id.as_str());
    let is_checking = |device: &DeviceId| {
        let is = state.is_on(*device);
        index.device(*device).is_online()
            && matches!(is, ExtensionOn::Checking | ExtensionOn::Unknown)
    };
    if could_run(index, id).iter().any(is_checking) {
        return SinceAdded::Checking;
    }
    let devices = Where::of(index, id).map(|its| its.devices);
    let devices = devices.unwrap_or_default().into_iter();
    let stuck = devices.filter(|its| its.ticked == Some(true) && its.does != Does::Nothing);
    let mut stuck: Vec<_> = stuck.collect();
    match (stuck.pop(), stuck.is_empty()) {
        (None, _) => SinceAdded::Works,
        (Some(its), true) => SinceAdded::NeedsYou {
            only_on: (its.does != Does::CheckAgain).then_some(its.id),
            words: its.says.words,
        },
        (Some(_), false) => SinceAdded::NeedsYou {
            words: "Needs setup".to_owned(),
            only_on: None,
        },
    }
}

pub fn once_added(index: &Index, id: ExtensionId) -> OnceAdded {
    let Some(kept) = index.state.extensions.get(id.as_str()) else {
        return OnceAdded::IsDone;
    };
    let could_run = could_run(index, id);
    if kept.account().is_some() {
        return OnceAdded::SetsUp;
    }
    match could_run[..] {
        _ if !kept.has_program => OnceAdded::IsDone,
        [] => OnceAdded::IsDone,
        [device] if !index.device(device).is_online() => OnceAdded::IsDone,
        [device] => match index.extension(id.as_str()).is_on(device) {
            ExtensionOn::Ready { but: None } => OnceAdded::IsDone,
            ExtensionOn::Checking | ExtensionOn::Unknown => OnceAdded::Waits,
            _ => OnceAdded::SetsUp,
        },
        _ => OnceAdded::SetsUp,
    }
}

pub fn works_somewhere(index: &Index, id: ExtensionId) -> bool {
    let its = connectors::row_of(index, id.into());
    let state = index.extension(id.as_str());
    let mut chosen = state.chosen();
    let is_signed_in = its.is_none_or(|its| its.wants_sign_in.is_none());
    let runs_nothing = state.runs_on.is_none();
    is_signed_in && (runs_nothing || chosen.any(|(_, its)| its.is.is_ready()))
}

#[cfg(test)]
mod tests;
