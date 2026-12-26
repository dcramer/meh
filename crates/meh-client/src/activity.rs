use crate::{
    link::BoxFuture,
    query::{Gets, Query, Version},
    words,
};
use meh_link::{
    api::{
        Endpoint as _, Index,
        activity::{Activity, Amounts, GetActivity, MOST_ROWS, Part},
        usage::Periods,
    },
    client::ClientError,
};
use meh_proto::id::{DeviceId, ProfileId, ProjectId, ThreadId};

const HOUR: u64 = 60 * 60 * 1000;
const A_DAY_AT_MOST: u64 = 25 * HOUR;
const A_WEEK_AT_MOST: u64 = 8 * words::DAY_MS;
const MONTHS: usize = 120;
const FEWEST_MONTHS: usize = 12;
const EACH_MONTH_NAMED: usize = 18;
const SOON_MS: u64 = 10_000;
const LATER_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    #[default]
    Week,
    Month,
    Year,
    All,
}

impl Range {
    pub const ALL: [Self; 4] = [Self::Week, Self::Month, Self::Year, Self::All];

    pub fn name(self) -> &'static str {
        match self {
            Self::Week => "7 days",
            Self::Month => "30 days",
            Self::Year => "Year",
            Self::All => "All",
        }
    }

    pub fn starts(self, now: u64) -> Vec<u64> {
        let noon = words::start_of_day(now) + words::DAY_MS / 2;
        let day = |back: u64| words::start_of_day(noon - back * words::DAY_MS);
        match self {
            Self::Week => (day(6)..=now).step_by(HOUR as usize).collect(),
            Self::Month => (0..30).rev().map(day).collect(),
            Self::Year => (0..52).rev().map(|week| day(week * 7 + 6)).collect(),
            Self::All => {
                let before = |start: &u64| Some(start_of_month(start - words::DAY_MS / 2));
                let months = std::iter::successors(Some(start_of_month(now)), before);
                let mut months: Vec<_> = months.take(MONTHS).collect();
                months.reverse();
                months
            }
        }
    }

    fn of(starts: &[u64]) -> Self {
        let apart = match starts {
            [first, second, ..] => second.saturating_sub(*first),
            _ => HOUR,
        };
        match apart {
            apart if apart <= HOUR => Self::Week,
            apart if apart <= A_DAY_AT_MOST => Self::Month,
            apart if apart <= A_WEEK_AT_MOST => Self::Year,
            _ => Self::All,
        }
    }

    fn says(self, start: u64) -> String {
        let how = match self {
            Self::Week => "%a %-d %b, %H:%M",
            Self::Month => "%a %-d %b",
            Self::Year => "Week of %-d %b",
            Self::All => "%b %Y",
        };
        words::local(start).strftime(how).to_string()
    }

    fn marks(self, start: u64, bars: usize) -> Option<String> {
        let at = words::local(start);
        let how = match self {
            Self::Week if at.hour() == 0 => "%a %-d",
            Self::Month if at.strftime("%u").to_string() == "1" => "%-d %b",
            Self::Year if at.day() <= 7 => "%b",
            Self::All if at.month() == 1 => "%Y",
            Self::All if bars <= EACH_MONTH_NAMED => "%b",
            _ => return None,
        };
        Some(at.strftime(how).to_string())
    }
}

fn start_of_month(ms: u64) -> u64 {
    let day = words::local(ms).day().unsigned_abs();
    let noon = words::start_of_day(ms) + words::DAY_MS / 2;
    words::start_of_day(noon - u64::from(day - 1) * words::DAY_MS)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Measure {
    Work,
    #[default]
    Tokens,
    Messages,
    Threads,
    Commits,
}

impl Measure {
    pub const ALL: [Self; 5] = [
        Self::Work,
        Self::Tokens,
        Self::Messages,
        Self::Threads,
        Self::Commits,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Work => "Work",
            Self::Tokens => "Tokens",
            Self::Messages => "Messages",
            Self::Threads => "Threads",
            Self::Commits => "Commits",
        }
    }

    pub fn of(self, amounts: &Amounts) -> u64 {
        match self {
            Self::Work => amounts.work_ms,
            Self::Tokens => amounts.tokens,
            Self::Messages => amounts.messages,
            Self::Threads => amounts.threads,
            Self::Commits => amounts.commits,
        }
    }

    pub fn says(self, amount: u64) -> String {
        match self {
            Self::Work if amount >= 10 * HOUR => format!("{} h", (amount + HOUR / 2) / HOUR),
            Self::Work => words::spent(amount),
            Self::Tokens => words::tokens(amount),
            Self::Messages | Self::Threads | Self::Commits => words::grouped(amount),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum By {
    #[default]
    Project,
    Profile,
    Model,
    Device,
    Thread,
}

impl By {
    pub const ALL: [Self; 5] = [
        Self::Project,
        Self::Profile,
        Self::Model,
        Self::Device,
        Self::Thread,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Profile => "Profile",
            Self::Model => "Model",
            Self::Device => "Device",
            Self::Thread => "Thread",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Asked {
    pub range: Range,
    pub project: Option<ProjectId>,
    pub profile: Option<ProfileId>,
    pub model: Option<String>,
    pub device: Option<DeviceId>,
}

impl Asked {
    pub fn request(&self, now: u64) -> GetActivity {
        let since = Periods::starting(self.range.starts(now));
        GetActivity {
            since: since.expect("a range is in order, and not too long"),
            project: self.project,
            profile: self.profile,
            model: self.model.clone(),
            device: self.device,
        }
    }

    pub fn only(&self, index: &Index) -> Vec<(By, String)> {
        let state = &index.state;
        let removed = || "Removed".to_owned();
        let project = self.project.map(|id| {
            let its = state.projects.get(&id);
            (
                By::Project,
                its.map_or_else(removed, |its| its.name.clone()),
            )
        });
        let profile = self.profile.map(|id| {
            let its = state.profiles.get(&id);
            (
                By::Profile,
                its.map_or_else(removed, |its| its.name.clone()),
            )
        });
        let device = self.device.map(|id| {
            let its = state.devices.get(&id);
            (By::Device, its.map_or_else(removed, |its| its.name.clone()))
        });
        let model = self
            .model
            .as_deref()
            .map(|model| (By::Model, called(model)));
        [project, profile, model, device]
            .into_iter()
            .flatten()
            .collect()
    }

    pub fn forget(&mut self, by: By) {
        match by {
            By::Project => self.project = None,
            By::Profile => self.profile = None,
            By::Model => self.model = None,
            By::Device => self.device = None,
            By::Thread => {}
        }
    }
}

fn called(model: &str) -> String {
    match model {
        "" => "Default model".into(),
        name => name.into(),
    }
}

impl Query for Asked {
    type Answer = Activity;

    const NAME: &'static str = GetActivity::NAME;

    fn key(&self) -> String {
        format!(
            "{:?} {:?} {:?} {:?} {:?}",
            self.range, self.project, self.profile, self.model, self.device
        )
    }

    fn version(&self, index: &Index) -> Version {
        let ended = index.threads.values().map(|its| its.summary.last_active_ms);
        let starts = self.range.starts(crate::now_ms());
        let when = (starts.first(), starts.last());
        let threads = index.threads.iter();
        let parents = threads.filter_map(|(id, its)| Some((id, its.summary.parent?)));
        let parents: Vec<_> = parents.collect();
        Version::newest_of((when, index.threads.len(), ended.max(), parents))
    }

    fn at_most_every_ms(&self, _: &Index) -> u64 {
        match self.range {
            Range::Week | Range::Month => SOON_MS,
            Range::Year | Range::All => LATER_MS,
        }
    }

    fn ask(&self, _: &Index, gets: Gets<Activity>) -> BoxFuture<Result<Activity, ClientError>> {
        let asked = self.request(crate::now_ms());
        Box::pin(async move { gets.ask(asked).await })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Opens {
    Only(Box<Asked>),
    Thread(ThreadId),
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub says: String,
    pub share: f32,
    pub opens: Opens,
}

pub fn rows(found: &Activity, asked: &Asked, by: By, measure: Measure) -> Vec<Row> {
    let only = |change: &dyn Fn(&mut Asked)| {
        let mut next = asked.clone();
        change(&mut next);
        Opens::Only(Box::new(next))
    };
    match by {
        By::Project => most(&found.projects, measure, "Removed", |id| {
            only(&|next| next.project = Some(*id))
        }),
        By::Profile => most(&found.profiles, measure, "Removed", |id| {
            only(&|next| next.profile = Some(*id))
        }),
        By::Device => most(&found.devices, measure, "Removed", |id| {
            only(&|next| next.device = Some(*id))
        }),
        By::Model => {
            let named = found.models.iter().map(|part| Part {
                name: Some(called(&part.id)),
                ..part.clone()
            });
            most(&named.collect::<Vec<_>>(), measure, "", |id| {
                only(&|next| next.model = Some(id.clone()))
            })
        }
        By::Thread => {
            let there = |id: &ThreadId| {
                found
                    .threads
                    .iter()
                    .any(|it| it.id == *id && it.name.is_some())
            };
            most(
                &found.threads,
                measure,
                "Deleted thread",
                |id| match there(id) {
                    true => Opens::Thread(*id),
                    false => Opens::Nothing,
                },
            )
        }
    }
}

fn most<Id: Ord>(
    parts: &[Part<Id>],
    measure: Measure,
    unnamed: &str,
    opens: impl Fn(&Id) -> Opens,
) -> Vec<Row> {
    let amount = |part: &Part<Id>| measure.of(&part.amounts);
    let mut parts: Vec<_> = parts.iter().filter(|part| amount(part) > 0).collect();
    parts.sort_by(|a, b| amount(b).cmp(&amount(a)).then(a.id.cmp(&b.id)));
    let top = parts.first().map_or(1, |part| amount(part));
    let rows = parts.into_iter().take(MOST_ROWS).map(|part| Row {
        name: part.name.clone().unwrap_or_else(|| unnamed.to_owned()),
        says: measure.says(amount(part)),
        share: amount(part) as f32 / top as f32,
        opens: opens(&part.id),
    });
    rows.collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub share: f32,
    pub says: String,
    pub mark: Option<String>,
}

pub fn bars(found: &Activity, measure: Measure) -> Vec<Bar> {
    let range = Range::of(&found.starts);
    let amounts: Vec<_> = found.periods.iter().map(|its| measure.of(its)).collect();
    let top = amounts.iter().copied().max().unwrap_or(0).max(1);
    let is_empty = |amount: &&u64| **amount == 0;
    let before = match range {
        Range::All => match amounts.iter().take_while(is_empty).count() {
            all if all == amounts.len() => all.saturating_sub(FEWEST_MONTHS),
            some => some,
        },
        _ => 0,
    };
    let count = amounts.len() - before;
    let each = found.starts.iter().copied().zip(amounts).skip(before);
    let bars = each.map(|(start, amount)| Bar {
        share: amount as f32 / top as f32,
        says: format!("{}, {}", measure.says(amount), range.says(start)),
        mark: range.marks(start, count),
    });
    bars.collect()
}

pub fn is_unknown(found: &Activity, measure: Measure) -> bool {
    let its = &found.details;
    let counted = match measure {
        Measure::Messages => its.turns_counted,
        Measure::Commits => its.turns_with_commits_counted,
        Measure::Work | Measure::Tokens | Measure::Threads => return false,
    };
    its.turns > 0 && counted == 0
}

pub fn headline(found: &Activity, measure: Measure) -> String {
    match is_unknown(found, measure) {
        true => "–".into(),
        false => measure.says(measure.of(&found.all)),
    }
}

pub fn beside(found: &Activity, measure: Measure) -> String {
    let details = &found.details;
    match measure {
        _ if is_unknown(found, measure) => "not counted yet".into(),
        Measure::Work => "by agents".into(),
        Measure::Tokens => format!(
            "{} from cache",
            percent(details.cache_read, found.all.tokens)
        ),
        Measure::Messages => "from you".into(),
        Measure::Threads if details.subthreads == 1 => "1 subthread".into(),
        Measure::Threads => format!("{} subthreads", words::grouped(details.subthreads)),
        Measure::Commits => format!(
            "+{} −{}",
            words::grouped(details.added),
            words::grouped(details.removed)
        ),
    }
}

fn percent(part: u64, whole: u64) -> String {
    let share = part as f64 * 100. / whole.max(1) as f64;
    match share {
        0. => "0%".into(),
        ..0.1 => "under 0.1%".into(),
        ..10. => format!("{share:.1}%"),
        99.5.. if part < whole => "over 99%".into(),
        _ => format!("{share:.0}%"),
    }
}

pub type Fact = (&'static str, String);

pub fn token_facts(found: &Activity) -> Vec<Fact> {
    let its = &found.details;
    let mut facts = vec![
        ("Read from cache", words::tokens(its.cache_read)),
        ("Written to cache", words::tokens(its.cache_write)),
        ("Output", words::tokens(its.output)),
        ("New input", words::tokens(its.input)),
    ];
    let cost = its.cost_micros.filter(|cost| *cost > 0);
    facts.extend(cost.map(|cost| ("At API prices, where known", words::dollars(cost))));
    facts
}

pub fn agent_facts(found: &Activity) -> Vec<Fact> {
    let its = &found.details;
    let mut facts = vec![
        ("Turns", words::grouped(its.turns)),
        ("Longest turn", words::spent(its.longest_ms)),
    ];
    if its.turns_with_blocks_counted > 0 {
        let share = percent(its.turns_blocked, its.turns_with_blocks_counted);
        facts.push(("Turns blocked by safeguards", share));
    }
    if its.turns_counted > 0 {
        facts.extend([
            ("Steps", words::grouped(its.steps)),
            ("Steps that failed", percent(its.failed, its.steps)),
            ("Compacted", words::grouped(its.compacted)),
            ("Questions for you", words::grouped(its.asked)),
        ]);
    }
    facts
}

pub fn whats_missing(found: &Activity) -> Vec<String> {
    let its = &found.details;
    let lacks = |what: &str, counted: u64| {
        let missing = its.turns.saturating_sub(counted);
        let share = percent(missing, its.turns);
        (missing > 0).then(|| format!("{what} aren't known for {share} of turns"))
    };
    let lacks = [
        lacks("Steps and messages", its.turns_counted),
        lacks("Commits", its.turns_with_commits_counted),
        lacks("Blocks by safeguards", its.turns_with_blocks_counted)
            .filter(|_| its.turns_with_blocks_counted > 0),
    ];
    lacks.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests;
