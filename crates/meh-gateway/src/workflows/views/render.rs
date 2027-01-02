use super::{
    context::{About, Given, Of, artifact_views, is_mehs, now_of_mehs, tabs},
    host::{Clicks, Host, Trail, is_lost},
    html_page::{self, LoadedFiles, RenderedPage, Viewer, update_required},
    resources,
    trials::{Found, Rehearsed, rehearse, turned_out},
};
use crate::{
    Gateway, Result,
    components::{
        extensions,
        github::note_panel,
        views::{self, Now, PageIdentity, RestsOn, Turn, Turns},
    },
    shared::{
        access::{Asker, Caller, WorkerCaller},
        account::refused,
        api::{tells, where_it_runs},
    },
};
use meh_extensions::{CacheBudget, Drawn, Extension, Glance as Said};
use meh_link::{
    api::{
        Scope, gateway_rpc, thread_rpc,
        views::{
            ArtifactGlanceItem, ArtifactGlances, BeingTried, GetArtifactGlances, GetPanels,
            LookAtArtifact, LookAtPage, LookAtPanel, LookAtSettings, Looked, PageOf, Panels, Saw,
            mark_of, place_among_panels,
        },
    },
    rpc::read,
};
use meh_proto::{
    extension::{ExtensionId, is_own},
    folder::Watched,
    ui::{Around, Glance, PageGlance, PageKey, TERMINAL_PANEL, Tab, View},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::oneshot,
    task::JoinSet,
    time::{Instant, timeout},
};
use tracing::Instrument as _;

pub const LONGEST: Duration = Duration::from_secs(30);
const GLANCES_WITHIN: Duration = Duration::from_secs(10);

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
    let works = move || {
        let _turn = turn;
        here.block_on(async {
            tokio::select! {
                done = timeout(LONGEST, work()) => {
                    match done {
                        Ok(result) => result,
                        Err(_) => Err(refused("it took too long, so meh stopped it")),
                    }
                }
                _ = no_longer => Err(refused("nobody waits for it anymore")),
            }
        })
    };
    let runs = meh_telemetry::step("run an extension");
    let works = runs.in_scope(|| meh_telemetry::blocking(works));
    let done = works.await;
    drop(wanted);
    done.map_err(|error| refused(error.to_string()))?
}

pub struct Ran<T> {
    pub said: std::result::Result<T, String>,
    pub trail: Trail,
}

pub struct Runs {
    pub it: Extension,
    pub mark: String,
    pub given: Given,
    pub host: Host,
}

impl Runs {
    pub fn loads(
        gateway: Gateway,
        asker: Option<Asker>,
        given: Given,
        clicks: Clicks,
    ) -> Result<std::result::Result<Self, String>> {
        let (package, own_cache) = gateway.with(|core| {
            let view = core.view();
            if let Some(expected) = &given.cache_access {
                extensions::validate_account_cache_access(&view, expected)?;
            }
            Result::Ok((
                given.package(&view)?,
                extensions::OwnCache::of(&view, &given.id),
            ))
        })?;
        let (mark, it) = match package
            .and_then(|package| given.loads(&package).map(|it| (package.mark(), it)))
        {
            Ok(loaded) => loaded,
            Err(why) => return Ok(Err(why)),
        };
        let thread = match &given.about {
            About::Thread(its) => Some(its.id),
            About::Artifact(_) | About::Project(_) | About::Account(_) => None,
        };
        let artifact = match &given.about {
            About::Artifact(its) => Some(its.id),
            About::Thread(_) | About::Project(_) | About::Account(_) => None,
        };
        let host = Host {
            gateway,
            asker,
            thread,
            artifact,
            artifact_pin: given.artifact_pin,
            extension: given.id.clone(),
            artifact_snapshot: tokio::sync::OnceCell::new(),
            listed: given.listed.clone(),
            signed_in: given.signed_in.clone(),
            cache_access: given.cache_access.clone(),
            own_cache,
            trial_cache: given.tried.is_some().then(Mutex::default),
            cache_budget: Arc::new(Mutex::new(CacheBudget::default())),
            trail: Mutex::default(),
            bundles: Mutex::default(),
            clicks,
        };
        Ok(Ok(Self {
            it,
            mark,
            given,
            host,
        }))
    }

    pub fn left(&self) -> Result<Trail> {
        let mut trail = self.host.left();
        trail.lost.take().map_or(Ok(trail), Err)
    }

    pub async fn draws(&self, of: Of, at: Option<Value>, reload: bool) -> Result<Ran<Drawn>> {
        let answers = |ask| self.host.answer(ask);
        let from_the_start = || at.clone().unwrap_or_default();
        let said = match (&self.given.about, of) {
            (About::Thread(its), _) => self.it.panel(its, from_the_start(), answers).await,
            (About::Artifact(its), Of::Artifact(_)) => {
                self.it.artifact(its, from_the_start(), answers).await
            }
            (About::Project(its), Of::Project(_, page)) => {
                self.it
                    .page(its, page, from_the_start(), reload, answers)
                    .await
            }
            (About::Account(its), Of::Account(page)) => {
                self.it
                    .page_of_account(its, page, from_the_start(), reload, answers)
                    .await
            }
            (About::Account(its), _) => {
                let view = self.it.settings(its, at, answers).await;
                let around = Around::default();
                view.map(|view| Drawn { view, around })
            }
            _ => Err("that page doesn't match".to_owned()),
        };
        let trail = self.left()?;
        let draws_without_it = said.is_ok() && !self.given.resources.is_empty();
        let said = match trail.is_gone && !draws_without_it {
            true => Ok(Drawn {
                view: View::no_folder(),
                around: Around::default(),
            }),
            false => said,
        };
        Ok(Ran { said, trail })
    }

    pub async fn glances(&self) -> Result<Ran<Option<Said>>> {
        let About::Thread(its) = &self.given.about else {
            return Err(refused("only a panel has a line in the overview"));
        };
        let said = self.it.glance(its, |ask| self.host.answer(ask)).await;
        let trail = self.left()?;
        Ok(Ran { said, trail })
    }

    pub async fn artifact_glances(&self) -> Result<Ran<Option<Said>>> {
        let About::Artifact(its) = &self.given.about else {
            return Err(refused("only an artifact view has an artifact glance"));
        };
        let said = self
            .it
            .artifact_glance(its, |ask| self.host.answer(ask))
            .await;
        let trail = self.left()?;
        Ok(Ran { said, trail })
    }

    pub async fn page_glance(&self, of: Of) -> Result<Ran<Option<PageGlance>>> {
        let answers = |ask| self.host.answer(ask);
        let said = match (&self.given.about, of) {
            (About::Project(its), Of::Project(_, page)) => {
                self.it.page_glance(its, page, answers).await
            }
            (About::Account(its), Of::Account(page)) => {
                self.it.page_glance_of_account(its, page, answers).await
            }
            _ => Err("that page doesn't match".to_owned()),
        };
        let trail = self.left()?;
        Ok(Ran { said, trail })
    }
}

pub async fn versions(
    gateway: &Gateway,
    asker: &Asker,
    id: &str,
    of: Of,
) -> Result<Vec<(Given, Of)>> {
    let tried = match of {
        Of::Thread(thread) if is_own(id) => Found::now(gateway, asker, thread).await?,
        _ => None,
    };
    match tried.filter(|its| its.trial.extension == id) {
        Some(its) => its.versions(gateway),
        None => {
            let given = gateway.with(|core| Given::now(&core.view(), id, of))?;
            Ok(vec![(given, of)])
        }
    }
}

async fn looks(
    (gateway, asker): (Gateway, Asker),
    asked: impl Serialize + Clone + Send + 'static,
    id: String,
    of: Of,
    at: Option<Value>,
    reload: bool,
    viewer: Viewer,
) -> Result<(Looked, Option<PageIdentity>)> {
    let versions = versions(&gateway, &asker, &id, of).await?;
    let mut failed = None;
    for (given, of) in versions {
        let rendered_identity = given.page_identity.clone();
        let looked = looks_at(
            (gateway.clone(), asker.clone()),
            asked.clone(),
            (given.clone(), of),
            at.clone(),
            reload,
            &viewer,
        );
        let looked = looked.await?;
        turned_out(&gateway, &given, matches!(looked.is, Saw::View(_)));
        match looked.is {
            Saw::View(_) => return Ok((looked, rendered_identity)),
            Saw::Failed(_) => failed.get_or_insert((looked, rendered_identity)),
        };
    }
    failed.ok_or_else(|| refused("it shows nothing"))
}

struct ReloadPermit {
    gateway: Gateway,
    extension: String,
    page: Option<meh_proto::extension::PageId>,
    of: PageOf,
    admitted_ms: Option<u64>,
}

impl ReloadPermit {
    fn keep(mut self) {
        self.admitted_ms = None;
    }
}

impl Drop for ReloadPermit {
    fn drop(&mut self) {
        if let Some(admitted_ms) = self.admitted_ms.take() {
            self.gateway.with(|core| {
                views::revert_page_reload(
                    &mut core.view(),
                    &self.extension,
                    self.page,
                    self.of,
                    admitted_ms,
                );
            });
        }
    }
}

fn page_reload_target(
    id: &str,
    of: Of,
) -> Option<(String, Option<meh_proto::extension::PageId>, PageOf)> {
    match of {
        Of::Account(page) => Some((id.to_owned(), page, PageOf::Account)),
        Of::Project(project, page) => Some((id.to_owned(), page, PageOf::Project { project })),
        Of::Thread(_) | Of::Artifact(_) | Of::Settings => None,
    }
}

async fn looks_at(
    (gateway, asker): (Gateway, Asker),
    asked: impl Serialize + Send + 'static,
    (given, of): (Given, Of),
    at: Option<Value>,
    requested_reload: bool,
    viewer: &Viewer,
) -> Result<Looked> {
    let read = Box::pin(resources::read(&gateway, &given, of)).await;
    let until = (!read.is_empty()).then(|| Instant::now() + views::LOOKED_AT_AGAIN_AFTER);
    let turn = turns(&gateway).for_a_look(&given.id).await;
    let reload_permit = requested_reload.then_some(()).and_then(|()| {
        turn.as_ref()?;
        let (extension, page, page_of) = page_reload_target(&given.id, of)?;
        let admitted_ms = gateway.with(|core| {
            views::allow_page_reload(&mut core.view(), &extension, page, page_of, crate::now_ms())
        })?;
        Some(ReloadPermit {
            gateway: gateway.clone(),
            extension,
            page,
            of: page_of,
            admitted_ms: Some(admitted_ms),
        })
    });
    let reload = reload_permit.is_some();
    let mut its = (gateway.clone(), given.clone());
    let read_mark = mark_of(&read);
    if let About::Thread(thread) = &mut its.1.about {
        thread.resources = read;
    }
    let is_for_an_app = matches!(viewer, Viewer::App { .. });
    let work = move || async move {
        let given = its.1.mark();
        let (files, tried_as) = match &its.1.tried {
            Some(its) => (its.files.clone(), Some(its.manifest.clone())),
            None => (vec![], None),
        };
        let (Ran { said, mut trail }, page_files) =
            match Runs::loads(its.0, Some(asker), its.1, Clicks::None)? {
                Ok(runs) => {
                    let ran = runs.draws(of, at, reload).await?;
                    let is_html = matches!(&ran.said, Ok(its) if matches!(its.view, View::Html(_)));
                    let files = match is_html && is_for_an_app {
                        true => LoadedFiles::of(&runs.it),
                        false => Ok(None),
                    };
                    (ran, files)
                }
                Err(why) => {
                    let trail = Trail::default();
                    let said = Err(why);
                    (Ran { said, trail }, Ok(None))
                }
            };
        trail.watched.extend(files);
        let as_of = mark_of(&(asked, &given, &trail.watched, trail.read, read_mark));
        let rests_on = RestsOn {
            now: Now { given, seq: None },
            watched: trail.watched,
            tried_as,
            threads: None,
            until,
        };
        let said = said.and_then(|drawn| Ok((drawn, page_files?)));
        Ok((said, rests_on, as_of))
    };
    let (said, mut rests_on, mut as_of) = in_turn(turn, work).await?;
    let mut page = None;
    let said = match (said, viewer) {
        (
            Ok((drawn, files)),
            Viewer::App {
                page_hash,
                supports_prompt,
                supports_destination,
                supports_copy,
            },
        ) => match (drawn, files) {
            (
                Drawn {
                    view: View::Html(its),
                    around,
                },
                Some(files),
            ) => {
                let page_hash = page_hash.clone();
                let html = (*its, files);
                let rendered = html_page::render(&gateway, (&given, of), html, page_hash);
                let rendered: RenderedPage = rendered.await?;
                page = Some(Box::new(rendered.page));
                if let Some((threads, revision)) = rendered.threads {
                    as_of = mark_of(&(as_of, revision));
                    (rests_on.threads, rests_on.now.seq) = (Some(threads), Some(revision));
                }
                let view = update_required();
                Ok(Drawn { view, around })
            }
            (mut drawn, _) => {
                if !*supports_prompt {
                    drawn.view.strip_prompts();
                }
                if !*supports_destination {
                    drawn.view.strip_destinations();
                }
                if !*supports_copy {
                    drawn.view.strip_copies();
                }
                Ok(drawn)
            }
        },
        (said, _) => said.map(|(drawn, _)| drawn),
    };
    gateway.with(|core| {
        let mut view = core.view();
        if !given.is_still(&view, of) {
            return Err(refused("that has changed. Review it and try again"));
        }
        views::knows(&mut view, &as_of, rests_on);
        Ok(())
    })?;
    let (is, around) = match said {
        Ok(Drawn { view, around }) => {
            if let Some(permit) = reload_permit {
                permit.keep();
            }
            (Saw::View(Box::new(view)), around)
        }
        Err(why) => (Saw::Failed(why), Around::default()),
    };
    Ok(Looked {
        is,
        around,
        from: given.from,
        as_of,
        page,
    })
}

pub fn is_mehs_own(gateway: &Gateway, asker: &Asker, panel: &str) -> Result<bool> {
    gateway.with(|core| {
        let view = core.view();
        if !is_mehs(&view, panel) {
            return Ok(false);
        }
        match asker.may(&view, Scope::Admin) {
            true => Ok(true),
            false => Err(refused(
                "this device can't open that. Open it in the desktop app",
            )),
        }
    })
}

async fn looks_at_mehs(
    gateway: &Gateway,
    asker: &Asker,
    LookAtPanel {
        thread, panel, at, ..
    }: LookAtPanel,
) -> Result<Looked> {
    if panel == TERMINAL_PANEL {
        return Err(refused("looking at a terminal would start one"));
    }
    let asked = thread_rpc::Panel {
        panel: panel.clone(),
        action: Value::Null,
        at: at.unwrap_or_default(),
    };
    let what = gateway_rpc::Thread::new(thread, asked);
    let (device, now) = gateway.with(|core| {
        let mut view = core.view();
        note_panel(&mut view, thread, &panel);
        Result::Ok((where_it_runs(&view, thread)?, now_of_mehs(&view, thread)?))
    })?;
    let told = tells(gateway, asker, device, what.into(), LONGEST).await?;
    let view = read::<thread_rpc::Panel>(told)?.view;
    let as_of = mark_of(&(thread, panel, &view));
    let rests_on = RestsOn {
        now,
        ..RestsOn::default()
    };
    gateway.with(|core| views::knows(&mut core.view(), &as_of, rests_on));
    Ok(Looked {
        as_of,
        is: Saw::View(Box::new(view)),
        around: Around::default(),
        from: String::new(),
        page: None,
    })
}

async fn sees_panel(
    gateway: Gateway,
    asker: Asker,
    mut asked: LookAtPanel,
    viewer: Viewer,
) -> Result<Looked> {
    asked.page_hash = None;
    asked.supports_prompt = false;
    asked.supports_copy = false;
    let LookAtPanel {
        thread, panel, at, ..
    } = asked.clone();
    if is_mehs_own(&gateway, &asker, &panel)? {
        return looks_at_mehs(&gateway, &asker, asked).await;
    }
    let of = Of::Thread(thread);
    Ok(looks((gateway, asker), asked, panel, of, at, false, viewer)
        .await?
        .0)
}

pub async fn look_at_panel(gateway: Gateway, caller: Caller, asked: LookAtPanel) -> Result<Looked> {
    let page_hash = asked.page_hash.clone();
    let supports_prompt = asked.supports_prompt;
    let supports_copy = asked.supports_copy;
    sees_panel(
        gateway,
        caller.into(),
        asked,
        Viewer::App {
            page_hash,
            supports_prompt,
            supports_destination: false,
            supports_copy,
        },
    )
    .await
}

pub async fn reads_a_panel(
    gateway: Gateway,
    worker: WorkerCaller,
    asked: LookAtPanel,
) -> Result<Looked> {
    sees_panel(gateway, worker.into(), asked, Viewer::Agent).await
}

pub async fn look_at_page(
    gateway: Gateway,
    caller: Caller,
    mut asked: LookAtPage,
) -> Result<Looked> {
    let viewer = Viewer::App {
        page_hash: asked.page_hash.take(),
        supports_prompt: std::mem::take(&mut asked.supports_prompt),
        supports_destination: std::mem::take(&mut asked.supports_destination),
        supports_copy: std::mem::take(&mut asked.supports_copy),
    };
    let requested_reload = std::mem::take(&mut asked.reload);
    let LookAtPage {
        extension,
        page,
        of,
        at,
        ..
    } = asked.clone();
    let (looked, rendered_identity) = looks(
        (gateway.clone(), caller.into()),
        asked,
        extension.clone(),
        Of::of_page(of, page),
        at,
        requested_reload,
        viewer,
    )
    .await?;
    if matches!(looked.is, Saw::View(_))
        && let Some(rendered_identity) = rendered_identity
        && let Ok(extension) = extension.parse::<ExtensionId>()
    {
        let key = match of {
            PageOf::Account => PageKey::Account { extension, page },
            PageOf::Project { project } => PageKey::Project {
                project,
                extension,
                page,
            },
        };
        super::unread::on_page_opened(&gateway, key, rendered_identity);
    }
    Ok(looked)
}

pub async fn look_at_settings(
    gateway: Gateway,
    caller: Caller,
    mut asked: LookAtSettings,
) -> Result<Looked> {
    let supports_copy = std::mem::take(&mut asked.supports_copy);
    let (id, at) = (asked.extension.as_str().to_owned(), asked.at.clone());
    let viewer = Viewer::App {
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        supports_copy,
    };
    Ok(looks(
        (gateway, caller.into()),
        asked,
        id,
        Of::Settings,
        at,
        false,
        viewer,
    )
    .await?
    .0)
}

pub async fn look_at_artifact(
    gateway: Gateway,
    caller: Caller,
    asked: LookAtArtifact,
) -> Result<Looked> {
    let (artifact, id, at) = (asked.artifact, asked.extension.clone(), asked.at.clone());
    let viewer = Viewer::App {
        page_hash: None,
        supports_prompt: false,
        supports_destination: false,
        supports_copy: true,
    };
    Ok(looks(
        (gateway, caller.into()),
        asked,
        id,
        Of::Artifact(artifact),
        at,
        false,
        viewer,
    )
    .await?
    .0)
}

pub async fn get_artifact_glances(
    gateway: Gateway,
    caller: Caller,
    asked: GetArtifactGlances,
) -> Result<ArtifactGlances> {
    let asker = Asker::from(caller);
    let artifact = asked.artifact;
    let its = gateway.with(|core| artifact_views(&core.view(), &asked))?;
    let mut all = JoinSet::new();
    for (at, given) in its.given.into_iter().enumerate() {
        let (gateway, asker) = (gateway.clone(), asker.clone());
        let id = given.id.clone();
        let work = async move {
            let turn = turns(&gateway).for_a_look(&id).await;
            let gw = gateway.clone();
            let g = given.clone();
            let ran = in_turn(turn, move || async move {
                let runs = Runs::loads(gw, Some(asker), g, Clicks::None)?;
                let runs = runs.map_err(refused)?;
                let Ran { said, .. } = match timeout(GLANCES_WITHIN, runs.artifact_glances()).await
                {
                    Ok(ran) => ran?,
                    Err(_) => Ran {
                        said: Err("it took too long".to_owned()),
                        trail: runs.left()?,
                    },
                };
                let glance = said.unwrap_or_else(|why| {
                    tracing::warn!(
                        meh.artifact_extension = runs.given.id,
                        "couldn't glance: {why}"
                    );
                    None
                });
                let (name, icon) = match &runs.it.is.artifact {
                    Some(a) => (a.named.name.clone(), a.named.icon.clone()),
                    None => (runs.given.id.clone(), String::new()),
                };
                Ok(ArtifactGlanceItem {
                    extension: runs.given.id.clone(),
                    name,
                    icon,
                    says: glance.as_ref().map(|g| g.says.clone()).unwrap_or_default(),
                    tone: glance.as_ref().and_then(|g| g.tone),
                    failed: glance.as_ref().is_some_and(|g| g.failed),
                })
            })
            .await;
            let item = match ran {
                Ok(item) => Some(item),
                Err(error) if is_lost(&error) => return Err(error),
                Err(error) => {
                    tracing::warn!(meh.artifact_extension = id, "couldn't glance: {error}");
                    None
                }
            };
            let is_still =
                gateway.with(|core| given.is_still(&core.view(), Of::Artifact(artifact)));
            Result::Ok(item.filter(|_| is_still).map(|item| (at, item)))
        };
        all.spawn(work.in_current_span());
    }
    let mut results = Vec::new();
    while let Some(one) = all.join_next().await {
        results.extend(one.map_err(|error| refused(error.to_string()))??);
    }
    results.sort_by_key(|(at, _)| *at);
    let items: Vec<_> = results.into_iter().map(|(_, item)| item).collect();
    let as_of = mark_of(&(&asked, &its.now.given, &items));
    let rests_on = RestsOn {
        now: its.now,
        ..RestsOn::default()
    };
    gateway.with(|core| views::knows(&mut core.view(), &as_of, rests_on));
    Ok(ArtifactGlances { items, as_of })
}

pub fn line(it: Said) -> Glance {
    Glance {
        says: it.says,
        more: it.more,
        counts: it.counts,
        failed: it.failed,
    }
}

struct Glanced {
    tab: Tab,
    watched: Vec<Watched>,
    tried: Option<BeingTried>,
}

async fn glances_at(gateway: Gateway, asker: Asker, given: Given) -> Result<Glanced> {
    let runs = Runs::loads(gateway, Some(asker), given, Clicks::None)?;
    let runs = runs.map_err(refused)?;
    let Ran { said, trail } = match timeout(GLANCES_WITHIN, runs.glances()).await {
        Ok(ran) => ran?,
        Err(_) => Ran {
            said: Err("it took too long".to_owned()),
            trail: runs.left()?,
        },
    };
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
        glance: glance.map(line),
        ..Tab::default()
    };
    Ok(Glanced {
        tab,
        watched: trail.watched,
        tried: None,
    })
}

async fn glances_or_rehearses(
    gateway: Gateway,
    asker: Asker,
    given: Given,
    found: Option<Arc<Found>>,
) -> Result<Option<Glanced>> {
    let turn = turns(&gateway).for_a_look(&given.id).await;
    let id = given.id.clone();
    let work = move || async move {
        let Some(found) = found else {
            return glances_at(gateway, asker, given).await;
        };
        let Rehearsed {
            tab, is, watched, ..
        } = rehearse(&gateway, &asker, &found).await?;
        Ok(Glanced {
            tab,
            watched,
            tried: Some(is),
        })
    };
    match in_turn(turn, work).await {
        Ok(glanced) => Ok(Some(glanced)),
        Err(error) if is_lost(&error) => Err(error),
        Err(error) => {
            tracing::warn!(meh.panel = id, "couldn't glance: {error}");
            Ok(None)
        }
    }
}

async fn mehs_tabs(gateway: &Gateway, asker: &Asker, asked: &GetPanels) -> Result<Vec<Tab>> {
    let device = gateway.with(|core| where_it_runs(&core.view(), asked.thread))?;
    let what = gateway_rpc::Thread::new(asked.thread, thread_rpc::Panels {}).into();
    let told = tells(gateway, asker, device, what, LONGEST).await?;
    let mut tabs = read::<thread_rpc::Panels>(told)?;
    tabs.retain(|tab| asked.only.as_ref().is_none_or(|only| *only == tab.id));
    Ok(tabs)
}

fn its_tabs(now: Now, watched: Vec<Watched>) -> RestsOn {
    RestsOn {
        now,
        watched,
        ..RestsOn::default()
    }
}

pub async fn get_panels(gateway: Gateway, caller: Caller, asked: GetPanels) -> Result<Panels> {
    let asker = Asker::from(caller);
    let thread = asked.thread;
    let is_there = gateway.with(|core| {
        let view = core.view();
        Result::Ok(view.is_linked(where_it_runs(&view, thread)?))
    })?;
    let tried = match is_there {
        true => Found::now(&gateway, &asker, thread).await?,
        false => None,
    };
    let its = gateway.with(|core| tabs(&core.view(), &asker, &asked))?;
    if its.is_away {
        let as_of = mark_of(&(&asked, &its.now.given));
        let (now, watched) = (its.now, vec![]);
        gateway.with(|core| views::knows(&mut core.view(), &as_of, its_tabs(now, watched)));
        return Ok(Panels {
            tabs: vec![],
            is_away: true,
            tried: None,
            as_of,
        });
    }
    let mut tabs = match its.has_mehs {
        true => mehs_tabs(&gateway, &asker, &asked).await?,
        false => vec![],
    };
    let found = tried.map(Arc::new);
    let mut all = JoinSet::new();
    for (at, given) in its.given.into_iter().enumerate() {
        let found = found.clone().filter(|_| given.tried.is_some());
        let (gateway, asker, of) = (gateway.clone(), asker.clone(), Of::Thread(thread));
        let glances = async move {
            let its = (gateway.clone(), given.clone());
            let glanced = glances_or_rehearses(gateway, asker, given, found).await?;
            let is_still = its.0.with(|core| its.1.is_still(&core.view(), of));
            Result::Ok(glanced.filter(|_| is_still).map(|glanced| (at, glanced)))
        };
        all.spawn(glances.in_current_span());
    }
    let mut glanced = vec![];
    while let Some(one) = all.join_next().await {
        glanced.extend(one.map_err(|error| refused(error.to_string()))??);
    }
    glanced.sort_by_key(|(at, _)| *at);
    let (mut watched, mut tried) = (vec![], None);
    for (_, its) in glanced {
        watched.extend(its.watched);
        tabs.push(its.tab);
        tried = tried.or(its.tried);
    }
    tabs.sort_by_key(|tab| place_among_panels(&tab.id));
    let as_of = mark_of(&(&asked, &its.now.given, &tabs, &tried, &watched));
    let now = its.now;
    gateway.with(|core| views::knows(&mut core.view(), &as_of, its_tabs(now, watched)));
    Ok(Panels {
        tabs,
        is_away: false,
        tried,
        as_of,
    })
}
