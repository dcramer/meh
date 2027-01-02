use crate::{
    client_state::Problem,
    drafts::Posted,
    link::{BoxFuture, Link, ReconnectBackoff},
    query::Queries,
};
use meh_link::{
    api::{Endpoint, ErrorCode, Index, SpaceSummary},
    client::ClientError,
    icons,
};
use meh_proto::id::{SpaceId, ThreadId};
use std::{
    any::Any,
    collections::BTreeMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{sync::watch, task::AbortHandle, time::Instant};

mod endpoints;
#[cfg(test)]
mod tests;

pub use endpoints::*;

pub(crate) const MAY_HAVE_WORKED: &str = "Couldn't confirm the change";
const UNTIL_ITS_SENT: Duration = Duration::from_secs(10);
pub(crate) const FOR_A_DROP: Duration = Duration::from_secs(60);
const BETWEEN_TRIES: Duration = Duration::from_secs(1);

type Result<T> = std::result::Result<T, ClientError>;

pub trait Act: Send + Sync + 'static {
    type Answer: Send + Sync + 'static;

    const NAME: &'static str;

    fn same_as(&self) -> Option<String> {
        None
    }

    fn replaces(&self) -> Option<String> {
        None
    }

    fn to(&self, index: &Index) -> String;

    fn goes_with(&self) -> Option<ThreadId> {
        None
    }

    fn said(&self) -> Option<&Posted> {
        None
    }

    fn begins_while_away(&self) -> bool {
        false
    }

    fn itself(&self) -> &dyn Any
    where
        Self: Sized,
    {
        self
    }

    fn makes_old(&self, _: &Queries) {}

    fn shows(&self, _: &Self::Answer, _: &Index, _: &Queries) {}

    fn space_id(&self) -> Option<SpaceId> {
        None
    }

    fn space_update(&self, _: &Self::Answer, _: &Index) -> Option<SpaceSummary> {
        None
    }

    fn didnt(&self, _: &Self::Answer) -> Option<Didnt> {
        None
    }

    fn but(&self, _: &Self::Answer, _: &Index) -> Vec<Problem> {
        vec![]
    }

    fn go(&self, goes: Goes) -> BoxFuture<Result<Self::Answer>>;
}

pub struct Didnt {
    pub why: String,
    pub may_have_worked: bool,
}

pub trait Repeats: Endpoint + Clone {}

pub fn sum_of(what: &impl serde::Serialize) -> String {
    icons::sum_of(&serde_json::to_vec(what).unwrap_or_default())
}

pub(crate) fn may_have_arrived(error: &ClientError) -> bool {
    match error {
        ClientError::Refused { code, .. } => *code == ErrorCode::TooSlow,
        error => error.may_have_arrived(),
    }
}

pub(crate) fn wasnt_sent(error: &ClientError) -> bool {
    match error {
        ClientError::Unreachable { .. } => true,
        ClientError::Refused { code, .. } => matches!(code, ErrorCode::Moving | ErrorCode::Busy),
        _ => false,
    }
}

#[derive(Clone)]
pub struct Goes {
    link: Link,
    is_unsure: Arc<AtomicBool>,
    opens: Arc<dyn Fn(String) + Send + Sync>,
}

impl NotDone {
    pub fn is_refused(&self) -> bool {
        let is_no_answer = |code| {
            matches!(
                code,
                ErrorCode::Moving | ErrorCode::Offline | ErrorCode::TooSlow | ErrorCode::Busy
            )
        };
        self.code.is_some_and(|code| !is_no_answer(code))
    }

    pub fn words(&self) -> String {
        match self.may_have_arrived {
            true => format!("{}. It may have worked", self.why),
            false => self.why.clone(),
        }
    }
}

impl Goes {
    pub(crate) fn new(link: Link, opens: impl Fn(String) + Send + Sync + 'static) -> Self {
        Self {
            link,
            is_unsure: Arc::default(),
            opens: Arc::new(opens),
        }
    }

    pub fn opens_page(&self, url: String) {
        (self.opens)(url);
    }

    pub(crate) fn is_unsure(&self) -> bool {
        self.is_unsure.load(Ordering::Acquire)
    }

    pub async fn tell<E: Endpoint + Clone>(&self, asked: E) -> Result<E::Answer> {
        let is_again = |error: &ClientError| wasnt_sent(error);
        self.tries(asked, UNTIL_ITS_SENT, is_again).await
    }

    pub async fn tell_again<E: Repeats>(&self, asked: E, within: Duration) -> Result<E::Answer> {
        self.tries(asked, within, ClientError::is_no_answer).await
    }

    async fn tries<E: Endpoint + Clone>(
        &self,
        asked: E,
        within: Duration,
        is_again: impl Fn(&ClientError) -> bool,
    ) -> Result<E::Answer> {
        let (began, was_unsure) = (Instant::now(), self.is_unsure());
        let mut patience = ReconnectBackoff::of_an_app();
        loop {
            #[expect(
                clippy::disallowed_methods,
                reason = "this is the path for what needs an answer"
            )]
            let answer = self.link.tell(asked.clone()).while_its_wanted().await;
            let is_unsure = match &answer {
                Ok(_) => was_unsure,
                Err(error) => self.is_unsure() || may_have_arrived(error),
            };
            self.is_unsure.store(is_unsure, Ordering::Release);
            let left = within.checked_sub(began.elapsed());
            let left = left.filter(|_| answer.as_ref().is_err_and(&is_again));
            let Some(left) = left else {
                return answer;
            };
            let rests = tokio::time::sleep(BETWEEN_TRIES);
            let waits = async { tokio::join!(self.link.waits(&mut patience), rests) };
            if tokio::time::timeout(left, waits).await.is_err() {
                return answer;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NotDone {
    pub problem: Box<Problem>,
    pub why: String,
    pub code: Option<ErrorCode>,
    pub may_have_arrived: bool,
}

pub type Ended<T> = std::result::Result<Arc<T>, NotDone>;

enum Now<T> {
    Goes,
    Is(Ended<T>),
    IsLeft,
}

impl<T> Clone for Now<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Goes => Self::Goes,
            Self::Is(ended) => Self::Is(ended.clone()),
            Self::IsLeft => Self::IsLeft,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Tells {
    pub gateway: u64,
    pub now_at: Arc<AtomicU64>,
    pub to: Arc<dyn Fn(Problem) + Send + Sync>,
}

impl Tells {
    fn is_left(&self) -> bool {
        self.now_at.load(Ordering::Acquire) != self.gateway
    }
}

pub(crate) struct One<T> {
    now: watch::Sender<Now<T>>,
    unheard: Mutex<Option<Problem>>,
    tells: Tells,
}

impl<T> One<T> {
    fn new(tells: Tells) -> Arc<Self> {
        Arc::new(Self {
            now: watch::Sender::new(Now::Goes),
            unheard: Mutex::default(),
            tells,
        })
    }

    fn unheard(&self) -> std::sync::MutexGuard<'_, Option<Problem>> {
        self.unheard.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn ends(&self, ended: Ended<T>) {
        *self.unheard() = ended.as_ref().err().map(|it| (*it.problem).clone());
        self.now.send_replace(Now::Is(ended));
    }
}

impl<T> Drop for One<T> {
    fn drop(&mut self) {
        if let Some(problem) = self.unheard().take() {
            (self.tells.to)(problem);
        }
    }
}

trait Leaves: Send + Sync {
    fn is_left(&self);
}

impl<T: Send + Sync> Leaves for One<T> {
    fn is_left(&self) {
        self.now.send_replace(Now::IsLeft);
    }
}

pub struct Doing<A: Act>(Arc<One<A::Answer>>);

impl<A: Act> Doing<A> {
    pub(crate) fn never_began(not_done: NotDone, tells: Tells) -> Self {
        let one = One::new(tells);
        one.ends(Err(not_done));
        Self(one)
    }

    pub async fn ended(&self) -> Option<Ended<A::Answer>> {
        let mut now = self.0.now.subscribe();
        let is_over = |now: &Now<A::Answer>| !matches!(now, Now::Goes);
        let now = now.wait_for(is_over).await.ok()?;
        match &*now {
            Now::Is(ended) if !self.0.tells.is_left() => Some(ended.clone()),
            _ => None,
        }
    }

    pub fn is_heard(&self) {
        self.0.unheard().take();
    }
}

trait Held: Send + Sync {
    fn held(&self) -> &dyn Any;
}

impl<A: Act> Held for A {
    fn held(&self) -> &dyn Any {
        self.itself()
    }
}

struct Entry {
    number: u64,
    page: Option<String>,
    replaces: Option<String>,
    act: Arc<dyn Held>,
    one: Arc<dyn Any + Send + Sync>,
    leaves: Arc<dyn Leaves>,
    task: AbortHandle,
}

pub(crate) struct Began<A: Act> {
    pub name: String,
    pub number: u64,
    pub act: Arc<A>,
    pub one: Arc<One<A::Answer>>,
    pub at: Instant,
}

fn name_of<A: Act>(act: &A) -> Option<String> {
    let same = act.same_as()?;
    Some(format!("{} as {same}", A::NAME))
}

fn replaces_as<A: Act>(act: &A) -> Option<String> {
    let what = act.replaces()?;
    Some(format!("{} for {what}", A::NAME))
}

#[derive(Default)]
pub(crate) struct Acts {
    going: BTreeMap<String, Entry>,
    numbers: u64,
}

impl Acts {
    pub fn find<A: Act>(&self, act: &A) -> Option<Doing<A>> {
        let its = self.going.get(&name_of(act)?)?;
        its.one.clone().downcast().ok().map(Doing)
    }

    pub fn one_of<A: Act>(&self, which: impl Fn(&A) -> bool) -> Option<Doing<A>> {
        let (_, its) = self.those(which).next()?;
        its.one.clone().downcast().ok().map(Doing)
    }

    fn those<'a, A: Act>(
        &'a self,
        which: impl Fn(&A) -> bool + 'a,
    ) -> impl Iterator<Item = (&'a String, &'a Entry)> {
        self.going
            .iter()
            .filter(move |(_, its)| its.act.held().downcast_ref().is_some_and(&which))
    }

    pub fn is_going<A: Act>(&self, which: impl Fn(&A) -> bool) -> bool {
        self.those(which).next().is_some()
    }

    pub fn page_of<'a, A: Act>(&'a self, which: impl Fn(&A) -> bool + 'a) -> Option<&'a str> {
        self.those(which).find_map(|(_, its)| its.page.as_deref())
    }

    pub fn begins<A: Act>(
        &mut self,
        act: A,
        tells: Tells,
        spawns: impl FnOnce(Began<A>) -> AbortHandle,
    ) -> Doing<A> {
        self.numbers += 1;
        let number = self.numbers;
        let name = name_of(&act).unwrap_or_else(|| format!("{} {number}", A::NAME));
        let (one, act) = (One::new(tells), Arc::new(act));
        let task = spawns(Began {
            name: name.clone(),
            number,
            act: act.clone(),
            one: one.clone(),
            at: Instant::now(),
        });
        let entry = Entry {
            number,
            page: None,
            replaces: replaces_as(&*act),
            act,
            one: one.clone(),
            leaves: one.clone(),
            task,
        };
        self.going.insert(name, entry);
        Doing(one)
    }

    pub fn opens(&mut self, name: &str, number: u64, url: &str) -> bool {
        let its = self.going.get_mut(name);
        let its = its.filter(|its| its.number == number);
        its.map(|its| its.page = Some(url.to_owned())).is_some()
    }

    pub fn ends(&mut self, name: &str, number: u64) -> bool {
        let is_its = self.going.get(name).is_some_and(|its| its.number == number);
        is_its && self.going.remove(name).is_some()
    }

    pub fn stops<A: Act>(&mut self, which: impl Fn(&A) -> bool) -> bool {
        let names: Vec<_> = self.those(which).map(|(name, _)| name.clone()).collect();
        let gone = names.iter().filter_map(|name| self.going.remove(name));
        gone.map(Entry::stops).count() > 0
    }

    pub fn stops_what_it_replaces<A: Act>(&mut self, act: &A) {
        let what = replaces_as(act);
        let is_it = |its: &mut Entry| what.is_some() && its.replaces == what;
        let gone = self.going.extract_if(.., |_, its| is_it(its));
        gone.for_each(|(_, its)| its.stops());
    }

    pub fn stop_all(&mut self) {
        std::mem::take(&mut self.going)
            .into_values()
            .for_each(Entry::stops);
    }
}

impl Entry {
    fn stops(self) {
        self.task.abort();
        self.leaves.is_left();
    }
}
