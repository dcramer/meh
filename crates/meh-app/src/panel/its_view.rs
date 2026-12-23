use crate::{
    look::look,
    rows::{Row, group},
    shell::{At, Shell},
    ui::{self, Weight, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    connectors,
    extensions::{Id, drawn::LastDrawn},
    link::{BoxFuture, Link},
    now_ms,
    query::{Fresh, Gets, LiveQuery, Query, Shows, Version},
    sidebar::Page,
};
use meh_extensions::{Account, Ask, Destination, Drawn, Extension, InAccount, OfAccount, SendsTo};
use meh_link::{
    api::{
        Index,
        exports::{EndDestination, RemoveExport, SendThreadsTo, SetExport},
        extensions::{AccountAnswer, GetAccountUser, ReadAccount, WriteToAccount, Written},
    },
    client::ClientError,
    shared,
};
use meh_proto::{extension::ExtensionId, id::ClickId, ui::View};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const IS_SLOW: Duration = Duration::from_millis(400);
const STOPPED: &str = "It was stopped";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Settings,
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Of {
    id: ExtensionId,
    part: Part,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawnBy {
    mark: String,
    sign_in: String,
}

#[derive(Clone, PartialEq)]
struct DrawnFor {
    by: DrawnBy,
    its: InAccount,
}

#[derive(Clone)]
struct InAnAccount {
    it: Arc<Extension>,
    of: Of,
    drawn_for: DrawnFor,
    at: Option<Value>,
}

impl Query for InAnAccount {
    type Answer = LastDrawn;

    const NAME: &'static str = "InAnAccount";

    fn key(&self) -> String {
        let DrawnFor { by, its } = &self.drawn_for;
        let to = its.sends_to.as_ref();
        let to = to.map(|to| (&to.label, &to.value));
        let Of { id, part } = self.of;
        json!([
            id,
            part,
            by.mark,
            by.sign_in,
            its.account.signed_in,
            to,
            self.at
        ])
        .to_string()
    }

    fn version(&self, _: &Index) -> Version {
        Version::newest()
    }

    fn ask(&self, _: &Index, gets: Gets<LastDrawn>) -> BoxFuture<Result<LastDrawn, ClientError>> {
        let reader = Reader {
            gets,
            extension: self.of.id,
            drawn_for: self.drawn_for.by.sign_in.clone(),
            had_no_answer: AtomicBool::new(false),
        };
        let its = self.clone();
        Box::pin(async move { reader.draws(its).await })
    }
}

struct Reader {
    gets: Gets<LastDrawn>,
    extension: ExtensionId,
    drawn_for: String,
    had_no_answer: AtomicBool,
}

impl Reader {
    fn heard<T>(&self, answer: Result<T, ClientError>) -> Result<T, ClientError> {
        if answer.as_ref().is_err_and(ClientError::is_no_answer) {
            self.had_no_answer.store(true, Ordering::Relaxed);
        }
        answer
    }

    async fn who_it_is(&self, its: InAccount) -> Result<InAccount, ClientError> {
        if !its.account.signed_in {
            return Ok(its);
        }
        let asked = who(self.extension, &self.drawn_for);
        let user = self.heard(self.gets.ask(asked).await)?;
        Ok(known_as(its, user.user_id))
    }

    async fn draws(&self, its: InAnAccount) -> Result<LastDrawn, ClientError> {
        let InAnAccount {
            it,
            of,
            drawn_for,
            at,
        } = its;
        let known = self.who_it_is(drawn_for.its.clone()).await;
        let answers = |ask| self.answer(ask);
        let drawn = match of.part {
            Part::Settings => {
                if known.is_err() {
                    self.gets.lacks_something();
                }
                let its = known.unwrap_or(drawn_for.its);
                let view = it.settings(&its, at, answers).await;
                let up = Value::Null;
                view.map(|view| Drawn { view, up })
            }
            Part::Page => {
                let at = at.unwrap_or_default();
                it.page_of_account(&known?, at, answers).await
            }
        };
        match drawn {
            Ok(Drawn { view, up }) => Ok(LastDrawn { view, up }),
            Err(_) if self.had_no_answer.load(Ordering::Relaxed) => Err(ClientError::Lost),
            Err(why) => Err(ClientError::GaveUp(why)),
        }
    }

    async fn answer(&self, ask: Ask) -> Result<Value, String> {
        let Ask::Account(OfAccount::Get {
            url,
            most_requests,
            within_ms,
        }) = ask
        else {
            return Err("only a click can ask for that".to_owned());
        };
        let asked = ReadAccount {
            extension: self.extension,
            drawn_for: self.drawn_for.clone(),
            url,
            most_requests,
            within_ms,
        };
        let answer = self.heard(self.gets.ask(asked).await);
        if may_be_there_later(&answer) {
            self.gets.lacks_something();
        }
        answer
            .map(|answer| json!(answer))
            .map_err(|error| error.to_string())
    }
}

fn who(extension: ExtensionId, drawn_for: &str) -> GetAccountUser {
    GetAccountUser {
        extension,
        drawn_for: drawn_for.to_owned(),
    }
}

fn known_as(its: InAccount, user_id: Option<String>) -> InAccount {
    let account = Account {
        user_id,
        ..its.account
    };
    InAccount { account, ..its }
}

#[derive(Clone, PartialEq)]
struct Good {
    view: View,
    up: Value,
    at: Option<Value>,
    is_a_step: bool,
    drawn_for: DrawnFor,
}

#[derive(PartialEq)]
struct Picked {
    key: String,
    value: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
struct Trouble {
    why: String,
    at: Option<Value>,
}

type Sent = Option<SendsTo>;

struct Told {
    before: Sent,
    now: Sent,
}

#[derive(Default)]
pub struct ItsView {
    of: Option<Of>,
    good: Option<Good>,
    trouble: Option<Trouble>,
    looking: Option<Value>,
    shown: Option<LiveQuery<InAnAccount>>,
    is_awaited: bool,
    drawn: Option<Arc<LastDrawn>>,
    takes_a_step: bool,
    before_a_new_one: Option<Option<Value>>,
    drawn_for: Option<DrawnFor>,
    picked: Option<Picked>,
    told: Option<Told>,
    acting: Option<Rc<()>>,
    is_outdated: bool,
    slow: Option<Task<()>>,
    is_slow: bool,
}

pub(super) struct Rendered {
    pub view: Option<View>,
    pub row: Option<Stateful<Div>>,
    pub up: Option<Value>,
}

impl ItsView {
    fn starts_over_for(&mut self, its: Option<&(Of, DrawnFor)>) -> bool {
        let of = its.map(|(of, _)| *of);
        let is_elses = its.is_some_and(|(of, now)| self.is_somebody_elses(of.part, now));
        let starts_over = self.of != of || is_elses;
        if starts_over {
            *self = Self {
                of,
                ..Self::default()
            };
        }
        starts_over
    }

    fn is_somebody_elses(&self, part: Part, now: &DrawnFor) -> bool {
        self.drawn_for.as_ref().is_some_and(|was| match part {
            Part::Page => was != now,
            Part::Settings => was.its.account.signed_in && was.by.sign_in != now.by.sign_in,
        })
    }

    pub fn drawn_by(&self) -> Option<DrawnBy> {
        self.good.as_ref().map(|good| good.drawn_for.by.clone())
    }

    pub fn waits(&self) -> bool {
        self.acting.is_some() || self.picked.is_some() || self.is_outdated
    }

    pub fn is_slow(&self) -> bool {
        self.is_slow
    }

    pub fn view(&self) -> Option<&View> {
        self.good.as_ref().map(|good| &good.view)
    }

    pub fn is_slow_to_open(&self) -> bool {
        self.is_slow && self.picked.is_none()
    }

    pub fn picked_in(&self, key: &str) -> Option<Option<&Value>> {
        let picked = self.picked.as_ref().filter(|picked| picked.key == key);
        picked.map(|picked| picked.value.as_ref())
    }

    fn opens(&mut self, at: Option<&Value>) {
        if self.picked.is_none() {
            self.takes_a_step = at.is_some_and(|at| !at.is_null());
        }
    }

    fn up(&self) -> Option<Value> {
        let good = self.good.as_ref()?;
        (good.is_a_step || !good.up.is_null()).then(|| good.up.clone())
    }

    fn looks(&mut self, shown: LiveQuery<InAnAccount>) {
        self.shown = Some(shown);
        self.awaits();
    }

    fn awaits(&mut self) {
        (self.is_awaited, self.drawn) = (true, None);
    }

    fn follows(&mut self) -> bool {
        let now = self.shown.as_ref().map(LiveQuery::without_drawing);
        now.is_some_and(|now| self.takes(now))
    }

    fn takes(&mut self, now: Shows<LastDrawn>) -> bool {
        if self.acting.is_some() {
            return false;
        }
        let its = now.here().cloned();
        let is_new = |its: &Arc<LastDrawn>| {
            let had = self.drawn.as_ref();
            had.is_none_or(|had| !Arc::ptr_eq(had, its))
        };
        match (its, now.is()) {
            (its, Fresh::Failed(why)) if self.is_awaited => {
                if let Some(last) = its {
                    self.shows_the_last(&last);
                }
                self.drew(Err(why));
            }
            (Some(its), Fresh::Coming) if self.is_awaited && self.good.is_none() => {
                self.shows_the_last(&its);
            }
            (_, Fresh::AsOf(_)) if self.is_outdated => return false,
            (Some(its), Fresh::Now | Fresh::AsOf(_)) if self.is_awaited || is_new(&its) => {
                match &self.trouble {
                    _ if self.is_awaited => {}
                    Some(trouble) => self.looking = trouble.at.clone(),
                    None => {
                        self.shows_it_again(its);
                        return true;
                    }
                }
                self.drew(Ok(LastDrawn::clone(&its)));
                self.drawn = Some(its);
            }
            _ => return false,
        }
        true
    }

    fn shows_the_last(&mut self, last: &LastDrawn) {
        if let Some(drawn_for) = self.drawn_for.clone().filter(|_| self.good.is_none()) {
            self.good = Some(Good {
                view: last.view.clone(),
                up: last.up.clone(),
                at: self.looking.clone(),
                is_a_step: false,
                drawn_for,
            });
        }
    }

    fn shows_it_again(&mut self, its: Arc<LastDrawn>) {
        if let Some(good) = &mut self.good {
            (good.view, good.up) = (its.view.clone(), its.up.clone());
        }
        self.drawn = Some(its);
    }

    fn has_ended(&mut self) {
        self.picked = None;
        self.slow = None;
        self.is_slow = false;
    }

    fn is_outdated_until_drawn(&mut self) {
        self.is_outdated = self.is_awaited;
    }

    fn should_draw(&mut self, now: &DrawnFor) -> bool {
        if self.acting.is_some() || self.drawn_for.as_ref() == Some(now) {
            return false;
        }
        if let Some(trouble) = self.trouble.as_ref().filter(|_| self.is_outdated) {
            self.looking = trouble.at.clone();
        }
        true
    }

    fn leaves_the_new_one(&mut self) {
        if let Some(before) = self.before_a_new_one.take() {
            self.looking = before;
        }
    }

    fn sends_to(&self, known: Sent) -> Sent {
        match &self.told {
            Some(told) if told.before == known => told.now.clone(),
            _ => known,
        }
    }

    fn drew(&mut self, drawn: Result<LastDrawn, String>) {
        self.has_ended();
        self.is_awaited = false;
        let now = self.drawn_for.clone();
        match (drawn, now) {
            (Ok(LastDrawn { view, up }), Some(drawn_for)) => {
                self.trouble = None;
                self.is_outdated = false;
                let at = self.looking.clone();
                let shown_before = self.good.take().and_then(|good| good.at);
                let before = self.before_a_new_one.take().unwrap_or(shown_before);
                self.before_a_new_one = view.makes_a_new_one().then_some(before);
                let is_picked = at.as_ref().is_some_and(|at| view.is_chosen_on_top(at));
                self.good = Some(Good {
                    view,
                    up,
                    at,
                    is_a_step: self.takes_a_step && !is_picked,
                    drawn_for,
                });
            }
            (Err(why), now) => {
                self.good
                    .take_if(|good| Some(&good.drawn_for) != now.as_ref());
                let at = self.looking.clone();
                self.trouble = Some(Trouble { why, at });
                if let Some(good) = &self.good {
                    self.looking = good.at.clone();
                    self.takes_a_step = good.is_a_step;
                }
            }
            (Ok(_), None) => {}
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Asked {
    #[default]
    No,
    Refused,
    Done,
    MayHaveWorked(String),
}

impl Asked {
    fn failed(error: &ClientError) -> Self {
        match error.may_have_arrived() {
            true => Self::MayHaveWorked(error.to_string()),
            false => Self::Refused,
        }
    }
}

#[derive(Debug, Default)]
struct Did {
    post: Asked,
    place: Option<ClickId>,
    choice: Asked,
    told: Option<Sent>,
}

impl Did {
    fn posted(&mut self, click: ClickId, answer: &Result<Written, ClientError>) {
        self.post = match answer {
            Ok(Written::Answered { status, .. }) => match status {
                200..300 => Asked::Done,
                _ => Asked::Refused,
            },
            Ok(Written::MayHaveWorked { why }) => Asked::MayHaveWorked(why.clone()),
            Err(error) => Asked::failed(error),
        };
        let has_a_place = answer.is_ok() || self.post != Asked::Refused;
        self.place = has_a_place.then_some(click);
    }

    fn chose(&mut self, to: Sent, answer: &Result<(), ClientError>) {
        self.choice = match answer {
            Ok(()) => Asked::Done,
            Err(error) => Asked::failed(error),
        };
        match self.choice {
            Asked::Done => self.told = Some(to),
            Asked::MayHaveWorked(_) => self.told = None,
            Asked::No | Asked::Refused => {}
        }
    }

    fn may_have_worked(&self) -> Option<&str> {
        [&self.post, &self.choice].into_iter().find_map(|asked| {
            let Asked::MayHaveWorked(why) = asked else {
                return None;
            };
            Some(why.as_str())
        })
    }

    fn may_have_changed_something(&self) -> bool {
        self.told.is_some() || self.post == Asked::Done || self.may_have_worked().is_some()
    }
}

struct Asker {
    link: Link,
    extension: ExtensionId,
    drawn_by: DrawnBy,
    click: ClickId,
    off_is_for_all: bool,
    did: Arc<Mutex<Did>>,
}

fn may_be_there_later(answer: &Result<AccountAnswer, ClientError>) -> bool {
    match answer {
        Ok(answer) => answer.failed.is_some() || matches!(answer.status, 429 | 500..),
        Err(_) => true,
    }
}

impl Asker {
    fn new(link: &Link, extension: ExtensionId, drawn_by: DrawnBy, off_is_for_all: bool) -> Self {
        Self {
            link: link.clone(),
            extension,
            drawn_by,
            click: ClickId::made_at(now_ms()),
            off_is_for_all,
            did: Arc::default(),
        }
    }

    async fn who_it_is(&self, its: InAccount) -> Result<InAccount, ClientError> {
        if !its.account.signed_in {
            return Ok(its);
        }
        let asked = who(self.extension, &self.drawn_by.sign_in);
        let user_id = self.link.ask(asked).await?.user_id;
        Ok(known_as(its, user_id))
    }

    async fn posts(&self, url: String, body: Value) -> Result<Value, String> {
        let DrawnBy { mark, sign_in } = self.drawn_by.clone();
        self.did.lock().unwrap().post = Asked::MayHaveWorked(STOPPED.to_owned());
        let asked = WriteToAccount {
            extension: self.extension,
            drawn_for: sign_in,
            mark,
            click: self.click,
            url,
            body,
        };
        let answer = self.link.tell(asked).await;
        self.did.lock().unwrap().posted(self.click, &answer);
        match answer {
            Ok(Written::Answered { status, json }) => Ok(json!({"status": status, "json": json})),
            Ok(Written::MayHaveWorked { why }) => Err(why),
            Err(error) => Err(error.to_string()),
        }
    }

    async fn sends_threads_to(&self, to: Option<Destination>) -> Result<Value, String> {
        let (extension, drawn_for) = (self.extension, self.drawn_by.sign_in.clone());
        let sent = to.as_ref().map(|to| SendsTo {
            label: to.label.clone(),
            value: to.value.clone(),
        });
        let click = {
            let mut did = self.did.lock().unwrap();
            did.choice = Asked::MayHaveWorked(STOPPED.to_owned());
            did.place
        };
        let answer = match to {
            Some(to) => {
                let asked = SendThreadsTo {
                    extension,
                    drawn_for,
                    url: to.url,
                    pointer: to.pointer,
                    label: to.label,
                    value: to.value,
                    click,
                };
                self.link.tell(asked).await
            }
            None if self.off_is_for_all => self.link.tell(RemoveExport { click }).await,
            None => {
                let asked = EndDestination {
                    extension,
                    drawn_for,
                    click,
                };
                self.link.tell(asked).await
            }
        };
        self.did.lock().unwrap().chose(sent, &answer);
        answer
            .map(|()| Value::Null)
            .map_err(|error| error.to_string())
    }

    async fn answer(self: Arc<Self>, ask: Ask) -> Result<Value, String> {
        match ask {
            Ask::Account(OfAccount::Get {
                url,
                most_requests,
                within_ms,
            }) => {
                let asked = ReadAccount {
                    extension: self.extension,
                    drawn_for: self.drawn_by.sign_in.clone(),
                    url,
                    most_requests,
                    within_ms,
                };
                let answer = self.link.ask(asked).await;
                answer
                    .map(|answer| json!(answer))
                    .map_err(|error| error.to_string())
            }
            Ask::Account(OfAccount::Post { url, body }) => self.posts(url, body).await,
            Ask::Account(OfAccount::SendThreadsTo { to }) => self.sends_threads_to(to).await,
            Ask::Look(_) | Ask::List(_) | Ask::Say(_) => {
                Err("only a thread's panel can ask for that".to_owned())
            }
        }
    }
}

fn known_to_send_to(state: &shared::State, id: ExtensionId) -> Sent {
    let its = state.destinations.get(&id)?;
    Some(SendsTo {
        label: its.label.clone(),
        value: its.value.clone(),
    })
}

impl Shell {
    fn that_draws(&self, Of { id, part }: Of, cx: &App) -> Option<(Arc<Extension>, DrawnFor)> {
        let has_it = |it: &Arc<Extension>| match part {
            Part::Settings => it.is.settings,
            Part::Page => it.is.page_of_its_account().is_some(),
        };
        let its = |it: &Arc<Extension>| it.id == id.as_str() && has_it(it);
        let it = self.those_on(cx).into_iter().find(its)?;
        let index = &self.hub.read(cx).index;
        let signed_in = connectors::is_signed_in(index, id);
        let sends_to = known_to_send_to(&index.state, id);
        let sign_in = index.state.drawn_for(id).unwrap_or_default();
        let its_view = &self.fields.its_view;
        let sends_to = match its_view.of.is_some_and(|of| of.id == id) {
            true => its_view.sends_to(sends_to),
            false => sends_to,
        };
        let now = DrawnFor {
            by: DrawnBy {
                mark: it.mark.clone(),
                sign_in: sign_in.clone(),
            },
            its: InAccount {
                sign_in,
                account: Account {
                    signed_in,
                    user_id: None,
                },
                sends_to,
            },
        };
        Some((it, now))
    }

    fn what_is_here_of_an_account(&self, cx: &App) -> Option<Of> {
        let (id, part) = match self.at {
            At::ExtensionSettings(id) => (id, Part::Settings),
            At::Settings(Page::General) => (self.picks_where_threads_go(cx)?, Part::Settings),
            At::PageOfAccount(id) => (id, Part::Page),
            _ => return None,
        };
        Some(Of { id, part })
    }

    fn draws_settings_ahead(&self, cx: &mut Context<Self>) {
        let is_opening = self.fields.its_view.looking.is_none();
        let is_here = self.what_is_here_of_an_account(cx);
        let have_settings = self.those_on(cx).into_iter().filter(|it| it.is.settings);
        let ids: Vec<ExtensionId> = have_settings.filter_map(|it| it.id.parse().ok()).collect();
        for id in ids {
            let part = Part::Settings;
            let of = Of { id, part };
            if is_opening && is_here == Some(of) {
                continue;
            }
            let Some((it, now)) = self.that_draws(of, cx) else {
                continue;
            };
            self.hub.read(cx).board.brings(&InAnAccount {
                it,
                of,
                drawn_for: now,
                at: None,
            });
        }
    }

    pub fn its_view_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draws_settings_ahead(cx);
        let its = self.what_is_here_of_an_account(cx);
        let its = its.and_then(|of| Some((of, self.that_draws(of, cx)?.1)));
        if let (At::PageOfAccount(id), None) = (self.at, &its) {
            return self.leaves_a_page_thats_gone(Id::of(id.as_str()), window, cx);
        }
        if self.fields.its_view.starts_over_for(its.as_ref()) {
            self.fields.in_view.clear();
            if let At::PageOfAccount(_) = self.at {
                self.fields.scroll.set_offset(Point::default());
            }
        }
        let Some((of, now)) = its else { return };
        if self.fields.its_view.should_draw(&now) {
            self.draw_its_view(cx);
        }
        self.follows_its_view(of, cx);
    }

    fn draw_its_view(&mut self, cx: &mut Context<Self>) {
        let Some(of) = self.what_is_here_of_an_account(cx) else {
            return;
        };
        let Some((it, drawn_for)) = self.that_draws(of, cx) else {
            return;
        };
        let its = &mut self.fields.its_view;
        its.drawn_for = Some(drawn_for.clone());
        let next = InAnAccount {
            it,
            of,
            drawn_for,
            at: its.looking.clone(),
        };
        match &its.shown {
            Some(shown) if shown.of().key() == next.key() => {
                shown.asks_again();
                its.awaits();
            }
            _ => its.looks(self.hub.read(cx).board.shows(next)),
        }
        cx.notify();
    }

    fn follows_its_view(&mut self, of: Of, cx: &mut Context<Self>) {
        let its = &mut self.fields.its_view;
        let was_at = its.good.as_ref().map(|good| good.at.clone());
        if !its.follows() {
            return;
        }
        let is_at = its.good.as_ref().map(|good| good.at.clone());
        if of.part == Part::Page && was_at.is_some() && was_at != is_at {
            self.fields.scroll.set_offset(Point::default());
        }
        cx.notify();
    }

    fn is_still_in(
        &mut self,
        clicked: Option<&DrawnBy>,
        cx: &mut Context<Self>,
    ) -> Option<(ExtensionId, Arc<Extension>, DrawnFor)> {
        let of = self.what_is_here_of_an_account(cx);
        let its = of.and_then(|of| Some((of.id, self.that_draws(of, cx)?)));
        match its {
            Some((id, (it, now))) if clicked == Some(&now.by) => Some((id, it, now)),
            _ => {
                self.fields.its_view.has_ended();
                self.failed("Couldn't do that", "That changed meanwhile", cx);
                cx.notify();
                None
            }
        }
    }

    pub fn looks_in_its_view(
        &mut self,
        at: Option<Value>,
        clicked: Option<&DrawnBy>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_still_in(clicked, cx).is_some() {
            self.fields.its_view.opens(at.as_ref());
            self.waits_for_its_view(None, cx);
            self.look_in_its_view(at, window, cx);
        }
    }

    fn look_in_its_view(&mut self, at: Option<Value>, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.in_view.clear();
        self.fields.its_view.looking = at;
        self.draw_its_view(cx);
        self.its_view_changed(window, cx);
    }

    pub fn shows_as_picked(&mut self, key: &str, value: Option<Value>, cx: &mut Context<Self>) {
        let key = key.to_owned();
        self.waits_for_its_view(Some(Picked { key, value }), cx);
    }

    fn waits_for_its_view(&mut self, picked: Option<Picked>, cx: &mut Context<Self>) {
        let its = &mut self.fields.its_view;
        let picked = picked.or(its.picked.take());
        its.has_ended();
        its.picked = picked;
        its.slow = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(IS_SLOW).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.its_view.is_slow = true;
                cx.notify();
            });
        }));
    }

    pub fn act_in_its_settings(
        &mut self,
        action: &Value,
        clicked: Option<&DrawnBy>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, it, now)) = self.is_still_in(clicked, cx) else {
            return;
        };
        let Some(link) = self.link(cx) else {
            self.fields.its_view.has_ended();
            return;
        };
        let does = action["does"].as_str().unwrap_or_default().to_owned();
        let about = action.get("about").cloned();
        let before = known_to_send_to(&self.hub.read(cx).index.state, id);
        let mine = Rc::new(());
        let its = &mut self.fields.its_view;
        its.acting = Some(mine.clone());
        let was_drawing = std::mem::take(&mut its.is_awaited);
        let in_general = self.at == At::Settings(Page::General);
        let went_to = self.where_threads_went(cx);
        let asker = Arc::new(Asker::new(&link, id, now.by, in_general));
        let done = asker.did.clone();
        let did = link.run(async move {
            let answers = |ask| asker.clone().answer(ask);
            let its = asker.who_it_is(now.its.clone()).await.unwrap_or(now.its);
            Ok(it.click_in_settings(&its, does, about, answers).await)
        });
        self.ask_either(did, window, cx, move |shell, did, window, cx| {
            let its = &mut shell.fields.its_view;
            let is_here = its.acting.take_if(|now| Rc::ptr_eq(now, &mine)).is_some();
            let done = std::mem::take(&mut *done.lock().unwrap());
            let (may_have_changed, has_posted) =
                (done.may_have_changed_something(), done.post != Asked::No);
            let may_have_worked = done.may_have_worked().map(str::to_owned);
            let has_chosen = matches!(done.choice, Asked::Done | Asked::MayHaveWorked(_));
            let now = done.told.filter(|_| is_here);
            let picked_off = matches!(now, Some(None));
            if let Some(now) = now {
                its.told = Some(Told { before, now });
            }
            let did = did.flatten();
            if is_here {
                if did.is_err() {
                    its.has_ended();
                }
                if may_have_changed {
                    its.leaves_the_new_one();
                }
                if may_have_changed || did.is_ok() {
                    shell.fields.in_view.clear();
                }
                match did.is_ok() || has_posted || may_have_changed || was_drawing {
                    true => {
                        shell.draw_its_view(cx);
                        shell.fields.its_view.is_outdated_until_drawn();
                    }
                    false => shell.its_view_changed(window, cx),
                }
            }
            match (may_have_worked, did) {
                (Some(why), _) => shell.failed("That may have worked", &why, cx),
                (_, Err(why)) => shell.failed("Couldn't do that", &why, cx),
                (_, Ok(())) => {}
            }
            if has_chosen {
                shell.stops(|_: &SetExport| true, cx);
            }
            if picked_off && in_general {
                shell.threads_go_nowhere_now(went_to, window, cx);
            }
        });
        cx.notify();
    }

    fn drawn_of(&self, of: Of, cx: &mut Context<Self>) -> Option<Rendered> {
        self.that_draws(of, cx)?;
        let its = &self.fields.its_view;
        if let Some(shown) = &its.shown {
            drop(shown.now());
        }
        let view = its.good.as_ref().map(|good| good.view.clone());
        let row = match its.trouble.clone() {
            Some(trouble) => Some(self.couldnt_draw(trouble, view.is_none(), cx)),
            None if view.is_none() => {
                let row = Row::new("Loading").lead(ui::spinner(&look(cx)));
                Some(row.render(cx))
            }
            None => None,
        };
        let up = its.up();
        Some(Rendered { view, row, up })
    }

    pub(super) fn drawn_page(&self, id: ExtensionId, cx: &mut Context<Self>) -> Option<Rendered> {
        let part = Part::Page;
        self.drawn_of(Of { id, part }, cx)
    }

    pub fn render_its_view(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let part = Part::Settings;
        let Rendered { view, row, .. } = self.drawn_of(Of { id, part }, cx)?;
        let view = view.map(|view| self.render_view(&view, id.to_string(), window, cx));
        let row = row.map(|row| group([row]));
        let all = div().w_full().flex().flex_col().gap(px(12.));
        Some(all.children(view).children(row).into_any_element())
    }

    pub fn its_view_in_rows(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let part = Part::Settings;
        let Some(Rendered { view, row, .. }) = self.drawn_of(Of { id, part }, cx) else {
            return vec![];
        };
        let view = view.map(|view| self.render_view_in_rows(&view, id.to_string(), window, cx));
        view.into_iter().flatten().chain(row).collect()
    }

    fn couldnt_draw(
        &self,
        Trouble { why, at }: Trouble,
        is_all_there_is: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_trying = self.fields.its_view.is_awaited;
        let back = (is_all_there_is && at.is_some()).then(|| {
            ui::button("draw-first", "Back", Weight::Plain, cx).on_click(
                cx.listener(|shell, _, window, cx| shell.look_in_its_view(None, window, cx)),
            )
        });
        let again = ui::button("draw-again", "Try again", Weight::Plain, cx)
            .when(is_trying, |button| button.opacity(0.6))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if !shell.fields.its_view.is_awaited {
                    shell.look_in_its_view(at.clone(), window, cx);
                }
            }));
        Row::new("Couldn't load this")
            .detail(sentence(&why))
            .refused(true)
            .show_some(back)
            .control(again)
            .render(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::ErrorCode;
    use meh_proto::ui::Choice;
    use std::prelude::v1::test;

    fn drawn_for(signed_in: bool) -> DrawnFor {
        DrawnFor {
            by: DrawnBy {
                mark: String::new(),
                sign_in: String::new(),
            },
            its: InAccount {
                sign_in: String::new(),
                account: Account {
                    signed_in,
                    user_id: None,
                },
                sends_to: None,
            },
        }
    }

    fn text(says: &str) -> View {
        let text = says.to_owned();
        View::Text { text }
    }

    fn drawn(view: View) -> LastDrawn {
        let up = Value::Null;
        LastDrawn { view, up }
    }

    fn shows(says: &str, is: Fresh) -> Shows<LastDrawn> {
        let answer = drawn(text(says)).into();
        Shows::Here { answer, is }
    }

    fn failed() -> Fresh {
        Fresh::Failed("It answered 503.".to_owned())
    }

    #[test]
    fn an_error_keeps_the_last_good_view_and_the_way_back_to_it() {
        let mut its = ItsView {
            drawn_for: Some(drawn_for(true)),
            looking: Some(json!("acme")),
            ..ItsView::default()
        };
        its.drew(Ok(drawn(text("acme"))));
        its.looking = Some(json!("berlin"));
        its.drew(Err("it answered 503".to_owned()));
        assert_eq!(its.good.as_ref().unwrap().view, text("acme"));
        assert_eq!(its.looking, Some(json!("acme")));
        assert_eq!(its.trouble.as_ref().unwrap().at, Some(json!("berlin")));

        its.drawn_for = Some(drawn_for(false));
        its.drew(Err("it answered 503".to_owned()));
        assert!(its.good.is_none(), "it's no longer true");
        assert_eq!(its.looking, Some(json!("acme")));
    }

    #[test]
    fn what_was_drawn_last_shows_until_its_drawn_again() {
        let mut its = ItsView {
            drawn_for: Some(drawn_for(true)),
            is_awaited: true,
            ..ItsView::default()
        };
        assert!(its.takes(shows("acme", Fresh::Coming)));
        assert_eq!(its.view(), Some(&text("acme")));
        assert!(its.is_awaited && !its.waits(), "it may have changed since");
        assert!(its.takes(shows("acme", failed())));
        assert_eq!(its.view(), Some(&text("acme")));
        assert!(its.trouble.is_some() && !its.is_awaited);
        assert!(its.takes(shows("berlin", Fresh::Now)));
        assert_eq!(its.view(), Some(&text("berlin")));
        assert!(its.trouble.is_none());
    }

    #[test]
    fn whats_drawn_again_by_itself_keeps_the_step_its_at() {
        let mut its = ItsView {
            drawn_for: Some(drawn_for(true)),
            is_awaited: true,
            takes_a_step: true,
            looking: Some(json!("a model")),
            ..ItsView::default()
        };
        let first = shows("one", Fresh::Now);
        let same = first.here().cloned().unwrap();
        assert!(its.takes(first));
        let up = its.up();
        assert!(up.is_some());
        let is = Fresh::Now;
        assert!(!its.takes(Shows::Here { answer: same, is }), "nothing new");
        assert!(its.takes(shows("two", Fresh::Now)));
        assert_eq!((its.view(), its.up()), (Some(&text("two")), up));
    }

    #[test]
    fn a_view_that_lacks_what_may_come_later_isnt_kept() {
        let answered = |status, failed: Option<&str>| {
            Ok(AccountAnswer {
                status,
                json: Value::Null,
                requests: 1,
                failed: failed.map(str::to_owned),
            })
        };
        for (answer, may_be_there) in [
            (answered(200, None), false),
            (answered(403, None), false),
            (answered(429, None), true),
            (answered(503, None), true),
            (answered(0, Some("acme.dev took too long")), true),
            (Err(ClientError::Lost), true),
        ] {
            assert_eq!(may_be_there_later(&answer), may_be_there, "{answer:?}");
        }
    }

    #[test]
    fn nobody_sees_what_was_drawn_for_somebody_else() {
        let of = |part| Of {
            id: "acme".parse().unwrap(),
            part,
        };
        let danas = DrawnFor {
            by: DrawnBy {
                mark: "1".to_owned(),
                sign_in: "dana".to_owned(),
            },
            ..drawn_for(true)
        };
        let by = |mark: &str, sign_in: &str| DrawnFor {
            by: DrawnBy {
                mark: mark.to_owned(),
                sign_in: sign_in.to_owned(),
            },
            ..danas.clone()
        };
        let mut elsewhere = danas.clone();
        elsewhere.its.sends_to = Some(SendsTo {
            label: "acme/shop".to_owned(),
            value: Value::Null,
        });
        let signed_out = DrawnFor {
            by: by("1", "").by,
            ..drawn_for(false)
        };
        let shows = |part, was: &DrawnFor| ItsView {
            of: Some(of(part)),
            good: Some(Good {
                view: text("Dana's"),
                up: json!(90),
                at: Some(json!("a model")),
                is_a_step: true,
                drawn_for: was.clone(),
            }),
            drawn_for: Some(was.clone()),
            looking: Some(json!("a model")),
            is_awaited: true,
            ..ItsView::default()
        };
        for (now, on_a_page, in_settings) in [
            (danas.clone(), false, false),
            (by("1", "robin"), true, true),
            (signed_out.clone(), true, true),
            (by("2", "dana"), true, false),
            (elsewhere, true, false),
        ] {
            for (part, starts_over) in [(Part::Page, on_a_page), (Part::Settings, in_settings)] {
                let mut its = shows(part, &danas);
                let did = its.starts_over_for(Some(&(of(part), now.clone())));
                let what = (part, &now.by, &now.its);
                assert_eq!(did, starts_over, "{what:?}");
                let is_gone = its.good.is_none() && its.up().is_none();
                assert_eq!(is_gone, starts_over, "{what:?}");
                let looks_away = its.looking.is_none() && !its.is_awaited;
                assert_eq!(looks_away, starts_over, "{what:?}");
                if starts_over {
                    its.drew(Ok(drawn(text("Dana's"))));
                    assert!(its.good.is_none(), "it was asked for before: {what:?}");
                    assert!(its.should_draw(&now));
                }
            }
        }
        let mut its = shows(Part::Settings, &signed_out);
        let signs_in = Some((of(Part::Settings), danas));
        assert!(!its.starts_over_for(signs_in.as_ref()), "it was nobody's");
    }

    #[test]
    fn a_row_opens_a_step_and_a_choice_doesnt() {
        let mut its = ItsView {
            drawn_for: Some(drawn_for(true)),
            ..ItsView::default()
        };
        let looks = |its: &mut ItsView, at: Option<Value>, up: Value| {
            its.opens(at.as_ref());
            its.looking = at;
            let view = text("a page");
            its.drew(Ok(LastDrawn { view, up }));
            its.up()
        };
        assert_eq!(looks(&mut its, None, Value::Null), None);
        let picked = |value: Value| Picked {
            key: String::new(),
            value: Some(value),
        };
        its.picked = Some(picked(json!(90)));
        assert_eq!(looks(&mut its, Some(json!(90)), Value::Null), None);
        let row = Some(json!("a model"));
        assert_eq!(looks(&mut its, row, Value::Null), Some(Value::Null));
        its.picked = Some(picked(json!("another")));
        let another = Some(json!("another"));
        assert_eq!(looks(&mut its, another, Value::Null), Some(Value::Null));
        assert_eq!(looks(&mut its, Some(Value::Null), Value::Null), None);
        let under = looks(&mut its, None, json!(90));
        assert_eq!(under, Some(json!(90)));

        let chosen = Some(json!("a project"));
        let on_top = View::Pick {
            label: "Project".to_owned(),
            choices: vec![],
            chosen: chosen.clone(),
            does: None,
            none: None,
            create: None,
            detail: None,
        };
        its.opens(chosen.as_ref());
        its.looking = chosen;
        its.drew(Ok(drawn(View::Column {
            children: vec![on_top],
        })));
        assert_eq!(its.up(), None, "the same as picking it on top");
        looks(&mut its, None, json!(90));

        its.opens(Some(&json!("broken")));
        its.looking = Some(json!("broken"));
        let before = its.up();
        its.drew(Err("it answered 503".to_owned()));
        assert_eq!(its.up(), before, "it still shows what was there");
        assert_eq!(its.takes_a_step, its.good.as_ref().unwrap().is_a_step);
    }

    #[test]
    fn what_a_click_changed_cant_be_clicked_again_until_its_drawn() {
        let mut its = ItsView {
            drawn_for: Some(drawn_for(true)),
            is_awaited: true,
            ..ItsView::default()
        };
        assert!(!its.waits(), "drawing by itself keeps nobody waiting");
        its.is_outdated_until_drawn();
        assert!(its.waits());
        its.takes(shows("acme", Fresh::AsOf("As of 1 minute ago".to_owned())));
        assert!(its.waits(), "that's from before the click");
        its.drew(Err("it answered 503".to_owned()));
        assert!(its.waits(), "it still shows what was there before");
        its.drew(Ok(drawn(text("acme"))));
        assert!(!its.waits());
        its.is_outdated_until_drawn();
        assert!(!its.waits(), "nothing would end it");
    }

    #[test]
    fn what_couldnt_be_drawn_shows_once_it_can() {
        let now = drawn_for(true);
        let mut its = ItsView {
            drawn_for: Some(now.clone()),
            looking: Some(json!("its team")),
            is_awaited: true,
            ..ItsView::default()
        };
        assert!(its.takes(shows("its team", Fresh::Now)));
        its.looking = Some(json!("acme"));
        its.awaits();
        let why = "Can't reach atlas.".to_owned();
        assert!(its.takes(Shows::Not { why: why.clone() }));
        assert_eq!(its.looking, Some(json!("its team")));
        assert!(!its.takes(Shows::Not { why }), "it said so");
        assert!(!its.should_draw(&now), "the store tries again by itself");
        its.acting = Some(Rc::new(()));
        assert!(!its.takes(shows("acme", Fresh::Now)), "a click draws it");
        its.acting = None;
        assert!(its.takes(shows("acme", Fresh::Now)));
        assert_eq!(its.view(), Some(&text("acme")));
        assert_eq!(its.looking, Some(json!("acme")));
        assert!(its.trouble.is_none());
        assert!(its.should_draw(&drawn_for(false)));
    }

    fn refused() -> ClientError {
        ClientError::Refused {
            code: ErrorCode::Refused,
            message: "No".to_owned(),
        }
    }

    #[test]
    fn a_lost_answer_isnt_a_no() {
        let shop = Some(SendsTo {
            label: "acme/shop".to_owned(),
            value: Value::Null,
        });
        let mut did = Did::default();
        did.chose(shop.clone(), &Err(refused()));
        assert_eq!(did.may_have_worked(), None);
        assert!(!did.may_have_changed_something());

        did.chose(shop.clone(), &Ok(()));
        assert_eq!(did.told, Some(shop.clone()));
        did.chose(None, &Err(refused()));
        assert_eq!(did.told, Some(shop.clone()), "it still goes there");
        did.chose(None, &Err(ClientError::Lost));
        assert_eq!(did.told, None, "nobody knows");
        let lost = ClientError::Lost.to_string();
        assert_eq!(did.may_have_worked(), Some(lost.as_str()));
        assert!(did.may_have_changed_something());
    }

    #[test]
    fn a_choice_after_a_post_has_its_place_if_the_gateway_may_know_the_click() {
        let click = ClickId::made_at(1);
        let answered = |status| {
            Ok(Written::Answered {
                status,
                json: Value::Null,
            })
        };
        let lost = Ok(Written::MayHaveWorked {
            why: "acme.dev answered 502".to_owned(),
        });
        for (answer, place, post) in [
            (answered(201), Some(click), Asked::Done),
            (answered(409), Some(click), Asked::Refused),
            (
                lost,
                Some(click),
                Asked::MayHaveWorked("acme.dev answered 502".to_owned()),
            ),
            (
                Err(ClientError::Lost),
                Some(click),
                Asked::MayHaveWorked(ClientError::Lost.to_string()),
            ),
            (Err(refused()), None, Asked::Refused),
        ] {
            let mut did = Did::default();
            did.posted(click, &answer);
            assert_eq!((did.place, &did.post), (place, &post), "{answer:?}");
        }
    }

    #[test]
    fn once_a_new_one_is_made_its_back_where_it_was_picked() {
        let making = |at: &str| {
            let create = Choice {
                label: "New".to_owned(),
                value: json!("new"),
            };
            let its = View::Pick {
                label: at.to_owned(),
                choices: vec![],
                chosen: Some(json!("new")),
                does: None,
                none: None,
                create: Some(create),
                detail: None,
            };
            View::Column {
                children: vec![its],
            }
        };
        let mut its = ItsView {
            drawn_for: Some(drawn_for(true)),
            looking: Some(json!("acme")),
            ..ItsView::default()
        };
        its.drew(Ok(drawn(text("acme"))));
        for at in ["new", "its team"] {
            its.looking = Some(json!(at));
            its.drew(Ok(drawn(making(at))));
        }
        its.leaves_the_new_one();
        assert_eq!(its.looking, Some(json!("acme")));

        its.looking = Some(json!("new"));
        its.drew(Ok(drawn(making("new"))));
        its.looking = Some(json!("berlin"));
        its.drew(Ok(drawn(text("berlin"))));
        its.leaves_the_new_one();
        assert_eq!(its.looking, Some(json!("berlin")), "it was left before");
    }

    #[test]
    fn what_a_click_sent_counts_until_the_gateway_says_it_too() {
        let to = |label: &str| {
            Some(SendsTo {
                label: label.to_owned(),
                value: Value::Null,
            })
        };
        let its = ItsView {
            told: Some(Told {
                before: None,
                now: to("acme/shop"),
            }),
            ..ItsView::default()
        };
        assert_eq!(its.sends_to(None), to("acme/shop"));
        assert_eq!(its.sends_to(to("acme/shop")), to("acme/shop"));
        assert_eq!(its.sends_to(to("acme/desk")), to("acme/desk"));
    }
}
