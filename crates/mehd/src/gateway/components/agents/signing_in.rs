mod reading;
#[cfg(test)]
mod tests;

use super::{
    State,
    adding::{adds, is_wanted},
    profiles::New,
};
use crate::gateway::{
    Gateway, GatewayError, Result, Step, View,
    base::work::{Did, Every, Job, Next},
    shared::{access::Caller, api::asks, signing_in::NOT_OPEN},
};
use crate::now_ms;
use meh_link::{
    answer::{Failure, Request as Asks},
    api::{
        FoundAccount, News, TerminalAction, TerminalChunk, WorkerCommand,
        for_worker::{BeginAgentSignIn, Terminal, WhoSignedIn, terminal_of_sign_in},
        profiles::{
            AgentSignIn, AgentSignInIs, Began, EndAgentSignIn, SendAgentSignInCode, SignInToAgent,
        },
        work::{Key, Kind},
    },
    habitat::HabitatKind,
    pairing::Bytes,
};
use meh_proto::{
    id::{DeviceId, ProfileId},
    profile::{Harness, Site},
};
use reading::{PlainText, asks_again, find_complaint, is_about_the_code, read};
use std::{collections::BTreeMap, time::Duration};
use tokio::{
    sync::broadcast::{
        self,
        error::{RecvError, TryRecvError},
    },
    time::{Instant, timeout_at},
};

const WITHOUT_A_NEW_STAGE: Duration = Duration::from_secs(15 * 60);
const ALL_IN_ALL: Duration = Duration::from_secs(30 * 60);
const LONGEST: Duration = Duration::from_secs(32 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(30);
const STAYS_LISTED: Duration = Duration::from_secs(5 * 60);
const MOST_OPEN: usize = 8;
const MOST_OVER: usize = 16;
const BEGINS_AGAIN: usize = 3;
const LONGEST_SENT: usize = 4 * 1024;
const LONGEST_WHY: usize = 300;
const CHUNKS_HELD: usize = 64;
const NOBODY: &str = "nobody signed in";
const TOOK_TOO_LONG: &str = "it took too long. Start again";
const STOPPED: &str = "the gateway stopped it. Start again";
const ENDED: &str = "somebody ended it";

pub type MarkOn = fn(&View, &str, u32) -> Option<String>;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SignIns {
    runs: BTreeMap<ProfileId, Run>,
    last: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Run {
    number: u64,
    caller: Caller,
    group: Option<String>,
    is: Asked,
    site: Site,
    mark: Option<String>,
    has_begun: bool,
    is_over: bool,
    terminal: Option<u64>,
    codes_sent: usize,
    is_typing: bool,
    wakes: Wakes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    device: DeviceId,
    harness: Harness,
    habitat: HabitatKind,
}

#[derive(Clone, Debug)]
struct Wakes(broadcast::Sender<Wake>);

impl Default for Wakes {
    fn default() -> Self {
        Self(broadcast::Sender::new(CHUNKS_HELD))
    }
}

impl PartialEq for Wakes {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
}

#[derive(Clone, Debug)]
enum Wake {
    Said(String, TerminalChunk),
    SentACode,
    ReadAgain,
}

async fn is_given_up(mut wakes: broadcast::Receiver<Wake>) {
    while !matches!(wakes.recv().await, Err(RecvError::Closed)) {}
}

type Going<T> = std::result::Result<T, Stop>;

enum Stop {
    IsntOurs,
    Failed(String),
}

impl From<GatewayError> for Stop {
    fn from(error: GatewayError) -> Self {
        Self::Failed(error.to_string())
    }
}

struct Ours {
    gateway: Gateway,
    caller: Caller,
    number: u64,
    profile: ProfileId,
    group: Option<String>,
    is: Asked,
    site: Site,
    mark: Option<String>,
    mark_on: MarkOn,
    terminal: Option<u64>,
    is_there: bool,
    codes_heard: usize,
    codes_refused: usize,
    wakes: broadcast::Receiver<Wake>,
    ends_at: Instant,
    stage_ends_at: Instant,
}

#[derive(Default)]
struct Heard {
    all: PlainText,
    since_the_code: Option<PlainText>,
    at: u64,
    page: Option<(String, Option<String>)>,
}

struct Closed {
    refused_the_code: bool,
    complaint: Option<String>,
}

impl Heard {
    fn feed(&mut self, chunk: &TerminalChunk) {
        let bytes = &chunk.bytes.0;
        let end = chunk.at + bytes.len() as u64;
        let known = self.at.saturating_sub(chunk.at).min(bytes.len() as u64);
        let new = &bytes[known as usize..];
        self.all.push(new);
        if let Some(since) = &mut self.since_the_code {
            since.push(new);
        }
        self.at = self.at.max(end);
    }

    fn closed(&self, site: &Site) -> Closed {
        let since = self.since_the_code.as_ref();
        let shown = since.unwrap_or(&self.all).shown();
        let complaint = find_complaint(site, shown);
        Closed {
            refused_the_code: since.is_some()
                && complaint.as_deref().is_some_and(is_about_the_code),
            complaint,
        }
    }
}

impl SignIns {
    fn next_number(&mut self) -> u64 {
        self.last = now_ms().max(self.last + 1);
        self.last
    }

    fn count(&self, is_over: bool) -> usize {
        let all = self.runs.values();
        all.filter(|run| run.is_over == is_over).count()
    }

    fn is_the_oldest_over(&self, but: ProfileId) -> Option<ProfileId> {
        let all = self.runs.iter();
        let over = all.filter(|(id, run)| run.is_over && **id != but);
        over.min_by_key(|(_, run)| run.number).map(|(id, _)| *id)
    }
}

fn shows(view: &mut View, profile: ProfileId, is: Option<AgentSignIn>) {
    view.show(News::AgentSignIn { profile, is });
}

fn key(profile: ProfileId, number: u64) -> Key {
    Key::new(Kind::AgentSignIns, format!("{profile}/{number}"))
}

fn whose(which: &str) -> Option<(ProfileId, u64)> {
    let (profile, number) = which.split_once('/')?;
    Some((profile.parse().ok()?, number.parse().ok()?))
}

fn takes(view: &mut View, profile: ProfileId) -> bool {
    let gone = view.mine_mut::<State>().sign_ins.runs.remove(&profile);
    if let Some(over) = gone.as_ref().filter(|run| run.is_over) {
        let key = key(profile, over.number);
        view.work(|work| {
            if work.joins(&key).is_none() {
                work.stop(&key);
            }
        });
    }
    gone.is_some()
}

fn leaves(view: &mut View, profile: ProfileId) {
    if takes(view, profile) {
        shows(view, profile, None);
    }
}

fn ends(view: &mut View, profile: ProfileId, is: AgentSignInIs) {
    let mine = &mut view.mine_mut::<State>().sign_ins;
    let run = mine.runs.get_mut(&profile).filter(|run| !run.is_over);
    let Some(run) = run else { return };
    (run.is_over, run.wakes) = (true, Wakes::default());
    let shown = AgentSignIn {
        run: run.number,
        device: run.is.device,
        harness: run.is.harness,
        terminal: None,
        is,
    };
    let oldest = mine.is_the_oldest_over(profile);
    if let Some(oldest) = oldest.filter(|_| mine.count(true) > MOST_OVER) {
        leaves(view, oldest);
    }
    shows(view, profile, Some(shown));
}

pub(super) fn forget(step: &mut Step, devices: &[DeviceId], profiles: &[ProfileId]) {
    let is_gone = |(id, run): &(&ProfileId, &Run)| {
        profiles.contains(id)
            || devices.contains(&run.caller.device())
            || devices.contains(&run.is.device)
    };
    let runs = &step.mine::<State>().sign_ins.runs;
    let gone: Vec<_> = runs.iter().filter(is_gone).map(|(id, _)| *id).collect();
    for profile in &gone {
        let (profile, is) = (*profile, None);
        step.show(News::AgentSignIn { profile, is });
    }
    step.change(move |state: &mut State| {
        state.sign_ins.runs.retain(|id, _| !gone.contains(id));
    });
}

pub(super) fn has_output(view: &View, device: DeviceId, terminal: &str, chunk: &TerminalChunk) {
    for run in view.mine::<State>().sign_ins.runs.values() {
        let its = run.terminal.map(terminal_of_sign_in);
        if !run.is_over && run.is.device == device && its.as_deref() == Some(terminal) {
            let said = Wake::Said(terminal.to_owned(), chunk.clone());
            let _ = run.wakes.0.send(said);
        }
    }
}

pub(super) fn is_back(view: &View, device: DeviceId) {
    for run in view.mine::<State>().sign_ins.runs.values() {
        if run.is.device == device {
            let _ = run.wakes.0.send(Wake::ReadAgain);
        }
    }
}

pub async fn start(
    gateway: Gateway,
    caller: Caller,
    asked: SignInToAgent,
    mark_on: MarkOn,
) -> Result<u64> {
    let SignInToAgent {
        profile,
        device,
        harness,
        group,
        habitat,
    } = asked;
    let (site, mark) = gateway.with(|core| {
        let view = core.view();
        let state = &view.index().state;
        if let Some(its) = state.profiles.get(&profile)
            && its.harness != harness
        {
            return Err(Failure::from(its.is_not_for(harness)));
        }
        let no_site = || Failure::from(format!("{} has no sign-in of its own", harness.name()));
        let site = state.ways(harness).site.ok_or_else(no_site)?;
        Ok((site, state.mark_of_agent(harness)))
    })?;
    is_wanted(&gateway, &caller, device, harness)?;
    gateway.with(|core| {
        let mut view = core.view();
        let index = view.index();
        let is = Asked {
            device,
            harness,
            habitat: habitat.unwrap_or_else(|| index.sign_in_lacks(device, profile)),
        };
        let has_it = index
            .workers
            .get(&device)
            .is_none_or(|info| info.agents.versions.contains_key(harness.reported_as()));
        let all = &view.mine::<State>().sign_ins;
        let before = all.runs.get(&profile).filter(|run| !run.is_over);
        let is_joined = |run: &&Run| run.is == is && run.caller.device() != caller.device();
        if let Some(same) = before.filter(is_joined) {
            return Ok(same.number);
        }
        if before.is_none() && all.count(false) >= MOST_OPEN {
            return Err(Failure::from("too many sign-ins are open. Finish one first").into());
        }
        takes(&mut view, profile);
        let mine = &mut view.mine_mut::<State>().sign_ins;
        let number = mine.next_number();
        let run = Run {
            number,
            caller,
            group,
            is,
            site,
            mark,
            has_begun: false,
            is_over: false,
            terminal: None,
            codes_sent: 0,
            is_typing: false,
            wakes: Wakes::default(),
        };
        mine.runs.insert(profile, run);
        let shown = AgentSignIn {
            run: number,
            device,
            harness,
            terminal: None,
            is: match has_it {
                true => AgentSignInIs::Starting,
                false => AgentSignInIs::Installing,
            },
        };
        shows(&mut view, profile, Some(shown));
        let key = key(profile, number);
        let job = Job {
            key: key.clone(),
            every: Every::ONLY_WHEN_ASKED,
            last_ms: None,
            limit: LONGEST,
            is_shown: false,
        };
        view.work(|work| {
            work.want(job, move |gateway, which| runs(gateway, which, mark_on));
            work.again(&key);
        });
        Ok(number)
    })
}

async fn runs(gateway: Gateway, which: String, mark_on: MarkOn) -> Did {
    let taken = whose(&which).and_then(|its| Ours::takes(&gateway, its, mark_on));
    let Some((mut ours, at)) = taken else {
        return Ok(Next::Never);
    };
    let ended = match at {
        At::TheStart => ours.signs_in().await,
        At::WhereItWasStopped => Err(Stop::Failed(STOPPED.to_owned())),
        At::TheEnd => Err(Stop::IsntOurs),
    };
    Ok(ours.ends(ended).await)
}

enum At {
    TheStart,
    WhereItWasStopped,
    TheEnd,
}

impl Ours {
    fn takes(
        gateway: &Gateway,
        (profile, number): (ProfileId, u64),
        mark_on: MarkOn,
    ) -> Option<(Self, At)> {
        gateway.with(|core| {
            let mut view = core.view();
            let runs = &mut view.mine_mut::<State>().sign_ins.runs;
            let run = runs.get_mut(&profile).filter(|run| run.number == number)?;
            let at = match (run.is_over, run.has_begun) {
                (true, _) if run.terminal.is_none() => {
                    runs.remove(&profile);
                    shows(&mut view, profile, None);
                    return None;
                }
                (true, _) => At::TheEnd,
                (false, true) => At::WhereItWasStopped,
                (false, false) => At::TheStart,
            };
            run.has_begun = true;
            let now = Instant::now();
            let ours = Self {
                gateway: gateway.clone(),
                caller: run.caller.clone(),
                number,
                profile,
                group: run.group.clone(),
                is: run.is,
                site: run.site.clone(),
                mark: run.mark.clone(),
                mark_on,
                terminal: run.terminal,
                is_there: false,
                codes_heard: 0,
                codes_refused: 0,
                wakes: run.wakes.0.subscribe(),
                ends_at: now + ALL_IN_ALL,
                stage_ends_at: now + WITHOUT_A_NEW_STAGE,
            };
            Some((ours, at))
        })
    }

    async fn ends(mut self, ended: Going<ProfileId>) -> Next {
        let is = match ended {
            Ok(profile) => {
                self.terminal = None;
                Some(AgentSignInIs::Done { profile })
            }
            Err(Stop::Failed(why)) => Some(AgentSignInIs::Failed {
                why: why.chars().take(LONGEST_WHY).collect(),
            }),
            Err(Stop::IsntOurs) => None,
        };
        self.gateway.with(|core| {
            let mut view = core.view();
            if let Some(is) = is.filter(|_| self.run(&mut view).is_some()) {
                ends(&mut view, self.profile, is);
            }
        });
        self.closes().await;
        self.gateway.with(|core| {
            let mut view = core.view();
            let Some(run) = self.run(&mut view) else {
                return Next::Never;
            };
            run.terminal = None;
            Next::At(now_ms() + STAYS_LISTED.as_millis() as u64)
        })
    }

    fn run<'a>(&self, view: &'a mut View) -> Option<&'a mut Run> {
        let runs = &mut view.mine_mut::<State>().sign_ins.runs;
        let run = runs.get_mut(&self.profile);
        run.filter(|run| run.number == self.number)
    }

    fn goes_on(&self) -> Going<()> {
        self.gateway.with(|core| {
            let mut view = core.view();
            let run = self.run(&mut view).filter(|run| !run.is_over);
            run.map(|_| ()).ok_or(Stop::IsntOurs)
        })
    }

    fn becomes(&mut self, is: AgentSignInIs) -> Going<()> {
        self.has_a_new_stage();
        self.goes_on()?;
        let terminal = self.terminal.filter(|_| self.is_there);
        let shown = AgentSignIn {
            run: self.number,
            device: self.is.device,
            harness: self.is.harness,
            terminal: terminal.map(terminal_of_sign_in),
            is,
        };
        self.gateway.with(|core| {
            shows(&mut core.view(), self.profile, Some(shown));
        });
        Ok(())
    }

    fn has_a_new_stage(&mut self) {
        self.stage_ends_at = Instant::now() + WITHOUT_A_NEW_STAGE;
    }

    async fn next(&mut self) -> Going<Wake> {
        let until = self.ends_at.min(self.stage_ends_at);
        match timeout_at(until, self.wakes.recv()).await {
            Ok(Ok(wake)) => Ok(wake),
            Ok(Err(RecvError::Lagged(_))) => Ok(Wake::ReadAgain),
            Ok(Err(RecvError::Closed)) => Err(Stop::IsntOurs),
            Err(_) => Err(Stop::Failed(TOOK_TOO_LONG.to_owned())),
        }
    }

    async fn asks<R>(&self, request: R, within: Duration) -> Result<R::Reply>
    where
        R: Asks + Into<WorkerCommand>,
    {
        asks(&self.gateway, &self.caller, self.is.device, request, within).await
    }

    async fn closes(&mut self) {
        if let Some(terminal) = self.terminal.take() {
            let terminal = terminal_of_sign_in(terminal);
            let action = TerminalAction::Close;
            let _ = self
                .asks(Terminal { terminal, action }, ANSWERS_WITHIN)
                .await;
        }
    }

    async fn is_back(&mut self) -> Going<()> {
        while !matches!(self.next().await?, Wake::ReadAgain) {}
        Ok(())
    }

    fn takes_a_terminal(&mut self) -> Going<u64> {
        let id = self.gateway.with(|core| {
            let mut view = core.view();
            let id = view.mine_mut::<State>().sign_ins.next_number();
            let run = self.run(&mut view).filter(|run| !run.is_over);
            let run = run.ok_or(Stop::IsntOurs)?;
            run.terminal = Some(id);
            Going::Ok(id)
        })?;
        (self.terminal, self.is_there) = (Some(id), false);
        Ok(id)
    }

    async fn begins(&mut self, id: u64, mut may_be_back: bool) -> Going<Began> {
        loop {
            let mark = self.mark_on_the_device();
            self.is_from_the_same()?;
            let begins = BeginAgentSignIn {
                id,
                harness: self.is.harness,
                profile: self.profile,
                habitat: Some(self.is.habitat),
                mark,
            };
            match self.asks(begins, WITHOUT_A_NEW_STAGE).await {
                Err(GatewayError::CutOff(_)) => may_be_back = true,
                Err(error) if error.is_off() && may_be_back => {}
                began => return Ok(began?),
            }
            self.is_back().await?;
        }
    }

    async fn signs_in(&mut self) -> Going<ProfileId> {
        let mut said = None;
        for tries in 0..=BEGINS_AGAIN {
            let id = self.takes_a_terminal()?;
            if let Began::SignedIn { found } = self.begins(id, tries > 0).await? {
                return self.adds(found);
            }
            self.is_there = true;
            self.becomes(AgentSignInIs::Starting)?;
            let closed = self.follows(&terminal_of_sign_in(id)).await?;
            if let Some(found) = self.who_signed_in(id).await? {
                return self.adds(found);
            }
            said = closed.complaint;
            if !closed.refused_the_code {
                break;
            }
            self.codes_refused += 1;
            self.is_there = false;
            self.becomes(AgentSignInIs::Starting)?;
        }
        Err(Stop::Failed(said.unwrap_or_else(|| NOBODY.to_owned())))
    }

    async fn who_signed_in(&mut self, id: u64) -> Going<Option<FoundAccount>> {
        loop {
            let found = tokio::select! {
                found = self.asks(WhoSignedIn { id }, WITHOUT_A_NEW_STAGE) => found,
                () = is_given_up(self.wakes.resubscribe()) => return Err(Stop::IsntOurs),
            };
            match found {
                Err(error) if error.is_off() => self.is_back().await?,
                found => return Ok(found?),
            }
        }
    }

    fn mark_on_the_device(&self) -> Option<String> {
        self.gateway.with(|core| {
            let view = core.view();
            let knows = view.links_as(self.is.device).knows_extensions;
            self.mark.as_ref()?;
            (self.mark_on)(&view, self.is.harness.slug(), knows)
        })
    }

    fn is_from_the_same(&self) -> Going<()> {
        let mark = self.mark.as_deref();
        let same = self.gateway.with(|core| {
            let view = core.view();
            view.index().state.still_brings(self.is.harness, mark)
        });
        same.map_err(Stop::Failed)
    }

    fn adds(&self, found: FoundAccount) -> Going<ProfileId> {
        self.goes_on()?;
        self.is_from_the_same()?;
        let models = Some((self.is.device, found.models)).filter(|(_, its)| !its.is_empty());
        let new = New {
            id: self.profile,
            group: self.group.clone(),
            harness: self.is.harness,
            account: found.account,
            secret: None,
        };
        Ok(adds(&self.gateway, &self.caller, new, models)?)
    }

    fn hears_of_a_code(&mut self, heard: &mut Heard) {
        let sent = self.gateway.with(|core| {
            let run = self.run(&mut core.view()).map(|run| run.codes_sent);
            run.unwrap_or_default()
        });
        if sent > self.codes_heard {
            self.codes_heard = sent;
            self.has_a_new_stage();
            heard.since_the_code = Some(PlainText::default());
        }
    }

    fn hears_whats_left(&mut self, of: &str, heard: &mut Heard) {
        loop {
            match self.wakes.try_recv() {
                Ok(Wake::Said(terminal, chunk)) if terminal == of => heard.feed(&chunk),
                Ok(_) | Err(TryRecvError::Lagged(_)) => {}
                Err(TryRecvError::Empty | TryRecvError::Closed) => return,
            }
        }
    }

    async fn follows(&mut self, terminal: &str) -> Going<Closed> {
        let site = self.site.clone();
        let mut heard = Heard::default();
        let mut has_missed_some = true;
        loop {
            if has_missed_some {
                let reads = Terminal {
                    terminal: terminal.to_owned(),
                    action: TerminalAction::Read,
                };
                let read = self.asks(reads, ANSWERS_WITHIN).await;
                self.hears_of_a_code(&mut heard);
                match read {
                    Ok(Some(chunk)) => {
                        heard.feed(&chunk);
                        has_missed_some = false;
                    }
                    Ok(None) | Err(GatewayError::Worker(_)) => {
                        self.hears_whats_left(terminal, &mut heard);
                        return Ok(heard.closed(&site));
                    }
                    Err(_) => {}
                }
            }
            self.shows_where_it_is(&mut heard)?;
            let wake = self.next().await?;
            self.hears_of_a_code(&mut heard);
            match wake {
                Wake::Said(of, _) if of != terminal => {}
                Wake::Said(_, chunk) if chunk.bytes.0.is_empty() => {
                    return Ok(heard.closed(&site));
                }
                Wake::Said(_, chunk) if chunk.at > heard.at => has_missed_some = true,
                Wake::Said(_, chunk) => heard.feed(&chunk),
                Wake::ReadAgain => has_missed_some = true,
                Wake::SentACode => {}
            }
        }
    }

    fn shows_where_it_is(&mut self, heard: &mut Heard) -> Going<()> {
        let site = &self.site;
        let since = heard.since_the_code.as_ref();
        let asks_again = since.is_some_and(|its| asks_again(site, its.shown()));
        if heard.page.is_some() && !asks_again {
            return Ok(());
        }
        let new = since.unwrap_or(&heard.all).shown();
        let Some((url, code)) = read(site, new).or_else(|| heard.page.take()) else {
            return Ok(());
        };
        if url.len() > LONGEST_SENT {
            return Err(Stop::Failed("its sign-in page couldn't be read".to_owned()));
        }
        heard.since_the_code = None;
        heard.page = Some((url.clone(), code.clone()));
        self.codes_refused += usize::from(asks_again);
        self.becomes(AgentSignInIs::Open {
            url,
            code,
            codes_refused: self.codes_refused,
        })
    }
}

fn cleaned(code: &str) -> Result<String> {
    let line = code.trim().lines().next().unwrap_or_default();
    let line: String = line.chars().filter(|c| !c.is_control()).collect();
    match line.len() {
        0 => Err(Failure::from("paste the code from the sign-in page").into()),
        1..=LONGEST_SENT => Ok(line),
        _ => Err(Failure::from("that's too long for a code").into()),
    }
}

pub(super) async fn send_code(
    gateway: Gateway,
    caller: Caller,
    asked: SendAgentSignInCode,
) -> Result<()> {
    let line = cleaned(&asked.code.0)?;
    let profile = asked.profile;
    let (was, terminal) = gateway.with(|core| {
        let mut view = core.view();
        let was = view.index().agent_sign_ins.get(&profile).cloned();
        let was = was.filter(|its| asked.run.is_none_or(|run| run == its.run));
        let was = was.filter(|its| matches!(its.is, AgentSignInIs::Open { code: None, .. }));
        let was = was.ok_or_else(|| Failure::from(NOT_OPEN))?;
        let terminal = was.terminal.clone();
        let terminal = terminal.ok_or_else(|| Failure::from(NOT_OPEN))?;
        let runs = &mut view.mine_mut::<State>().sign_ins.runs;
        let run = runs.get_mut(&profile).filter(|run| !run.is_typing);
        let run = run.ok_or_else(|| Failure::from(NOT_OPEN))?;
        (run.is_typing, run.codes_sent) = (true, run.codes_sent + 1);
        let _ = run.wakes.0.send(Wake::SentACode);
        Result::Ok((was, terminal))
    })?;
    let bytes = Bytes(format!("{line}\r").into_bytes());
    let action = TerminalAction::Type { bytes };
    let types = Terminal { terminal, action };
    let typed = asks(&gateway, &caller, was.device, types, ANSWERS_WITHIN).await;
    gateway.with(|core| {
        let mut view = core.view();
        let runs = &mut view.mine_mut::<State>().sign_ins.runs;
        let run = runs.get_mut(&profile).filter(|run| run.number == was.run);
        if let Some(run) = run {
            run.is_typing = false;
        }
        if typed.is_ok() && view.index().agent_sign_ins.get(&profile) == Some(&was) {
            let is = AgentSignInIs::Checking;
            shows(&mut view, profile, Some(AgentSignIn { is, ..was }));
        }
    });
    typed.map(|_| ())
}

pub(super) async fn end(gateway: Gateway, _: Caller, asked: EndAgentSignIn) -> Result<()> {
    let EndAgentSignIn { profile, run } = asked;
    gateway.with(|core| {
        let mut view = core.view();
        let its = view.mine::<State>().sign_ins.runs.get(&profile);
        if its.is_some_and(|its| its.number == run) {
            let why = ENDED.to_owned();
            ends(&mut view, profile, AgentSignInIs::Failed { why });
        }
    });
    Ok(())
}
