use super::{
    given::{Given, Of, Tried, may_see_trials, where_a_trial_shows, who_tries},
    host::{Clicks, asks_folder, is_lost},
    looking::{LONGEST, Ran, Runs, in_turn, line, look_at_panel, turns},
};
use crate::gateway::{
    Gateway, Keep, Result, View,
    components::{
        extensions::{self, Agreed, asks_of_a_trial},
        views::{self, Trial},
    },
    shared::{
        access::Caller,
        account::refused,
        api::{ToThread, relayed, where_it_runs},
    },
};
use crate::log_error;
use meh_extensions::{Extension, Glance};
use meh_link::api::{
    extensions::shown::Another,
    threads::StopTrial,
    views::{BeingTried, KeepTried, LookAtPanel, Saw, TriedTab, mark_of},
};
use meh_proto::{
    extension::{self, InFolder, Kept, Package, own_id},
    folder::Watched,
    id::ThreadId,
    ui::{Tab, View as Drawn},
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;

type Said<T> = std::result::Result<T, String>;

const REHEARSED_WITHIN: Duration = Duration::from_secs(20);
const CHANGED: &str = "it changed while you looked. Look again";

pub struct Found {
    pub thread: ThreadId,
    pub trial: Trial,
    pub newest: Said<Package>,
    files: Vec<Watched>,
}

fn named_after(folder: &str) -> String {
    own_id(folder.rsplit('/').next().unwrap_or(folder))
}

impl Found {
    async fn reads(
        (gateway, caller): (&Gateway, &Caller),
        (thread, folder): (ThreadId, String),
    ) -> Result<Self> {
        let number = gateway.with(|core| views::begins_reading(&mut core.view()));
        let looks = |look| asks_folder(gateway, caller, thread, look);
        let found = timeout(LONGEST, InFolder::look(&folder, looks)).await;
        let mut found = found.map_err(|_| refused("reading its folder took too long"))??;
        let files = std::mem::take(&mut found.read);
        let newest = found.package();
        let name = newest.as_ref().ok().and_then(|its| its.name().ok());
        let manifest = newest.as_ref().ok().map(|its| its.manifest.clone());
        let now = newest.as_ref().ok().map(Package::mark);
        let known = gateway.with(|core| {
            let mut view = core.view();
            let listed = view.index().threads.get(&thread);
            let trying = listed.and_then(|its| its.summary.trying.clone());
            let trying = trying.filter(|its| its.folder == folder);
            let before = views::trial(&view, thread).filter(|its| its.folder == folder);
            let known = before.as_ref();
            let extension = match (name, known) {
                (Some(name), _) => own_id(&name),
                (None, Some(known)) => known.extension.clone(),
                (None, None) => named_after(&folder),
            };
            let manifest = manifest.or_else(|| known.map(|its| its.manifest.clone()));
            let failed = known.is_some_and(|its| its.now == now && its.fails);
            let is_newer = known.is_none_or(|its| its.read < number);
            let trial = Trial {
                extension,
                manifest: manifest.unwrap_or_default(),
                since: trying.as_ref().map_or(0, |its| its.since),
                read: number,
                fails: failed || now.is_none(),
                now,
                good: before.and_then(|its| its.good),
                folder,
            };
            if trying.is_some() && is_newer {
                views::tries(&mut view, thread, trial.clone());
            }
            trial
        });
        Ok(Self {
            thread,
            trial: known,
            newest,
            files,
        })
    }

    pub async fn now(gateway: &Gateway, caller: &Caller, thread: ThreadId) -> Result<Option<Self>> {
        let trying = gateway.with(|core| {
            let view = core.view();
            may_see_trials(&view, caller, thread)
                .then(|| view.index().threads[&thread].summary.trying.clone())
        });
        match trying.flatten() {
            Some(trying) => {
                let of = (thread, trying.folder);
                Self::reads((gateway, caller), of).await.map(Some)
            }
            None => Ok(None),
        }
    }

    fn older(&self) -> Option<&Package> {
        let is_newest = |its: &&Package| self.newest.as_ref().is_ok_and(|now| now.is_same(its));
        self.trial.good.as_ref().filter(|its| !is_newest(its))
    }

    fn given(&self, view: &View, package: Said<Package>, of: Option<Of>) -> Result<(Given, Of)> {
        let mark = package.as_ref().map(Package::mark).map_err(Clone::clone);
        let from = mark_of(&(who_tries(&self.trial), &mark));
        let manifest = package.as_ref().map(|its| its.manifest.clone());
        let manifest = manifest.unwrap_or_else(|_| self.trial.manifest.clone());
        let of = of.unwrap_or_else(|| where_a_trial_shows(view, self.thread, &manifest));
        let given = Given::tried_as(view, (self.thread, &self.trial), &manifest, of)?;
        let tried = Some(Tried {
            thread: self.thread,
            package,
            files: self.files.clone(),
            manifest,
            newest: self.trial.now.clone(),
            is_older: mark.is_ok_and(|mark| Some(&mark) != self.trial.now.as_ref()),
        });
        let given = Given {
            from,
            tried,
            ..given
        };
        Ok((given, of))
    }

    pub fn versions(&self, gateway: &Gateway) -> Result<Vec<(Given, Of)>> {
        gateway.with(|core| {
            let view = core.view();
            let all = [Some(self.newest.clone()), self.older().cloned().map(Ok)];
            let all = all.into_iter().flatten();
            all.map(|its| self.given(&view, its, None)).collect()
        })
    }
}

pub fn turned_out(gateway: &Gateway, given: &Given, works: bool) {
    let Some(Tried {
        thread,
        package: Ok(package),
        newest,
        is_older: false,
        ..
    }) = &given.tried
    else {
        return;
    };
    gateway.with(|core| {
        let mut view = core.view();
        let Some(trial) = given.trial(&view).filter(|its| its.now == *newest) else {
            return;
        };
        let good = match works {
            true => Some(package.clone()),
            false => trial.good.clone(),
        };
        let trial = Trial {
            fails: !works,
            good,
            ..trial
        };
        views::tries(&mut view, *thread, trial);
    });
}

pub struct Rehearsed {
    pub tab: Tab,
    pub is: BeingTried,
    pub drew: Said<String>,
    pub watched: Vec<Watched>,
}

async fn runs_all(
    (gateway, caller): (&Gateway, &Caller),
    its: &Found,
    watched: &mut Vec<Watched>,
) -> Result<Said<(Option<Glance>, String)>> {
    let package = its.newest.clone();
    let package = match package {
        Ok(package) => package,
        Err(why) => return Ok(Err(why)),
    };
    let it = match Extension::tried(&package) {
        Ok(it) => it,
        Err(why) => return Ok(Err(why)),
    };
    if let Err(why) = it.has_each_part() {
        return Ok(Err(why));
    }
    let project = gateway.with(|core| {
        let view = core.view();
        where_it_runs(&view, its.thread)?;
        Result::Ok(view.index().threads[&its.thread].project)
    })?;
    let runs = |of: Of| {
        let given = gateway.with(|core| its.given(&core.view(), Ok(package.clone()), Some(of)));
        let (given, _) = given?;
        let (gateway, caller) = (gateway.clone(), caller.clone());
        let runs = Runs::loads(gateway, caller, given, Clicks::None)?;
        runs.map_err(refused)
    };
    let beside = runs(Of::Thread(its.thread))?;
    let Ran { said, trail } = beside.glances().await?;
    watched.extend(trail.watched);
    let glance = match said {
        Ok(glance) => glance,
        Err(why) => return Ok(Err(format!("glance: {why}"))),
    };
    let Ran { said, trail } = beside.draws(Of::Thread(its.thread), None).await?;
    watched.extend(trail.watched);
    let panel = match said {
        Ok(drawn) => drawn.view,
        Err(why) => return Ok(Err(why)),
    };
    let page = match it.is.page_of_a_project() {
        None => None,
        Some(_) => {
            let of = Of::Project(project);
            match runs(of)?.draws(of, None).await?.said {
                Ok(drawn) => Some(drawn.view),
                Err(why) if it.is.panel.is_some() => return Ok(Err(format!("page: {why}"))),
                Err(why) => return Ok(Err(why)),
            }
        }
    };
    let line = glance.as_ref();
    let drew = match (&it.is.panel, page) {
        (Some(_), Some(page)) => json!({"overview": line, "panel": panel, "page": page}),
        (None, Some(page)) => json!({ "page": page }),
        (_, None) => json!({"overview": line, "panel": panel}),
    };
    Ok(Ok((glance, drew.to_string())))
}

pub async fn rehearse(gateway: &Gateway, caller: &Caller, its: &Found) -> Result<Rehearsed> {
    let mut watched = its.files.clone();
    let runs = runs_all((gateway, caller), its, &mut watched);
    let ran = match timeout(REHEARSED_WITHIN, runs).await {
        Ok(Err(error)) if is_lost(&error) => return Err(error),
        Ok(Err(error)) => Err(error.to_string()),
        Ok(Ok(ran)) => ran,
        Err(_) => Err("It took too long, so meh stopped it.".to_owned()),
    };
    let newest = gateway.with(|core| its.given(&core.view(), its.newest.clone(), None));
    if let Ok((newest, _)) = newest {
        turned_out(gateway, &newest, ran.is_ok());
    }
    let shown = its.newest.as_ref().ok().filter(|_| ran.is_ok());
    let shown = shown.or(its.trial.good.as_ref());
    let shown = shown.or(its.newest.as_ref().ok());
    let it = shown.and_then(|package| Extension::tried(package).ok());
    let extension = its.trial.extension.clone();
    let named = it.as_ref().map(|it| it.is.tab().clone());
    let (glance, drew) = match ran {
        Ok((glance, drew)) => (glance, Ok(drew)),
        Err(why) => (None, Err(why)),
    };
    let tab = Tab {
        id: extension.clone(),
        name: named.as_ref().map_or_else(
            || extension::name_of(&extension).to_owned(),
            |its| its.name.clone(),
        ),
        icon: named.map_or_else(|| "puzzle".to_owned(), |its| its.icon),
        badge: glance.as_ref().and_then(|its| its.badge),
        glance: glance.map(line),
        ..Tab::default()
    };
    let kept = it.as_ref().and(shown).map(Kept::without_files);
    let asks = kept.as_ref().filter(|_| drew.is_ok()).map(|kept| {
        let of = (extension.as_str(), kept);
        gateway.with(|core| asks_of_a_trial(&core.view(), caller, its.thread, of))
    });
    let asks = asks.unwrap_or_default();
    let is = BeingTried {
        tab: it.as_ref().map(|it| TriedTab {
            name: tab.name.clone(),
            icon: tab.icon.clone(),
            opens: it.is.panel.as_ref().and_then(|panel| panel.opens.clone()),
        }),
        icon_of_screens: kept
            .as_ref()
            .and_then(Kept::icon_of_screens)
            .unwrap_or_default(),
        extension,
        since: its.trial.since,
        is: kept,
        program: it.and_then(|it| it.program).map(|its| its.words()),
        problem: drew.as_ref().err().cloned(),
        lets_run: asks.lets_run,
        keep: asks.keep,
    };
    Ok(Rehearsed {
        tab,
        is,
        drew,
        watched,
    })
}

pub async fn tries_extension(
    gateway: Gateway,
    caller: Caller,
    thread: ThreadId,
    folder: String,
) -> Result<extension::Tried> {
    let its = Found::reads((&gateway, &caller), (thread, folder)).await?;
    let turn = turns(&gateway).for_a_look(&its.trial.extension).await;
    let work = move || async move { rehearse(&gateway, &caller, &its).await };
    let Rehearsed { drew, watched, .. } = in_turn(turn, work).await?;
    let (drew, problem) = match drew {
        Ok(drew) => (Some(drew), None),
        Err(why) => (None, Some(why)),
    };
    Ok(extension::Tried {
        read: watched,
        problem,
        drew,
    })
}

pub async fn reads_panel(
    gateway: Gateway,
    caller: Caller,
    thread: ThreadId,
    panel: String,
) -> Result<String> {
    let at = Some(Value::Null);
    let asked = LookAtPanel { thread, panel, at };
    match look_at_panel(gateway, caller, asked).await?.is {
        Saw::View(view) => Ok(Drawn::in_words(&view)),
        Saw::Failed(why) => Err(refused(why)),
    }
}

pub async fn keep_tried(
    gateway: Gateway,
    caller: Caller,
    asked: KeepTried,
) -> Result<Option<Another>> {
    let KeepTried {
        thread,
        mark,
        agrees_to,
    } = asked;
    let its = Found::now(&gateway, &caller, thread).await;
    let tries_it = |its: &Found| its.newest.as_ref().is_ok_and(|now| now.mark() == mark);
    let is_its = matches!(&its, Ok(Some(its)) if tries_it(its));
    let another = gateway.with(|core| {
        if extensions::is_yours(&core.view().index().state, &mark) {
            return Ok(None);
        }
        let its = its?.ok_or_else(|| refused("nobody is trying it any more"))?;
        let (package, was) = (its.newest.map_err(refused)?, its.trial);
        let now = views::trial(&core.view(), thread);
        let is_same =
            now.is_some_and(|now| who_tries(&now) == who_tries(&was) && now.now == was.now);
        if !is_same || !is_its {
            return Err(refused(CHANGED));
        }
        let of = (was.extension.as_str(), &Kept::without_files(&package));
        let agreed = core.act(&caller, Keep::ForSure, |step| {
            extensions::keep_tried(step, package.clone(), agrees_to.as_deref())
        })?;
        if agreed == Agreed::Yes {
            return Ok(None);
        }
        let asks = asks_of_a_trial(&core.view(), &caller, thread, of);
        let now = asks.keep.ok_or_else(|| refused(CHANGED))?;
        let why = CHANGED.to_owned();
        Ok(Some(Another { why, now }))
    })?;
    if another.is_some() || !is_its {
        return Ok(another);
    }
    let stops = relayed::<_, ToThread>(gateway, caller, StopTrial { thread });
    log_error("couldn't end a trial that was kept", stops.await);
    Ok(None)
}
