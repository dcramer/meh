mod config;
mod kit;
mod known;
mod strip;
mod together;
mod wall;

pub use kit::{
    Kit, Part, Ran, Sample,
    page::{PageState, render_sample},
    report::{Checked, checks},
};
use meh_link::api::views::PageFiles;
use meh_proto::{
    event::PullRequest,
    extension::{
        self, API, Brings, Notes, Ours, Package, PageSource, Program, Service, VIEW, VIEW_CODE,
        is_experimental, ours_in,
    },
    folder::Look,
    id::{ProjectId, ThreadId},
    thread::State,
    ui::{Around, Html, Search, View},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use strip::{MAIN, PAGE};
use together::together;
pub use wall::LONGEST_OF_ALL;
use wall::{Budget, Now, Ready, Wall};

const MOST_ASKED: usize = 1024;
const MOST_REQUESTS: u32 = 20;
const READS_WITHIN: Duration = Duration::from_secs(30);

type Behind = Mutex<Option<Kept>>;

struct Kept {
    of: Option<InAccount>,
    wall: Wall,
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    description: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Ask {
    Look(Look),
    List(List),
    Say(Say),
    Account(OfAccount),
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum OfAccount {
    Get {
        url: String,
        #[serde(skip)]
        most_requests: u32,
        #[serde(skip)]
        within_ms: u64,
    },
    SendThreadsTo {
        to: Option<Destination>,
    },
    Post {
        url: String,
        #[serde(default)]
        body: Value,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Destination {
    pub url: String,
    pub pointer: String,
    pub label: String,
    #[serde(default)]
    pub value: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum List {
    Threads,
    Subthreads,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThreadInList {
    pub id: ThreadId,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum Say {
    Send {
        text: String,
    },
    Start {
        title: String,
        text: String,
        #[serde(default)]
        keep: Value,
    },
    Keep {
        #[serde(default)]
        keep: Value,
    },
    Choose {
        #[serde(default)]
        choice: Value,
    },
}

impl Say {
    pub fn reaches_an_agent(&self) -> bool {
        matches!(self, Self::Send { .. } | Self::Start { .. })
    }
}

impl Ask {
    fn reaches_an_agent(&self) -> bool {
        matches!(self, Self::Say(say) if say.reaches_an_agent())
    }

    fn lacks(&self, is: &Ours) -> Option<&'static str> {
        let scopes = &is.scopes;
        let (has_it, named) = match self {
            Self::Look(look @ (Look::Changes | Look::Diff { .. })) => {
                (scopes.looks(look), "scopes.changes")
            }
            Self::Look(look) => (scopes.looks(look), "scopes.read"),
            Self::List(_) => (scopes.threads, "scopes.threads"),
            Self::Say(Say::Send { .. } | Say::Start { .. }) => (scopes.say, "scopes.say"),
            Self::Say(Say::Keep { .. } | Say::Choose { .. }) => return None,
            Self::Account(OfAccount::Get { .. }) => (is.account.is_some(), "account"),
            Self::Account(OfAccount::SendThreadsTo { .. }) => {
                (is.exports_threads(), "settings.exports")
            }
            Self::Account(OfAccount::Post { .. }) => (is.settings_write(), "settings.writes"),
        };
        (!has_it).then_some(named)
    }

    fn is_for(&self, call: &Call) -> bool {
        match self {
            Self::List(List::Threads) => matches!(call, Call::Page { .. }),
            Self::List(List::Subthreads) => {
                matches!(call, Call::Panel { .. } | Call::Click { .. })
            }
            Self::Look(_) => matches!(call, Call::Glance | Call::Panel { .. } | Call::Click { .. }),
            Self::Say(_) => call.is_clicked(),
            Self::Account(OfAccount::Get { .. }) => {
                matches!(call, Call::Settings { .. } | Call::PageOfAccount { .. })
            }
            Self::Account(OfAccount::SendThreadsTo { .. } | OfAccount::Post { .. }) => {
                matches!(call, Call::ClickInSettings { .. })
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Thread {
    pub id: ThreadId,
    pub title: String,
    pub project: String,
    pub is_chat: bool,
    pub pull_request: Option<PullRequest>,
    pub github: Option<GitHub>,
    #[serde(skip)]
    pub notes: Notes,
    #[serde(skip)]
    pub choices: Notes,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct InAccount {
    #[serde(skip)]
    pub sign_in: String,
    pub account: Account,
    pub sends_to: Option<SendsTo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Account {
    pub signed_in: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SendsTo {
    pub label: String,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GitHub {
    pub repository: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "call", rename_all = "snake_case")]
enum Call {
    Glance,
    Panel {
        at: Value,
    },
    Page {
        at: Value,
    },
    PageOfAccount {
        at: Value,
    },
    Click {
        does: String,
        about: Value,
    },
    Settings {
        #[serde(skip_serializing_if = "Option::is_none")]
        at: Option<Value>,
    },
    ClickInSettings {
        does: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        about: Option<Value>,
    },
}

impl Call {
    fn is_clicked(&self) -> bool {
        matches!(self, Self::Click { .. })
    }
}

#[derive(Deserialize)]
pub struct Action {
    pub does: String,
    #[serde(default)]
    pub about: Option<Value>,
}

impl Action {
    pub fn of(its: Value) -> Result<Self, String> {
        serde_json::from_value(its).map_err(|_| "that button does nothing".to_owned())
    }
}

#[derive(Deserialize)]
struct Got {
    #[serde(default)]
    requests: u32,
    #[serde(default)]
    failed: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glance {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub says: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub more: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<(u32, u32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<u32>,
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Drawn {
    #[serde(flatten)]
    pub view: View,
    #[serde(flatten)]
    pub around: Around,
}

#[derive(Serialize)]
struct Asked<'a> {
    #[serde(flatten)]
    call: &'a Call,
    #[serde(flatten)]
    of: Of<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Of<'a> {
    Thread(Its<'a>),
    Project(&'a Project),
    Account(&'a InAccount),
}

#[derive(Serialize)]
struct Its<'a> {
    #[serde(flatten)]
    thread: &'a Thread,
    kept: Option<&'a Value>,
    chosen: Option<&'a Value>,
}

#[derive(Default)]
struct SoFar {
    asked: usize,
    requests: u32,
    has_read_for: Duration,
    has_told_an_agent: bool,
    has_posted: bool,
}

impl SoFar {
    fn may_still_read(&mut self, at: u32, at_once: u32) -> Result<(u32, u64), String> {
        let requests = MOST_REQUESTS.saturating_sub(self.requests);
        if at >= requests {
            return Err(format!("it can ask {MOST_REQUESTS} times for each drawing"));
        }
        let most_requests = (requests / at_once).max(1);
        let left = READS_WITHIN.saturating_sub(self.has_read_for).as_millis();
        if left == 0 {
            let most = READS_WITHIN.as_secs();
            return Err(format!("it can read for {most} seconds for each drawing"));
        }
        Ok((most_requests, u64::try_from(left).unwrap_or(u64::MAX)))
    }

    fn has_read(&mut self, got: Result<Value, String>) -> Result<Value, String> {
        let read = got.and_then(|got| {
            let its = Got::deserialize(&got).map_err(|error| error.to_string())?;
            Ok((got, its))
        });
        let requests = read.as_ref().map_or(0, |(_, its)| its.requests);
        self.requests += requests.max(1);
        let (got, its) = read?;
        its.failed.map_or(Ok(got), Err)
    }
}

pub struct Extension {
    pub id: String,
    pub about: String,
    pub is: Ours,
    pub mark: String,
    pub program: Option<Program>,
    pub service: Option<Service>,
    pub brings: Brings,
    pub is_experimental: bool,
    pub is_tried: bool,
    code: String,
    html: Option<PageSource>,
    ready: Option<Ready>,
    wall: Behind,
    settings_wall: Behind,
    page_of_account_wall: Behind,
}

impl Extension {
    pub fn read(package: &Package) -> Result<Self, String> {
        let it: Manifest = serde_json::from_str(&package.manifest)
            .map_err(|error| format!("plugin.json can't be read: {error}"))?;
        let is = ours_in(&package.manifest)?;
        if is.api > API {
            return Err("it's made for a newer meh".to_owned());
        }
        Ok(Self {
            id: it.name,
            about: it.description,
            is,
            mark: package.mark(),
            program: package.program()?,
            service: package.service()?,
            brings: package.brings(),
            is_experimental: is_experimental(&package.manifest),
            is_tried: false,
            code: strip::without_types(&package.code, MAIN)?,
            html: package.view.clone(),
            ready: None,
            wall: Behind::default(),
            settings_wall: Behind::default(),
            page_of_account_wall: Behind::default(),
        })
    }

    pub fn kept(id: &str, package: &Package) -> Result<Self, String> {
        let id = id.to_owned();
        Ok(Self {
            id,
            ..Self::own(package)?
        })
    }

    pub fn own(package: &Package) -> Result<Self, String> {
        let it = Self::read(package)?;
        if !extension::is_name(&it.id) {
            return Err(
                "plugin.json: name can only have lowercase letters, digits and hyphens".to_owned(),
            );
        }
        let (panel, page) = (it.is.panel.as_ref(), it.is.page.as_ref());
        let all = [
            ("panel", panel.map(|its| &its.named.name)),
            ("page", page.map(|its| &its.named.name)),
            (
                "screens",
                it.is.server.screens.as_ref().map(|its| &its.name),
            ),
        ];
        let is_unnamed = |name: &String| name.trim().is_empty();
        if let Some((what, _)) = all.iter().find(|(_, name)| name.is_some_and(is_unnamed)) {
            return Err(format!("plugin.json: {what} needs a name"));
        }
        if it.brings.is_nothing() && it.is.account.is_none() {
            return Err(
                "plugin.json: it needs a panel, a page, settings, screens or a server".to_owned(),
            );
        }
        if it.is.shown_as().name.trim().is_empty() {
            return Err("plugin.json: it needs a name in tools.meh".to_owned());
        }
        if it.is.server.screens.is_some() && it.program.is_none() {
            return Err("plugin.json: screens needs a server in mcp.json".to_owned());
        }
        Ok(Self {
            id: extension::own_id(&it.id),
            ..it
        })
    }

    pub fn tried(package: &Package) -> Result<Self, String> {
        package.can_be_yours()?;
        let it = Self::own(package)?;
        it.page_files()?;
        Ok(Self {
            is_tried: true,
            ..it
        })
    }

    pub fn page_files(&self) -> Result<Option<PageFiles>, String> {
        let Some(PageSource { html, code }) = &self.html else {
            return Ok(None);
        };
        Ok(Some(PageFiles {
            html: html.clone(),
            code: strip::without_types(code, PAGE)?.into(),
        }))
    }

    pub fn has_each_part(&self) -> Result<(), String> {
        self.has_parts(&self.is.drawn_parts())
    }

    fn has_parts(&self, parts: &[&str]) -> Result<(), String> {
        if parts.is_empty() {
            return Ok(());
        }
        match self
            .wall()?
            .call(&json!({"call": "check", "parts": parts}))?
        {
            Now::Failed(why) => Err(why),
            Now::Said(_) | Now::Asks(_) => Ok(()),
        }
    }

    fn wall(&self) -> Result<Wall, String> {
        match &self.ready {
            Some(ready) => ready.starts(),
            None => self.loads(None),
        }
    }

    fn loads(&self, budget: Option<Arc<Budget>>) -> Result<Wall, String> {
        Wall::around(&self.code, self.is.is_in_the_old_shape(), budget)
    }

    fn forgets(&self) {
        for behind in [&self.wall, &self.settings_wall, &self.page_of_account_wall] {
            behind.lock().unwrap().take();
        }
    }

    pub fn has_tab(&self) -> bool {
        self.is.panel.is_some() || self.is_tried
    }

    pub fn is_only_a_page(&self) -> bool {
        self.is.panel.is_none() && self.is.page_of_a_project().is_some()
    }

    pub async fn glance<F>(
        &self,
        thread: &Thread,
        host: impl Fn(Ask) -> F,
    ) -> Result<Option<Glance>, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.panel.is_none() {
            return Ok(None);
        }
        let of = Of::Thread(self.its(thread));
        shown(&self.run(of, &Call::Glance, host).await?)
    }

    pub async fn panel<F>(
        &self,
        thread: &Thread,
        at: Value,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.panel.is_none() {
            let (title, text) = match self.is.page_of_its_account() {
                Some(_) => ("It has a page", "It's drawn once you keep it and sign in."),
                None => ("Nothing open yet", "What it opens gets a panel of its own."),
            };
            return Ok(Drawn {
                view: View::nothing_since(title, text),
                around: Around::default(),
            });
        }
        let of = Of::Thread(self.its(thread));
        let drew = self.draw(of, &Call::Panel { at }, host).await;
        Ok(drew?.drawn)
    }

    pub async fn click<F>(
        &self,
        thread: &Thread,
        (does, about): (String, Value),
        host: impl Fn(Ask) -> F,
    ) -> Result<(), String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.panel.is_none() {
            return Err("it has no panel".to_owned());
        }
        let of = Of::Thread(self.its(thread));
        let ran = self.run(of, &Call::Click { does, about }, host).await;
        ran.map(drop)
    }

    pub async fn page<F>(
        &self,
        project: &Project,
        at: Value,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let of = Of::Project(project);
        let drew = self.draw(of, &Call::Page { at }, host).await;
        Ok(drew?.drawn)
    }

    pub async fn page_of_account<F>(
        &self,
        its: &InAccount,
        at: Value,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let of = Of::Account(its);
        let drew = self.draw(of, &Call::PageOfAccount { at }, host).await;
        Ok(drew?.drawn)
    }

    pub async fn settings<F>(
        &self,
        its: &InAccount,
        at: Option<Value>,
        host: impl Fn(Ask) -> F,
    ) -> Result<View, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let of = Of::Account(its);
        let drew = self.draw(of, &Call::Settings { at }, host).await;
        Ok(drew?.drawn.view)
    }

    pub async fn click_in_settings<F>(
        &self,
        its: &InAccount,
        does: String,
        about: Option<Value>,
        host: impl Fn(Ask) -> F,
    ) -> Result<(), String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        self.has_settings()?;
        let call = Call::ClickInSettings { does, about };
        self.run(Of::Account(its), &call, host).await.map(drop)
    }

    fn has_settings(&self) -> Result<(), String> {
        match self.is.settings.is_some() && !self.is_tried {
            true => Ok(()),
            false => Err("it has no settings".to_owned()),
        }
    }

    fn wall_for(&self, call: &Call) -> &Behind {
        match call {
            Call::Settings { .. } | Call::ClickInSettings { .. } => &self.settings_wall,
            Call::PageOfAccount { .. } => &self.page_of_account_wall,
            Call::Glance | Call::Panel { .. } | Call::Page { .. } | Call::Click { .. } => {
                &self.wall
            }
        }
    }

    fn has_it(&self, call: &Call) -> Result<(), String> {
        let why = match call {
            Call::Page { .. } if self.is.page_of_a_project().is_none() => {
                "it has no page of a project"
            }
            Call::PageOfAccount { .. }
                if self.is_tried || self.is.page_of_its_account().is_none() =>
            {
                "it has no page of an account"
            }
            Call::Settings { .. } => return self.has_settings(),
            Call::Panel { .. } if self.is.panel.is_none() => "it has no panel",
            _ => return Ok(()),
        };
        Err(why.to_owned())
    }

    async fn draw<F>(
        &self,
        of: Of<'_>,
        call: &Call,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drew, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        self.has_it(call)?;
        let said = self.run(of, call, host).await?;
        let drawn: Drawn = shown(&said)?;
        self.may_be_drawn(call, &drawn)?;
        Ok(Drew { said, drawn })
    }

    fn may_be_drawn(&self, call: &Call, drawn: &Drawn) -> Result<(), String> {
        let is_panel = matches!(call, Call::Panel { .. });
        let is_new = drawn.around.search.is_some() || !drawn.around.trail.is_empty();
        let files = drawn.view.files();
        if drawn.view.is_only_for_meh() {
            return Err("an extension can't open a page or a terminal".to_owned());
        }
        if let Some(why) = drawn.view.mistake() {
            return Err(why.to_owned());
        }
        if !files.is_empty() && !is_panel {
            return Err("only a panel can have ui.file, or code that saves".to_owned());
        }
        self.is.may_show(&files)?;
        if is_new && !is_panel {
            return Err("only a panel can have ui.search, or a trail. To find rows that are there, give ui.rows a find".to_owned());
        }
        let search = drawn.around.search.as_ref();
        if let Some(why) = search.and_then(Search::mistake) {
            return Err(why.to_owned());
        }
        self.is.may_draw(&drawn.around)?;
        let is_page = matches!(call, Call::Page { .. } | Call::PageOfAccount { .. });
        if is_page && drawn.view.has_actions() {
            return Err("a page can't have buttons with an action, only a panel can".to_owned());
        }
        if let Some(its) = drawn.view.html() {
            self.check_html(call, its, &drawn.around)?;
        }
        if matches!(call, Call::PageOfAccount { .. }) && drawn.view.has_a_graph() {
            return Err("a page of an account can't have a graph".to_owned());
        }
        Ok(())
    }

    fn check_html(&self, call: &Call, its: &Html, around: &Around) -> Result<(), String> {
        self.is.check_html_scope("ui.html")?;
        if self.html.is_none() {
            return Err(format!("ui.html needs {VIEW} and {VIEW_CODE}"));
        }
        if around.search.is_some() {
            return Err("a page with ui.html draws its own search".to_owned());
        }
        let has_threads = its.threads.is_some();
        match call {
            Call::Settings { .. } => {
                return Err("ui.html is for a panel or a page, not for settings".to_owned());
            }
            Call::PageOfAccount { .. } if has_threads => {
                return Err("a page of an account can't have threads".to_owned());
            }
            Call::PageOfAccount { .. } => return Ok(()),
            _ => {}
        }
        if has_threads && !self.is.scopes.thread_activity {
            return Err("threads in ui.html need \"thread_activity\": true in scopes".to_owned());
        }
        match its.text.trim().is_empty() {
            true => {
                Err("ui.html needs text here: it's all that an agent reads of the page".to_owned())
            }
            false => Ok(()),
        }
    }

    fn its<'a>(&self, thread: &'a Thread) -> Its<'a> {
        Its {
            thread,
            kept: thread.notes.get(&self.id),
            chosen: thread.choices.get(&self.id),
        }
    }

    async fn run<F>(
        &self,
        of: Of<'_>,
        call: &Call,
        host: impl Fn(Ask) -> F,
    ) -> Result<String, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let behind = self.wall_for(call);
        let account = match of {
            Of::Account(its) => Some(its.clone()),
            Of::Thread(_) | Of::Project(_) => None,
        };
        let ready = behind.lock().unwrap().take();
        let mut wall = match ready.filter(|kept| kept.of == account) {
            Some(kept) => kept.wall,
            None => self.wall()?,
        };
        let keep = |wall| *behind.lock().unwrap() = Some(Kept { of: account, wall });
        let asked = Asked { call, of };
        let mut now = wall.call(&asked)?;
        let mut so_far = SoFar::default();
        loop {
            let asks = match now {
                Now::Said(words) => {
                    keep(wall);
                    return Ok(words);
                }
                Now::Failed(why) => {
                    keep(wall);
                    return Err(why);
                }
                Now::Asks(asks) if asks.is_empty() => {
                    return Err("It never finished.".to_owned());
                }
                Now::Asks(asks) => asks,
            };
            so_far.asked += asks.len();
            if so_far.asked > MOST_ASKED {
                return Err("It asked for too much, so meh stopped it.".to_owned());
            }
            let answers = self.answers(call, &asks, &mut so_far, &host).await;
            now = wall.answers(asks.iter().map(|ask| ask.id).zip(answers))?;
        }
    }

    async fn answers<F>(
        &self,
        call: &Call,
        asks: &[wall::Asked],
        so_far: &mut SoFar,
        host: &impl Fn(Ask) -> F,
    ) -> Vec<Result<Value, String>>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let may = asks
            .iter()
            .map(|ask| self.may_ask(call, &ask.words, so_far));
        let mut may: Vec<_> = may.collect();
        let is_read = |ask: &&mut Ask| matches!(ask, Ask::Account(OfAccount::Get { .. }));
        let reads = may.iter_mut().flatten().filter(is_read).count() as u32;
        if reads == 0 {
            let mut answers = vec![];
            for ask in may {
                answers.push(match ask {
                    Ok(ask) => host(ask).await,
                    Err(why) => Err(why),
                });
            }
            return answers;
        }
        let mut at = 0;
        for may in &mut may {
            let Ok(Ask::Account(OfAccount::Get {
                most_requests,
                within_ms,
                ..
            })) = may
            else {
                continue;
            };
            match so_far.may_still_read(at, reads) {
                Ok(left) => (*most_requests, *within_ms) = left,
                Err(why) => *may = Err(why),
            }
            at += 1;
        }
        let going = may.into_iter().map(async |ask| Ok(host(ask?).await));
        let began = Instant::now();
        let got = together(going).await.into_iter();
        so_far.has_read_for += began.elapsed();
        got.map(|got: Result<_, String>| so_far.has_read(got?))
            .collect()
    }

    fn may_ask(&self, call: &Call, words: &str, so_far: &mut SoFar) -> Result<Ask, String> {
        let ask: Ask = serde_json::from_str(words).map_err(|_| "this meh can't do that")?;
        if let Some(named) = ask.lacks(&self.is) {
            return Err(format!(
                "{} didn't say in plugin.json that it does that: {named}",
                self.id
            ));
        }
        if !ask.is_for(call) {
            return Err(match ask {
                Ask::Say(_) => "only a click can do that".to_owned(),
                _ => "it can't ask for that here".to_owned(),
            });
        }
        if ask.reaches_an_agent() && std::mem::replace(&mut so_far.has_told_an_agent, true) {
            return Err("a click can send one message, or start one thread".to_owned());
        }
        let posts = matches!(ask, Ask::Account(OfAccount::Post { .. }));
        if posts && std::mem::replace(&mut so_far.has_posted, true) {
            return Err("a click can post once".to_owned());
        }
        Ok(ask)
    }
}

struct Drew {
    said: String,
    drawn: Drawn,
}

fn shown<T: DeserializeOwned>(said: &str) -> Result<T, String> {
    serde_json::from_str(said).map_err(|error| format!("meh can't show what it returned: {error}"))
}

#[cfg(test)]
mod api;
#[cfg(test)]
mod contract;
#[cfg(all(test, has_the_older_engine))]
mod older;
#[cfg(test)]
mod schemas;
#[cfg(test)]
mod tests;
