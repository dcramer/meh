use crate::{
    filter_threshold::is_many,
    formatting,
    link::BoxFuture,
    query::{Gets, Query, Version},
};
use meh_link::{
    api::{
        Endpoint as _, Index,
        activity::{Activity, Amounts, GetActivity, MOST_PARTS, MOST_ROWS, Part},
        usage::Periods,
    },
    client::ClientError,
    thread_search::score,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ThreadId},
    thread::ThreadTarget,
};
use std::borrow::Cow;

const MINUTE: u64 = 60 * 1000;
const HOUR: u64 = 60 * MINUTE;
const A_DAY_AT_MOST: u64 = 25 * HOUR;
const A_WEEK_AT_MOST: u64 = 8 * formatting::DAY_MS;
const MONTHS: usize = 120;
const FEWEST_MONTHS: usize = 12;
const EACH_MONTH_NAMED: usize = 18;
const MAX_SEARCH_ROWS: usize = 30;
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
        let noon = formatting::start_of_day(now) + formatting::DAY_MS / 2;
        let day = |back: u64| formatting::start_of_day(noon - back * formatting::DAY_MS);
        match self {
            Self::Week => (0..7).rev().map(day).collect(),
            Self::Month => (0..30).rev().map(day).collect(),
            Self::Year => (0..52).rev().map(|week| day(week * 7 + 6)).collect(),
            Self::All => {
                let before = |start: &u64| Some(start_of_month(start - formatting::DAY_MS / 2));
                let months = std::iter::successors(Some(start_of_month(now)), before);
                let mut months: Vec<_> = months.take(MONTHS).collect();
                months.reverse();
                months
            }
        }
    }

    pub fn hourly_starts(self, now: u64) -> Vec<u64> {
        let noon = formatting::start_of_day(now) + formatting::DAY_MS / 2;
        let start = formatting::start_of_day(noon - 6 * formatting::DAY_MS);
        (start..=now).step_by(HOUR as usize).collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Granularity {
    #[default]
    Daily,
    Hourly,
}

impl Granularity {
    pub const ALL: [Self; 2] = [Self::Daily, Self::Hourly];

    pub fn name(self) -> &'static str {
        match self {
            Self::Daily => "Daily",
            Self::Hourly => "Hourly",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub from_ms: u64,
    pub until_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PeriodScale {
    Hour,
    Day,
    Week,
    Month,
}

impl PeriodScale {
    fn of(starts: &[u64]) -> Self {
        let apart = match starts {
            [first, second, ..] => second.saturating_sub(*first),
            _ => HOUR,
        };
        Self::of_span(apart)
    }

    fn of_span(span: u64) -> Self {
        match span {
            span if span <= HOUR => Self::Hour,
            span if span <= A_DAY_AT_MOST => Self::Day,
            span if span <= A_WEEK_AT_MOST => Self::Week,
            _ => Self::Month,
        }
    }

    fn unit_name(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    fn says(self, start: u64) -> String {
        let how = match self {
            Self::Hour => "%a %-d %b, %H:%M",
            Self::Day => "%a %-d %b",
            Self::Week => "Week of %-d %b",
            Self::Month => "%b %Y",
        };
        formatting::local(start).strftime(how).to_string()
    }

    fn chip_label(self, start: u64) -> String {
        let how = match self {
            Self::Hour => "%a %-d · %H:%M",
            Self::Day => "%a %-d %b",
            Self::Week => "Week of %-d %b",
            Self::Month => "%b %Y",
        };
        formatting::local(start).strftime(how).to_string()
    }

    fn marks(self, start: u64, bars: usize) -> Option<String> {
        let at = formatting::local(start);
        let how = match self {
            Self::Hour if bars <= 25 && at.hour() % 4 == 0 => "%H:%M",
            Self::Hour if bars > 25 && at.hour() == 0 => "%a %-d",
            Self::Day if bars <= 7 => "%a %-d",
            Self::Day if at.strftime("%u").to_string() == "1" => "%-d %b",
            Self::Week if at.day() <= 7 => "%b",
            Self::Month if at.month() == 1 => "%Y",
            Self::Month if bars <= EACH_MONTH_NAMED => "%b",
            _ => return None,
        };
        Some(at.strftime(how).to_string())
    }

    fn next_start(self, start: u64) -> u64 {
        match self {
            Self::Hour => start.saturating_add(HOUR),
            Self::Day => next_day(start),
            Self::Week => days_after(start, 7),
            Self::Month => next_month(start),
        }
    }
}

fn start_of_month(ms: u64) -> u64 {
    let day = formatting::local(ms).day().unsigned_abs();
    let noon = formatting::start_of_day(ms) + formatting::DAY_MS / 2;
    formatting::start_of_day(noon - u64::from(day - 1) * formatting::DAY_MS)
}

fn next_day(start: u64) -> u64 {
    formatting::start_of_day(start + formatting::DAY_MS + formatting::DAY_MS / 2)
}

fn days_after(start: u64, days: u64) -> u64 {
    formatting::start_of_day(start + days * formatting::DAY_MS + formatting::DAY_MS / 2)
}

fn next_month(start: u64) -> u64 {
    start_of_month(start + 32 * formatting::DAY_MS)
}

fn day_hourly_starts(day_ms: u64, now: u64) -> (Vec<u64>, u64) {
    let end = next_day(day_ms);
    let last = end.saturating_sub(HOUR).min(now);
    let starts: Vec<_> = (day_ms..=last).step_by(HOUR as usize).collect();
    let starts = if starts.is_empty() {
        vec![day_ms]
    } else {
        starts
    };
    (starts, end)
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
            Self::Work => "Agent time",
            Self::Tokens => "Tokens",
            Self::Messages => "Your messages",
            Self::Threads => "Active threads",
            Self::Commits => "Commits",
        }
    }

    pub fn summary_unit(self) -> &'static str {
        match self {
            Self::Work => "agent time",
            Self::Tokens => "tokens",
            Self::Messages => "messages",
            Self::Threads => "active threads",
            Self::Commits => "commits",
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
            Self::Work if amount >= 10 * HOUR => {
                format!("{} h", formatting::grouped((amount + HOUR / 2) / HOUR))
            }
            Self::Work => formatting::spent(amount),
            Self::Tokens => formatting::tokens(amount),
            Self::Messages | Self::Threads | Self::Commits => formatting::grouped(amount),
        }
    }

    pub fn is_additive(self) -> bool {
        !matches!(self, Self::Threads)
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

    pub fn singular(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Profile => "profile",
            Self::Model => "model",
            Self::Device => "device",
            Self::Thread => "thread",
        }
    }

    pub fn plural(self) -> &'static str {
        match self {
            Self::Project => "projects",
            Self::Profile => "profiles",
            Self::Model => "models",
            Self::Device => "devices",
            Self::Thread => "threads",
        }
    }

    pub fn next_after_filter(self, asked: &Asked) -> Self {
        match self {
            Self::Project => Self::Thread,
            Self::Thread => Self::Thread,
            _ if asked.project.is_none() => Self::Project,
            _ => Self::Thread,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterKind {
    Time,
    By(By),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterChip {
    pub kind: FilterKind,
    pub label: String,
    pub clear_label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub range: Range,
    pub granularity: Granularity,
    pub day_ms: Option<u64>,
    pub focus: Option<Interval>,
    pub project: Option<ThreadTarget>,
    pub profile: Option<ProfileId>,
    pub model: Option<String>,
    pub device: Option<DeviceId>,
}

impl Asked {
    fn period_bounds(&self, now: u64) -> (Vec<u64>, Option<u64>) {
        match (self.range, self.granularity, self.day_ms) {
            (Range::Week, Granularity::Hourly, Some(day_ms)) => {
                let (starts, end) = day_hourly_starts(day_ms, now);
                (starts, Some(end))
            }
            (Range::Week, Granularity::Hourly, None) => (self.range.hourly_starts(now), None),
            _ => (self.range.starts(now), None),
        }
    }

    pub fn request(&self, now: u64) -> GetActivity {
        let (starts, until_ms) = self.period_bounds(now);
        let since = Periods::starting(starts);
        GetActivity {
            since: since.expect("a range is in order, and not too long"),
            until_ms,
            focus_from_ms: self.focus.map(|it| it.from_ms),
            focus_until_ms: self.focus.map(|it| it.until_ms),
            project: self.project.and_then(|it| it.project()),
            chat: self.project.and_then(|it| it.chat()),
            profile: self.profile,
            model: self.model.clone(),
            device: self.device,
            knows_chats: true,
        }
    }

    pub fn set_range(&mut self, range: Range) {
        self.range = range;
        self.granularity = Granularity::Daily;
        self.day_ms = None;
        self.focus = None;
    }

    pub fn set_granularity(&mut self, granularity: Granularity) {
        if self.range != Range::Week || self.granularity == granularity {
            return;
        }
        match granularity {
            Granularity::Daily => {
                let focused_day = self
                    .day_ms
                    .or_else(|| self.focus.map(|it| formatting::start_of_day(it.from_ms)));
                self.granularity = Granularity::Daily;
                self.day_ms = None;
                self.focus = focused_day.map(|from_ms| Interval {
                    from_ms,
                    until_ms: next_day(from_ms),
                });
            }
            Granularity::Hourly => {
                let drilled_day = self
                    .focus
                    .map(|it| formatting::start_of_day(it.from_ms))
                    .or(self.day_ms);
                self.granularity = Granularity::Hourly;
                self.day_ms = drilled_day;
                self.focus = None;
            }
        }
    }

    pub fn toggle_bar(&mut self, bar: &Bar) {
        let interval = Interval {
            from_ms: bar.from_ms,
            until_ms: bar.until_ms,
        };
        let bar_scale = PeriodScale::of_span(bar.until_ms.saturating_sub(bar.from_ms));
        match (self.range, bar_scale) {
            (Range::Week, PeriodScale::Day) => {
                if self.focus == Some(interval)
                    || (self.day_ms == Some(bar.from_ms) && self.focus.is_none())
                {
                    self.clear_time();
                } else {
                    self.day_ms = Some(bar.from_ms);
                    self.granularity = Granularity::Hourly;
                    self.focus = None;
                }
            }
            (Range::Week, PeriodScale::Hour) => {
                if let Some(day_ms) = self.day_ms {
                    let day_end = next_day(day_ms);
                    if bar.from_ms < day_ms || bar.from_ms >= day_end {
                        self.day_ms = Some(formatting::start_of_day(bar.from_ms));
                    }
                }
                if self.focus == Some(interval) {
                    self.focus = None;
                } else {
                    self.focus = Some(interval);
                }
            }
            (Range::Month, PeriodScale::Day)
            | (Range::Year, PeriodScale::Week)
            | (Range::All, PeriodScale::Month) => {
                if self.focus == Some(interval) {
                    self.focus = None;
                } else {
                    self.focus = Some(interval);
                }
            }
            _ => {}
        }
    }

    pub fn clear_time(&mut self) {
        self.day_ms = None;
        self.focus = None;
        self.granularity = Granularity::Daily;
    }

    pub fn clear_filters(&mut self) {
        self.clear_time();
        self.project = None;
        self.profile = None;
        self.model = None;
        self.device = None;
    }

    pub fn is_filtered_by(&self, by: By) -> bool {
        match by {
            By::Project => self.project.is_some(),
            By::Profile => self.profile.is_some(),
            By::Model => self.model.is_some(),
            By::Device => self.device.is_some(),
            By::Thread => false,
        }
    }

    pub fn chips(&self, index: &Index) -> Vec<FilterChip> {
        let mut chips = vec![];
        if let Some(focus) = self.focus {
            let scale = PeriodScale::of_span(focus.until_ms.saturating_sub(focus.from_ms));
            chips.push(FilterChip {
                kind: FilterKind::Time,
                label: scale.chip_label(focus.from_ms),
                clear_label: "Show the full range".into(),
            });
        } else if let Some(day_ms) = self.day_ms {
            chips.push(FilterChip {
                kind: FilterKind::Time,
                label: PeriodScale::Day.chip_label(day_ms),
                clear_label: "Show all 7 days".into(),
            });
        }
        for (by, label) in self.only(index) {
            chips.push(FilterChip {
                kind: FilterKind::By(by),
                label,
                clear_label: format!("Show every {}", by.singular()),
            });
        }
        chips
    }

    pub fn only(&self, index: &Index) -> Vec<(By, String)> {
        let state = &index.state;
        let removed = || "Removed".to_owned();
        let project = self.project.map(|id| {
            let its = state.target_name(id);
            (By::Project, its.map_or_else(removed, Cow::into_owned))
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
            .map(|model| (By::Model, formatting::any_model(index, model)));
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

impl Query for Asked {
    type Answer = Activity;

    const NAME: &'static str = GetActivity::NAME;

    fn key(&self) -> String {
        format!(
            "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
            self.range,
            self.granularity,
            self.day_ms,
            self.focus,
            self.project,
            self.profile,
            self.model,
            self.device
        )
    }

    fn version(&self, index: &Index) -> Version {
        let ended = index.threads.values().map(|its| its.summary.last_active_ms);
        let (starts, until_ms) = self.period_bounds(crate::now_ms());
        let when = (starts.first().copied(), starts.last().copied(), until_ms);
        let threads = index.threads.iter();
        let parents = threads.filter_map(|(id, its)| Some((id, its.summary.parent?)));
        let parents: Vec<_> = parents.collect();
        Version::newest_of((
            when,
            index.usage_version,
            index.threads.len(),
            ended.max(),
            parents,
        ))
    }

    fn at_most_every_ms(&self) -> u64 {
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
    Only(Box<Asked>, By),
    Thread(ThreadId),
    Expand,
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub says: String,
    pub percent: Option<String>,
    pub share: f32,
    pub opens: Opens,
    pub is_other: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Breakdown {
    pub heading: String,
    pub summary: Option<String>,
    pub hint: String,
    pub toggle_label: Option<String>,
    pub can_search: bool,
    pub rows: Vec<Row>,
    pub total_rows: usize,
}

fn is_hidden_thread(index: &Index, thread: ThreadId) -> bool {
    index
        .threads
        .get(&thread)
        .is_some_and(|listed| crate::spaces::is_hidden(index, listed.target))
}

fn hidden_threads(found: &Activity, index: &Index, measure: Measure) -> (usize, u64) {
    found
        .threads
        .iter()
        .filter(|part| is_hidden_thread(index, part.id))
        .fold((0, 0), |(count, sum), part| {
            (count + 1, sum.saturating_add(measure.of(&part.amounts)))
        })
}

fn known_part_count(found: &Activity, by: By, returned: usize, hidden: usize) -> usize {
    let reported = match by {
        By::Project => found.part_counts.projects + found.part_counts.chats,
        By::Profile => found.part_counts.profiles,
        By::Model => found.part_counts.models,
        By::Device => found.part_counts.devices,
        By::Thread => found.part_counts.threads.saturating_sub(hidden as u64),
    } as usize;
    reported.max(returned)
}

pub fn breakdown(
    found: &Activity,
    asked: &Asked,
    index: &Index,
    by: By,
    measure: Measure,
    expanded: bool,
    search: &str,
) -> Breakdown {
    let heading = format!("{} by {}", measure.name(), by.singular());
    let (hidden_count, hidden_sum) = match by {
        By::Thread => hidden_threads(found, index, measure),
        _ => (0, 0),
    };
    let all_rows = raw_rows(found, asked, index, by, measure);
    let returned_rows = all_rows.len();
    let total_rows = known_part_count(found, by, returned_rows, hidden_count);
    let can_search = is_many(total_rows);
    let total = match by {
        By::Project => measure.of(found
            .projects_and_chats_total
            .as_ref()
            .unwrap_or(&found.all)),
        _ => measure.of(&found.all),
    };
    let is_partition = measure.is_additive() || matches!(by, By::Project | By::Thread);
    let show_percent = total > 0 && is_partition;

    let summary = build_summary(asked, index, by, measure, &all_rows, total, show_percent);
    let toggle_label = if expanded {
        Some(if can_search {
            "Close search".into()
        } else {
            "Show fewer".into()
        })
    } else if can_search {
        Some(format!("Search {}", by.plural()))
    } else if returned_rows > MOST_ROWS {
        Some(format!("Show all {}", by.plural()))
    } else {
        None
    };

    let typed = search.trim();
    if expanded {
        let filtered: Vec<_> = if typed.is_empty() {
            all_rows
        } else {
            all_rows
                .into_iter()
                .filter(|(name, _, _)| score(typed, name, "").is_some())
                .collect()
        };
        let matched_total = filtered.len();
        let shown: Vec<_> = filtered.into_iter().take(MAX_SEARCH_ROWS).collect();
        let top = shown.first().map_or(1, |(_, amount, _)| (*amount).max(1));
        let rows: Vec<_> = shown
            .into_iter()
            .map(|(name, amount, opens)| Row {
                name,
                says: measure.says(amount),
                percent: show_percent.then(|| share_percent(amount, total)),
                share: amount as f32 / top as f32,
                opens,
                is_other: false,
            })
            .collect();
        let hint = if total_rows > returned_rows && returned_rows >= MOST_PARTS {
            format!(
                "Showing top {} of {} {} — search covers the top {}",
                rows.len(),
                formatting::grouped(total_rows as u64),
                by.plural(),
                MOST_PARTS
            )
        } else if matched_total > rows.len() {
            format!(
                "Showing top {} of {} matches — narrow your search",
                rows.len(),
                formatting::grouped(matched_total as u64)
            )
        } else {
            default_hint(asked, by)
        };
        return Breakdown {
            heading,
            summary,
            hint,
            toggle_label,
            can_search,
            rows,
            total_rows,
        };
    }

    let shown_count = all_rows.len().min(MOST_ROWS);
    let shown_sum: u64 = all_rows
        .iter()
        .take(shown_count)
        .map(|(_, amount, _)| *amount)
        .sum();
    let remainder = if is_partition {
        total.saturating_sub(hidden_sum).saturating_sub(shown_sum)
    } else {
        0
    };
    let has_other = total_rows > MOST_ROWS && remainder > 0;
    let top = all_rows.first().map_or(0, |(_, amount, _)| *amount);
    let scale = if has_other { top.max(remainder) } else { top }.max(1);
    let mut rows: Vec<_> = all_rows
        .into_iter()
        .take(MOST_ROWS)
        .map(|(name, amount, opens)| Row {
            name,
            says: measure.says(amount),
            percent: show_percent.then(|| share_percent(amount, total)),
            share: (amount as f32 / scale as f32).clamp(0., 1.),
            opens,
            is_other: false,
        })
        .collect();

    if has_other {
        rows.push(Row {
            name: format!("Other {}", by.plural()),
            says: measure.says(remainder),
            percent: show_percent.then(|| share_percent(remainder, total)),
            share: (remainder as f32 / scale as f32).clamp(0., 1.),
            opens: Opens::Expand,
            is_other: true,
        });
    }

    Breakdown {
        heading,
        summary,
        hint: default_hint(asked, by),
        toggle_label,
        can_search,
        rows,
        total_rows,
    }
}

fn default_hint(asked: &Asked, by: By) -> String {
    match by {
        By::Thread => "Select a thread to open it".into(),
        _ if asked.is_filtered_by(by) => format!("Showing this {}", by.singular()),
        _ => format!("Select a {} to filter Activity", by.singular()),
    }
}

fn build_summary(
    asked: &Asked,
    index: &Index,
    by: By,
    measure: Measure,
    rows: &[(String, u64, Opens)],
    total: u64,
    show_percent: bool,
) -> Option<String> {
    if asked.is_filtered_by(by) {
        let name = asked
            .only(index)
            .into_iter()
            .find(|(kind, _)| *kind == by)
            .map(|(_, name)| name)?;
        return Some(format!("Showing {name}"));
    }
    if !show_percent || total == 0 || rows.len() < 2 {
        return None;
    }
    let first = rows[0].1 as f64 / total as f64;
    if rows.len() >= 3 {
        let second = rows[1].1 as f64 / total as f64;
        let combined = first + second;
        if first < 0.85 && second >= 0.15 && combined >= 0.70 {
            let pct = (combined * 100.).round() as u64;
            return Some(format!(
                "{} and {} accounted for {pct}% of {}.",
                rows[0].0,
                rows[1].0,
                measure.summary_unit()
            ));
        }
    }
    if first >= 0.50 {
        let pct = (first * 100.).round() as u64;
        return Some(format!(
            "{} accounted for {pct}% of {}.",
            rows[0].0,
            measure.summary_unit()
        ));
    }
    None
}

fn raw_rows(
    found: &Activity,
    asked: &Asked,
    index: &Index,
    by: By,
    measure: Measure,
) -> Vec<(String, u64, Opens)> {
    let only = |change: &dyn Fn(&mut Asked)| {
        let mut next = asked.clone();
        change(&mut next);
        let pivot = by.next_after_filter(&next);
        Opens::Only(Box::new(next), pivot)
    };
    match by {
        By::Project => sorted_parts(&found.projects_and_chats(), measure, "Removed", |part| {
            only(&|next| next.project = Some(part.id))
        }),
        By::Profile => sorted_parts(&found.profiles, measure, "Removed", |part| {
            only(&|next| next.profile = Some(part.id))
        }),
        By::Device => sorted_parts(&found.devices, measure, "Removed", |part| {
            only(&|next| next.device = Some(part.id))
        }),
        By::Model => {
            let named = found.models.iter().map(|part| Part {
                name: Some(formatting::any_model(index, &part.id)),
                ..part.clone()
            });
            sorted_parts(&named.collect::<Vec<_>>(), measure, "", |part| {
                only(&|next| next.model = Some(part.id.clone()))
            })
        }
        By::Thread => {
            let shown: Vec<_> = found
                .threads
                .iter()
                .filter(|part| !is_hidden_thread(index, part.id))
                .cloned()
                .collect();
            sorted_parts(&shown, measure, "Deleted thread", |part| match part.name {
                Some(_) => Opens::Thread(part.id),
                None => Opens::Nothing,
            })
        }
    }
}

fn sorted_parts<Id: Ord>(
    parts: &[Part<Id>],
    measure: Measure,
    unnamed: &str,
    opens: impl Fn(&Part<Id>) -> Opens,
) -> Vec<(String, u64, Opens)> {
    let amount = |part: &Part<Id>| measure.of(&part.amounts);
    let mut parts: Vec<_> = parts.iter().filter(|part| amount(part) > 0).collect();
    parts.sort_by(|a, b| amount(b).cmp(&amount(a)).then(a.id.cmp(&b.id)));
    parts
        .into_iter()
        .map(|part| {
            let name = part.name.clone().unwrap_or_else(|| unnamed.to_owned());
            (name, amount(part), opens(part))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub from_ms: u64,
    pub until_ms: u64,
    pub share: f32,
    pub value: String,
    pub readout: String,
    pub mark: Option<String>,
    pub is_selected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub heading: String,
    pub description: String,
    pub axis_mid: String,
    pub axis_top: String,
    pub show_bar_labels: bool,
    pub is_dense: bool,
    pub can_filter_time: bool,
    pub bars: Vec<Bar>,
}

pub fn chart(found: &Activity, asked: &Asked, measure: Measure, now: u64) -> Chart {
    let scale = PeriodScale::of(&found.starts);
    let amounts: Vec<_> = found.periods.iter().map(|its| measure.of(its)).collect();
    let is_empty = |amount: &&u64| **amount == 0;
    let before = match scale {
        PeriodScale::Month => match amounts.iter().take_while(is_empty).count() {
            all if all == amounts.len() => all.saturating_sub(FEWEST_MONTHS),
            some => some,
        },
        _ => 0,
    };
    let shown_starts = &found.starts[before..];
    let shown_amounts = &amounts[before..];
    let count = shown_starts.len();
    let show_bar_labels = scale == PeriodScale::Day && count <= 7;
    let is_dense = count > 28;
    let peak = shown_amounts.iter().copied().max().unwrap_or(0);
    let headroom = if show_bar_labels { 1.19 } else { 1.05 };
    let axis_max = nice_ceiling(measure, peak, headroom);
    let (axis_top, axis_mid) = if peak == 0 {
        (String::new(), String::new())
    } else {
        (
            format_axis(measure, axis_max),
            format_axis(measure, axis_max / 2),
        )
    };
    let bars = shown_starts
        .iter()
        .copied()
        .zip(shown_amounts.iter().copied())
        .enumerate()
        .map(|(at, (start, amount))| {
            let until_ms = shown_starts
                .get(at + 1)
                .copied()
                .unwrap_or_else(|| scale.next_start(start));
            let value = measure.says(amount);
            let readout = format!("{} · {value}", scale.says(start));
            let is_selected = found.has_bounds
                && asked
                    .focus
                    .is_some_and(|it| it.from_ms == start && it.until_ms == until_ms);
            Bar {
                from_ms: start,
                until_ms,
                share: if peak == 0 {
                    0.
                } else {
                    (amount as f32 / axis_max as f32).clamp(0., 1.)
                },
                value,
                readout,
                mark: scale.marks(start, count),
                is_selected,
            }
        })
        .collect();
    let heading = format!("{} per {}", measure.name(), scale.unit_name());
    let description = chart_description(found, asked, shown_starts, scale, now);
    Chart {
        heading,
        description,
        axis_mid,
        axis_top,
        show_bar_labels,
        is_dense,
        can_filter_time: found.has_bounds,
        bars,
    }
}

fn chart_description(
    found: &Activity,
    asked: &Asked,
    starts: &[u64],
    scale: PeriodScale,
    now: u64,
) -> String {
    let (Some(&first), Some(&last)) = (starts.first(), starts.last()) else {
        return String::new();
    };
    let chart_end = scale.next_start(last);
    if found.has_bounds
        && let Some(focus) = asked.focus
        && focus.from_ms >= first
        && focus.from_ms < chart_end
    {
        let focus_scale = PeriodScale::of_span(focus.until_ms.saturating_sub(focus.from_ms));
        return focus_scale.chip_label(focus.from_ms);
    }
    match (scale, starts.len()) {
        (PeriodScale::Hour, ..=25) => {
            let label = PeriodScale::Day.says(first);
            if formatting::same_day(first, now) {
                format!("{label} · Today so far")
            } else {
                label
            }
        }
        (PeriodScale::Hour, _) | (PeriodScale::Day, ..=7) => {
            let span = format_date_span(first, last);
            if formatting::same_day(last, now) {
                let today = formatting::local(now).strftime("%A").to_string();
                format!("{span} · {today} so far")
            } else {
                span
            }
        }
        (PeriodScale::Day, _) => format_date_span(first, last),
        (PeriodScale::Week, _) => "Last 52 weeks".into(),
        (PeriodScale::Month, _) => {
            let (a, b) = (formatting::local(first), formatting::local(last));
            if a.year() == b.year() {
                a.strftime("%Y").to_string()
            } else {
                format!("{} – {}", a.strftime("%b %Y"), b.strftime("%b %Y"))
            }
        }
    }
}

fn format_date_span(first: u64, last: u64) -> String {
    let (a, b) = (formatting::local(first), formatting::local(last));
    if a.year() == b.year() && a.month() == b.month() {
        format!("{}–{}", a.strftime("%b %-d"), b.strftime("%-d"))
    } else if a.year() == b.year() {
        format!("{} – {}", a.strftime("%b %-d"), b.strftime("%b %-d"))
    } else {
        format!("{} – {}", a.strftime("%b %-d %Y"), b.strftime("%b %-d %Y"))
    }
}

fn nice_ceiling(measure: Measure, peak: u64, headroom: f64) -> u64 {
    if peak == 0 {
        return 1;
    }
    if measure == Measure::Work {
        let unit = if peak >= HOUR {
            HOUR
        } else if peak >= MINUTE {
            MINUTE
        } else {
            1000
        };
        let scaled = (peak as f64 / unit as f64) * headroom;
        let nice = nice_even_number(scaled);
        return (nice * unit as f64).round().max(2. * unit as f64) as u64;
    }
    let scaled = peak as f64 * headroom;
    nice_even_number(scaled).round().max(2.) as u64
}

fn nice_even_number(value: f64) -> f64 {
    if value <= 2. {
        return 2.;
    }
    let magnitude = 10f64.powf(value.log10().floor());
    let norm = value / magnitude;
    let step = match norm {
        ..=1.2 => 1.2,
        ..=1.6 => 1.6,
        ..=2.0 => 2.0,
        ..=3.0 if magnitude >= 10. => 3.0,
        ..=4.0 => 4.0,
        ..=6.0 => 6.0,
        ..=8.0 => 8.0,
        _ => 10.0,
    };
    let result = step * magnitude;
    if result < 10. {
        (result / 2.).ceil() * 2.
    } else {
        result
    }
}

fn format_axis(measure: Measure, value: u64) -> String {
    match measure {
        Measure::Work if value >= HOUR => {
            let hours = value as f64 / HOUR as f64;
            trim_zeros(format!("{hours:.1}")) + "h"
        }
        Measure::Work if value >= MINUTE => format!("{}m", (value + MINUTE / 2) / MINUTE),
        Measure::Work => format!("{}s", value / 1000),
        Measure::Tokens | Measure::Messages | Measure::Threads | Measure::Commits => {
            compact_count(value)
        }
    }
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
        Measure::Work => "Across agents".into(),
        Measure::Tokens if found.all.tokens == 0 => "No tokens".into(),
        Measure::Tokens => format!(
            "{} from cache",
            percent(details.cache_read, found.all.tokens)
        ),
        Measure::Messages => "Sent to agents".into(),
        Measure::Threads if details.subthreads == 1 => "1 subthread".into(),
        Measure::Threads => format!("{} subthreads", formatting::grouped(details.subthreads)),
        Measure::Commits => format!(
            "+{} −{}",
            compact_count(details.added),
            compact_count(details.removed)
        ),
    }
}

pub fn measure_tooltip(found: &Activity, measure: Measure) -> String {
    let its = &found.details;
    match measure {
        Measure::Work => "Time adds up across parallel agents, excluding recorded rests.".into(),
        Measure::Tokens => "Includes cache reads and writes, new input and output.".into(),
        Measure::Messages => "Messages you sent to agents.".into(),
        Measure::Threads => "Distinct active threads, including subthreads.".into(),
        Measure::Commits => {
            let lines = format!(
                "+{} −{} lines.",
                formatting::grouped(its.added),
                formatting::grouped(its.removed)
            );
            if its.turns > 0 && its.turns_with_commits_counted < its.turns {
                let cov = coverage_percent(its.turns_with_commits_counted, its.turns);
                format!("{lines} Commits counted for {cov} of turns.")
            } else {
                lines
            }
        }
    }
}

fn compact_count(n: u64) -> String {
    match n {
        0..1_000 => formatting::grouped(n),
        1_000..999_500 => trim_zeros(format!("{:.1}", n as f64 / 1e3)) + "k",
        999_500..999_995_000 => trim_zeros(format!("{:.2}", n as f64 / 1e6)) + "M",
        _ => trim_zeros(format!("{:.2}", n as f64 / 1e9)) + "B",
    }
}

fn trim_zeros(mut number: String) -> String {
    if number.contains('.') {
        while number.ends_with('0') {
            number.pop();
        }
        if number.ends_with('.') {
            number.pop();
        }
    }
    number
}

fn share_percent(part: u64, whole: u64) -> String {
    if part == 0 {
        return "0%".into();
    }
    let share = part as f64 * 100. / whole.max(1) as f64;
    match share {
        ..0.01 => "<0.01%".into(),
        ..1. => format!("{share:.2}%"),
        _ => format!("{share:.1}%"),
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

fn coverage_percent(counted: u64, whole: u64) -> String {
    if whole == 0 || counted == 0 {
        return "0%".into();
    }
    if counted >= whole {
        return "100%".into();
    }
    let share = counted as f64 * 100. / whole as f64;
    match share {
        ..0.1 => "Under 0.1%".into(),
        99.9.. => "Over 99.9%".into(),
        99.0.. => "Over 99%".into(),
        _ => format!("{share:.0}%"),
    }
}

pub type Fact = (&'static str, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenTone {
    CacheRead,
    CacheWrite,
    Output,
    NewInput,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TokenPart {
    pub name: &'static str,
    pub amount: u64,
    pub says: String,
    pub percent: String,
    pub tone: TokenTone,
}

pub fn token_parts(found: &Activity) -> Vec<TokenPart> {
    let its = &found.details;
    let total = found.all.tokens.max(1);
    [
        ("Read from cache", its.cache_read, TokenTone::CacheRead),
        ("Written to cache", its.cache_write, TokenTone::CacheWrite),
        ("Output", its.output, TokenTone::Output),
        ("New input", its.input, TokenTone::NewInput),
    ]
    .into_iter()
    .map(|(name, amount, tone)| TokenPart {
        name,
        amount,
        says: formatting::tokens(amount),
        percent: share_percent(amount, total),
        tone,
    })
    .collect()
}

pub fn estimated_cost(found: &Activity) -> Option<String> {
    let cost = found.details.cost_micros.filter(|cost| *cost > 0)?;
    Some(formatting::dollars(cost))
}

pub fn agent_facts(found: &Activity) -> Vec<Fact> {
    let its = &found.details;
    let mut facts = vec![
        ("Turns", formatting::grouped(its.turns)),
        ("Longest turn", formatting::spent(its.longest_ms)),
    ];
    if its.turns_counted > 0 {
        facts.extend([
            ("Steps", formatting::grouped(its.steps)),
            ("Failed steps", percent(its.failed, its.steps)),
        ]);
    }
    if its.turns_with_blocks_counted > 0 {
        let share = formatting::capital(&percent(its.turns_blocked, its.turns_with_blocks_counted));
        facts.push(("Blocked turns", share));
    }
    if its.turns_counted > 0 {
        facts.extend([
            ("Context compactions", formatting::grouped(its.compacted)),
            ("Questions for you", formatting::grouped(its.asked)),
        ]);
    }
    facts
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coverage {
    pub summary: String,
    pub rows: Vec<Fact>,
    pub note: &'static str,
}

pub fn coverage(found: &Activity) -> Option<Coverage> {
    let its = &found.details;
    if its.turns == 0 {
        return None;
    }
    let steps_cov = coverage_percent(its.turns_counted, its.turns);
    let commits_cov = coverage_percent(its.turns_with_commits_counted, its.turns);
    let blocks_cov = coverage_percent(its.turns_with_blocks_counted, its.turns);
    let pricing_cov = if found.all.tokens == 0 {
        "100%".into()
    } else if !found.has_bounds {
        "Unknown".into()
    } else {
        coverage_percent(its.priced_tokens, found.all.tokens)
    };

    let pricing_incomplete =
        found.all.tokens > 0 && (!found.has_bounds || its.priced_tokens < found.all.tokens);
    let has_gap = its.turns_counted < its.turns
        || its.turns_with_commits_counted < its.turns
        || (its.turns_with_blocks_counted > 0 && its.turns_with_blocks_counted < its.turns)
        || pricing_incomplete;
    if !has_gap {
        return None;
    }

    let mut parts = vec![];
    if its.turns_counted < its.turns && steps_cov != "Over 99.9%" {
        parts.push(format!("Steps counted for {steps_cov} of turns"));
    }
    if its.turns_with_commits_counted < its.turns {
        parts.push(format!("Commits counted for {commits_cov} of turns"));
    }
    if its.turns_with_blocks_counted > 0 && its.turns_with_blocks_counted < its.turns {
        parts.push(format!("Safeguards for {blocks_cov}"));
    }
    if parts.is_empty() && pricing_incomplete {
        parts.push(format!("API pricing: {pricing_cov}"));
    }
    let summary = if parts.is_empty() {
        format!("Steps counted for {steps_cov} of turns")
    } else {
        parts.join(" · ")
    };

    let mut rows = vec![
        ("Steps and messages", steps_cov),
        ("Commits and line changes", commits_cov),
    ];
    if its.turns_with_blocks_counted > 0 {
        rows.push(("Safeguards", blocks_cov));
    }
    rows.push(("API pricing", pricing_cov));

    Some(Coverage {
        summary,
        rows,
        note: "Rates use only turns with recorded data. Missing counts can lower totals.",
    })
}

#[cfg(test)]
mod tests;
