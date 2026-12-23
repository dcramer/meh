use super::{
    given::{About, Given, Of, is_mehs, now_of_mehs, package, tabs},
    host::{Clicks, Host, Trail, is_lost},
};
use crate::gateway::{
    Gateway, Result,
    components::views::{self, Now, RestsOn, Turn, Turns},
    shared::{
        access::Caller,
        account::refused,
        api::{tells, where_it_runs},
    },
};
use meh_extensions::{Call, Drawn, Extension, Glance as Said};
use meh_link::{
    answer::read,
    api::{
        Scope, for_thread, order,
        views::{GetPanels, LookAtPage, LookAtPanel, LookAtSettings, Looked, Panels, Saw, mark_of},
    },
    shared::State,
};
use meh_proto::{
    folder::Watched,
    id::ThreadId,
    pr::PULL_REQUEST_PANEL,
    ui::{Glance, TERMINAL_PANEL, Tab, View},
};
use serde::Serialize;
use serde_json::Value;
use std::{future::Future, sync::Mutex, time::Duration};
use tokio::{runtime::Handle, sync::oneshot, time::timeout};

const LONGEST: Duration = Duration::from_secs(30);
const ORDER: [&str; 5] = [
    "changes",
    PULL_REQUEST_PANEL,
    TERMINAL_PANEL,
    "preview",
    "files",
];

pub fn turns(gateway: &Gateway) -> Turns {
    gateway.with(|core| core.view().mine::<views::State>().turns.clone())
}

pub async fn in_turn<T, F>(
    turn: Option<Turn>,
    work: impl FnOnce() -> F + Send + 'static,
) -> Result<T>
where
    T: Send + 'static,
    F: Future<Output = Result<T>>,
{
    let turn = turn.ok_or_else(|| refused("meh is stopping"))?;
    let (wanted, no_longer) = oneshot::channel::<()>();
    let here = Handle::current();
    let works = meh_telemetry::blocking(move || {
        let _turn = turn;
        here.block_on(async {
            tokio::select! {
                done = timeout(LONGEST, work()) => {
                    done.unwrap_or_else(|_| Err(refused("it took too long, so meh stopped it")))
                }
                _ = no_longer => Err(refused("nobody waits for it any more")),
            }
        })
    });
    let done = works.await;
    drop(wanted);
    done.map_err(|error| refused(error.to_string()))?
}

struct Ran<T> {
    said: std::result::Result<T, String>,
    trail: Trail,
}

pub struct Runs {
    pub it: Extension,
    pub given: Given,
    pub host: Host,
}

impl Runs {
    pub fn loads(gateway: Gateway, caller: Caller, given: Given, clicks: Clicks) -> Result<Self> {
        let package = gateway.with(|core| package(&core.view(), &given.id))?;
        let it = Extension::kept(&given.id, &package).map_err(refused)?;
        let thread = match &given.about {
            About::Thread(its) => Some(its.id),
            About::Project(_) | About::Account(_) => None,
        };
        let host = Host {
            gateway,
            caller,
            thread,
            listed: given.listed.clone(),
            signed_in: given.signed_in.clone(),
            trail: Mutex::default(),
            clicks,
        };
        Ok(Self { it, given, host })
    }

    pub fn left(&self) -> Result<Trail> {
        let mut trail = self.host.left();
        trail.lost.take().map_or(Ok(trail), Err)
    }

    async fn draws(&self, of: Of, at: Option<Value>) -> Result<Ran<Drawn>> {
        let answers = |ask| self.host.answer(ask);
        let from_the_start = || at.clone().unwrap_or_default();
        let said = match &self.given.about {
            About::Thread(its) => {
                let call = Call::Panel {
                    at: from_the_start(),
                };
                self.it.panel(its, &call, answers).await
            }
            About::Project(its) => self.it.page(its, from_the_start(), answers).await,
            About::Account(its) if of == Of::Account => {
                self.it
                    .page_of_account(its, from_the_start(), answers)
                    .await
            }
            About::Account(its) => {
                let view = self.it.settings(its, at, answers).await;
                let up = Value::Null;
                view.map(|view| Drawn { view, up })
            }
        };
        let trail = self.left()?;
        let said = match trail.is_gone {
            true => Ok(Drawn {
                view: View::no_folder(),
                up: Value::Null,
            }),
            false => said,
        };
        Ok(Ran { said, trail })
    }

    async fn glances(&self) -> Result<Ran<Option<Said>>> {
        let About::Thread(its) = &self.given.about else {
            return Err(refused("only a panel has a line in the overview"));
        };
        let said = self.it.glance(its, |ask| self.host.answer(ask)).await;
        let trail = self.left()?;
        Ok(Ran { said, trail })
    }
}

pub fn is_still_from(state: &State, given: &Given, of: Of) -> bool {
    state.who_answers(&given.id, of.inside()).as_ref() == Some(&given.from)
}

async fn looks(
    gateway: Gateway,
    caller: Caller,
    asked: impl Serialize + Send + 'static,
    id: String,
    of: Of,
    at: Option<Value>,
) -> Result<Looked> {
    let given = gateway.with(|core| Given::now(&core.view(), &id, of))?;
    let its = (gateway.clone(), given.clone());
    let work = move || async move {
        let runs = Runs::loads(its.0, caller, its.1, Clicks::None)?;
        let Ran { said, trail } = runs.draws(of, at).await?;
        let given = runs.given.mark();
        let as_of = mark_of(&(asked, &given, &trail.watched, trail.read));
        let rests_on = RestsOn {
            now: Now { given, seq: None },
            watched: trail.watched,
        };
        Ok((said, rests_on, as_of))
    };
    let turn = turns(&gateway).for_a_look().await;
    let (said, rests_on, as_of) = in_turn(turn, work).await?;
    gateway.with(|core| {
        let mut view = core.view();
        if !is_still_from(&view.index().state, &given, of) {
            return Err(refused("that changed meanwhile. Look again"));
        }
        views::knows(&mut view, &as_of, rests_on);
        Ok(())
    })?;
    let (is, up) = match said {
        Ok(Drawn { view, up }) => (Saw::View(Box::new(view)), (!up.is_null()).then_some(up)),
        Err(why) => (Saw::Failed(why), None),
    };
    Ok(Looked {
        is,
        up,
        from: given.from,
        as_of,
    })
}

pub fn is_mehs_own(gateway: &Gateway, caller: &Caller, panel: &str) -> Result<bool> {
    gateway.with(|core| {
        let view = core.view();
        if !is_mehs(&view, panel) {
            return Ok(false);
        }
        match view.may(caller, Scope::Admin) {
            true => Ok(true),
            false => Err(refused(
                "a phone can't open that yet. Open it in the desktop app",
            )),
        }
    })
}

async fn looks_at_mehs(
    gateway: &Gateway,
    caller: &Caller,
    thread: ThreadId,
    panel: String,
) -> Result<Looked> {
    if panel == TERMINAL_PANEL {
        return Err(refused("looking at a terminal would start one"));
    }
    let action = Value::Null;
    let asked = for_thread::Panel {
        panel: panel.clone(),
        action,
    };
    let what = order::Thread::new(thread, asked);
    let (device, now) = gateway.with(|core| {
        let view = core.view();
        Result::Ok((where_it_runs(&view, thread)?, now_of_mehs(&view, thread)?))
    })?;
    let told = tells(gateway, caller, device, what.into(), LONGEST).await?;
    let view = read::<for_thread::Panel>(told)?.view;
    let as_of = mark_of(&(thread, panel, &view));
    let rests_on = RestsOn {
        now,
        watched: vec![],
    };
    gateway.with(|core| views::knows(&mut core.view(), &as_of, rests_on));
    Ok(Looked {
        as_of,
        is: Saw::View(Box::new(view)),
        up: None,
        from: String::new(),
    })
}

pub async fn look_at_panel(gateway: Gateway, caller: Caller, asked: LookAtPanel) -> Result<Looked> {
    let LookAtPanel { thread, panel, at } = asked.clone();
    if is_mehs_own(&gateway, &caller, &panel)? {
        return looks_at_mehs(&gateway, &caller, thread, panel).await;
    }
    looks(gateway, caller, asked, panel, Of::Thread(thread), at).await
}

pub async fn look_at_page(gateway: Gateway, caller: Caller, asked: LookAtPage) -> Result<Looked> {
    let LookAtPage { extension, of, at } = asked.clone();
    looks(gateway, caller, asked, extension, of.into(), at).await
}

pub async fn look_at_settings(
    gateway: Gateway,
    caller: Caller,
    asked: LookAtSettings,
) -> Result<Looked> {
    let (id, at) = (asked.extension.as_str().to_owned(), asked.at.clone());
    looks(gateway, caller, asked, id, Of::Settings, at).await
}

struct Glanced {
    tab: Tab,
    watched: Vec<Watched>,
}

async fn glances_at(gateway: Gateway, caller: Caller, given: Given) -> Result<Glanced> {
    let runs = Runs::loads(gateway, caller, given, Clicks::None)?;
    let Ran { said, trail } = runs.glances().await?;
    let glance = said.unwrap_or_else(|why| {
        tracing::warn!(meh.panel = runs.given.id, "couldn't glance: {why}");
        None
    });
    let its = runs.it.is.tab();
    let tab = Tab {
        id: runs.given.id.clone(),
        name: its.name.clone(),
        icon: its.icon.clone(),
        badge: glance.as_ref().and_then(|glance| glance.badge),
        glance: glance.map(|it| Glance {
            says: it.says,
            more: it.more,
            counts: it.counts,
            failed: it.failed,
        }),
        ..Tab::default()
    };
    let watched = trail.watched;
    Ok(Glanced { tab, watched })
}

async fn mehs_tabs(gateway: &Gateway, caller: &Caller, asked: &GetPanels) -> Result<Vec<Tab>> {
    let device = gateway.with(|core| where_it_runs(&core.view(), asked.thread))?;
    let what = order::Thread::new(asked.thread, for_thread::Panels {}).into();
    let told = tells(gateway, caller, device, what, LONGEST).await?;
    let mut tabs = read::<for_thread::Panels>(told)?;
    tabs.retain(|tab| asked.only.as_ref().is_none_or(|only| *only == tab.id));
    Ok(tabs)
}

pub async fn get_panels(gateway: Gateway, caller: Caller, asked: GetPanels) -> Result<Panels> {
    let its = gateway.with(|core| tabs(&core.view(), &caller, &asked))?;
    if its.is_away {
        let as_of = mark_of(&(&asked, &its.now.given));
        let (now, watched) = (its.now, vec![]);
        gateway.with(|core| views::knows(&mut core.view(), &as_of, RestsOn { now, watched }));
        return Ok(Panels {
            tabs: vec![],
            is_away: true,
            as_of,
        });
    }
    let mut tabs = match its.has_mehs {
        true => mehs_tabs(&gateway, &caller, &asked).await?,
        false => vec![],
    };
    let runs = (gateway.clone(), caller);
    let work = move || async move {
        let mut all = vec![];
        for given in its.given {
            let id = given.id.clone();
            match glances_at(runs.0.clone(), runs.1.clone(), given).await {
                Ok(glanced) => all.push(glanced),
                Err(error) if is_lost(&error) => return Err(error),
                Err(error) => tracing::warn!(meh.panel = id, "couldn't glance: {error}"),
            }
        }
        Ok(all)
    };
    let turn = turns(&gateway).for_a_look().await;
    let glanced = in_turn(turn, work).await?;
    let mut watched = vec![];
    for its in glanced {
        watched.extend(its.watched);
        tabs.push(its.tab);
    }
    let place = |tab: &Tab| ORDER.iter().position(|id| *id == tab.id);
    tabs.sort_by_key(|tab| place(tab).unwrap_or(ORDER.len()));
    let as_of = mark_of(&(&asked, &its.now.given, &tabs, &watched));
    let now = its.now;
    gateway.with(|core| views::knows(&mut core.view(), &as_of, RestsOn { now, watched }));
    Ok(Panels {
        tabs,
        is_away: false,
        as_of,
    })
}
