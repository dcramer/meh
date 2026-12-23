use super::host::SignedIn;
use crate::gateway::{
    Result, View,
    components::extensions,
    shared::{account, api::where_it_runs},
};
use meh_extensions::{Account, Extension, InAccount, Project, SendsTo, Thread, ThreadInList};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        extensions::GetAccountUser,
        threads_below, threads_in,
        views::{Inside, PageOf, mark_of},
    },
};
use meh_proto::{
    extension::{ExtensionId, Package},
    id::{ProjectId, ThreadId},
};
use serde_json::json;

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
        let listed = ThreadInList::those(listed, &index.threads);
        Ok(Self {
            id: id.to_owned(),
            from,
            about,
            listed,
            signed_in,
        })
    }

    pub fn mark(&self, it: &Extension) -> String {
        let listed = it.is.scopes.threads.then_some(&self.listed);
        let about = match &self.about {
            About::Thread(its) => {
                json!([its, its.notes.get(&self.id), its.choices.get(&self.id)])
            }
            About::Project(its) => json!(its),
            About::Account(its) => json!(its),
        };
        mark_of(&(&self.from, about, listed))
    }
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
