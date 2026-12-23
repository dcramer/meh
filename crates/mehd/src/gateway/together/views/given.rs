use super::host::SignedIn;
use crate::gateway::{
    Result, View,
    components::{extensions, views::Now},
    shared::{access::Caller, account, api::where_it_runs},
};
use meh_extensions::{Account, InAccount, Project, SendsTo, Thread, ThreadInList};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        Scope,
        extensions::GetAccountUser,
        threads_below, threads_in,
        views::{GetPanels, Inside, PageOf, What, mark_of},
    },
};
use meh_proto::{
    extension::{ExtensionId, Package, scopes_in},
    id::{ProjectId, ThreadId},
    pr::PULL_REQUEST_PANEL,
    ui::TERMINAL_PANEL,
};
use serde_json::json;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Thread(ThreadId),
    Project(ProjectId),
    Account,
    Settings,
}

impl From<PageOf> for Of {
    fn from(of: PageOf) -> Self {
        match of {
            PageOf::Project { project } => Self::Project(project),
            PageOf::Account => Self::Account,
        }
    }
}

impl Of {
    pub fn inside(self) -> Inside {
        match self {
            Self::Thread(_) => Inside::Thread,
            Self::Project(_) => Inside::Project,
            Self::Account => Inside::Account,
            Self::Settings => Inside::Settings,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum About {
    Thread(Box<Thread>),
    Project(Project),
    Account(InAccount),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Given {
    pub id: String,
    pub from: String,
    pub about: About,
    pub listed: Vec<ThreadInList>,
    pub signed_in: Option<SignedIn>,
}

fn isnt_there(id: &str) -> Failure {
    let name = meh_proto::extension::name_of(id);
    Failure::new(FailureKind::Gone, format!("{name} shows nothing here"))
}

impl Given {
    pub fn now(view: &View, id: &str, of: Of) -> Result<Self> {
        let index = view.index();
        let state = &index.state;
        let from = state.who_answers(id, of.inside());
        let from = from.ok_or_else(|| isnt_there(id))?;
        let (about, listed) = match of {
            Of::Thread(thread) => {
                where_it_runs(view, thread)?;
                let its = Thread::known(thread, &index.threads[&thread], state);
                let below = threads_below(&index.threads, thread);
                (About::Thread(Box::new(its)), below)
            }
            Of::Project(project) => {
                let its = state.projects.get(&project);
                let its = its.ok_or_else(|| isnt_there(id))?;
                let name = its.name.clone();
                let its = Project { id: project, name };
                (About::Project(its), threads_in(index, project))
            }
            Of::Account | Of::Settings => (About::Account(in_account(view, id, of)?), vec![]),
        };
        let signed_in = match &about {
            About::Account(its) if its.account.signed_in => Some(SignedIn {
                extension: named(id)?,
                drawn_for: its.sign_in.clone(),
            }),
            _ => None,
        };
        let lists = state.extensions.get(id);
        let lists = lists.and_then(|kept| scopes_in(&kept.manifest).ok());
        let listed = match lists.is_some_and(|scopes| scopes.threads) {
            true => ThreadInList::those(listed, &index.threads),
            false => vec![],
        };
        Ok(Self {
            id: id.to_owned(),
            from,
            about,
            listed,
            signed_in,
        })
    }

    pub fn mark(&self) -> String {
        let about = match &self.about {
            About::Thread(its) => {
                json!([its, its.notes.get(&self.id), its.choices.get(&self.id)])
            }
            About::Project(its) => json!(its),
            About::Account(its) => json!(its),
        };
        mark_of(&(&self.from, about, &self.listed))
    }
}

pub const MEHS_OWN: [&str; 4] = [PULL_REQUEST_PANEL, TERMINAL_PANEL, "preview", "info"];

pub fn is_mehs(view: &View, panel: &str) -> bool {
    !view.index().state.extensions.contains_key(panel) && MEHS_OWN.contains(&panel)
}

pub struct Tabs {
    pub is_away: bool,
    pub has_mehs: bool,
    pub given: Vec<Given>,
    pub now: Now,
}

pub fn tabs(view: &View, caller: &Caller, asked: &GetPanels) -> Result<Tabs> {
    let thread = asked.thread;
    let is_away = !view.is_linked(where_it_runs(view, thread)?);
    let is_wanted = |id: &str| asked.only.as_deref().is_none_or(|only| only == id);
    let state = &view.index().state;
    let has_mehs = view.may(caller, Scope::Admin) && MEHS_OWN.into_iter().any(is_wanted);
    let all = state.views(&BTreeMap::new()).into_iter();
    let all = all.filter(|its| its.inside == Inside::Thread && is_wanted(&its.extension));
    let given = all.map(|its| Given::now(view, &its.extension, Of::Thread(thread)));
    let given: Vec<_> = given.collect::<Result<_>>()?;
    let marks: Vec<_> = given.iter().map(Given::mark).collect();
    let now = Now {
        given: mark_of(&(is_away, has_mehs, marks)),
        seq: has_mehs.then(|| seq(view, thread)),
    };
    Ok(Tabs {
        is_away,
        has_mehs,
        given,
        now,
    })
}

fn seq(view: &View, thread: ThreadId) -> u64 {
    let its = view.index().threads.get(&thread);
    its.map_or(0, |its| its.summary.seq)
}

pub fn now_of_mehs(view: &View, thread: ThreadId) -> Result<Now> {
    where_it_runs(view, thread)?;
    Ok(Now {
        given: String::new(),
        seq: Some(seq(view, thread)),
    })
}

pub fn now(view: &View, caller: &Caller, what: &What) -> Result<Now> {
    let (id, of) = match what {
        What::Panels(asked) => return Ok(tabs(view, caller, asked)?.now),
        What::Panel(its) if is_mehs(view, &its.panel) => return now_of_mehs(view, its.thread),
        What::Panel(its) => (&its.panel, Of::Thread(its.thread)),
        What::Page(its) => (&its.extension, its.of.into()),
    };
    let given = Given::now(view, id, of)?.mark();
    Ok(Now { given, seq: None })
}

fn named(id: &str) -> Result<ExtensionId> {
    let id = id.parse::<ExtensionId>();
    Ok(id.map_err(|_| Failure::from("that isn't an extension"))?)
}

fn in_account(view: &View, id: &str, of: Of) -> Result<InAccount> {
    let state = &view.index().state;
    let extension = named(id)?;
    let sign_in = state.drawn_for(extension);
    if sign_in.is_none() && of == Of::Account {
        return Err(account::refused("sign in first"));
    }
    let user_id = sign_in.clone().and_then(|drawn_for| {
        let asked = GetAccountUser {
            extension,
            drawn_for,
        };
        account::user(view, &asked).ok()?.user_id
    });
    let sends_to = state.destinations.get(&extension);
    let sends_to = sends_to.map(|to| SendsTo {
        label: to.label.clone(),
        value: to.value.clone(),
    });
    Ok(InAccount {
        account: Account {
            signed_in: sign_in.is_some(),
            user_id,
        },
        sign_in: sign_in.unwrap_or_default(),
        sends_to,
    })
}

pub fn package(view: &View, id: &str) -> Result<Package> {
    let package = extensions::package(view, id);
    Ok(package.ok_or_else(|| isnt_there(id))?)
}
