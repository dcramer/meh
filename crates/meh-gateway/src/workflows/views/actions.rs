use super::{
    artifact_host::InArtifact,
    context::{About, Given, Of},
    host::Clicks,
    render::{
        Runs, in_turn, is_mehs_own, look_at_artifact, look_at_panel, look_at_settings, turns,
        versions,
    },
    settings_host::InSettings,
};
use crate::{
    Core, Gateway, GatewayError, Keep, Result,
    components::views::{self, Receipt},
    now_ms,
    shared::{
        access::Caller,
        account::{self, refused},
    },
    workflows::threads::{TOO_MUCH, does_whats_clicked, use_panel},
};
use meh_extensions::{Action, Say};
use meh_link::api::{
    threads::UsePanel,
    views::{
        ClickInArtifact, ClickInPanel, ClickInSettings, Clicked, Did, LookAtArtifact, LookAtPanel,
        LookAtSettings, Looked, mark_of,
    },
};
use meh_link::rpc::RpcErrorKind;
use meh_proto::{
    extension::{ExtensionId, fits},
    id::{ClickId, ThreadId},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    future::Future,
    sync::{Arc, Mutex},
};
use tracing::Instrument as _;

const LONGEST_NAME: usize = 64;
const TOO_MANY_ACTIONS: &str = "It ran too many actions. Try again in a minute";
const NOBODY_KNOWS: &str = "meh stopped before it knew whether that worked";

fn action(its: Value) -> std::result::Result<Action, Did> {
    Action::of(its).map_err(|why| Did::Refused { why })
}

fn receipt_of(caller: &Caller, asked: &impl Serialize) -> Receipt {
    Receipt {
        by: caller.device(),
        on: mark_of(asked),
        at_ms: now_ms(),
        did: None,
    }
}

struct Ended {
    did: Did,
    told: Option<String>,
}

impl From<Did> for Ended {
    fn from(did: Did) -> Self {
        Self { did, told: None }
    }
}

async fn once<F>(
    gateway: Gateway,
    caller: Caller,
    (click, its): (ClickId, Receipt),
    does: impl FnOnce() -> F + Send + 'static,
) -> Result<Did>
where
    F: Future<Output = Result<Ended>> + Send + 'static,
{
    let works = async move {
        let alone = gateway.with(|core| {
            let mut view = core.view();
            view.mine_mut::<views::State>().clicking.get(click)
        });
        let _alone = alone.lock_owned().await;
        let known = gateway.with(|core| views::receipt(&core.view(), click));
        match known {
            Some(known) if (known.by, &known.on) != (its.by, &its.on) => {
                Err(refused("that was another click"))
            }
            Some(known) => Ok(known.did.unwrap_or_else(|| Did::MayHaveWorked {
                why: NOBODY_KNOWS.to_owned(),
            })),
            None => {
                let ended = does().await?;
                is_over(&gateway, &caller, (click, its), &ended)?;
                Ok(ended.did)
            }
        }
    };
    let works = tokio::spawn(works.in_current_span()).await;
    works.map_err(|error| refused(error.to_string()))?
}

fn keeps(gateway: &Gateway, caller: &Caller, click: ClickId, its: Receipt) -> Result<()> {
    gateway.with(|core| core.act(caller, Keep::ForSure, |step| views::keeps(step, click, its)))
}

fn is_over(
    gateway: &Gateway,
    caller: &Caller,
    (click, its): (ClickId, Receipt),
    Ended { did, told }: &Ended,
) -> Result<()> {
    let known = gateway.with(|core| views::receipt(&core.view(), click));
    if known.as_ref().and_then(|its| its.did.as_ref()) == Some(did) {
        return Ok(());
    }
    let its = Receipt {
        did: Some(did.clone()),
        ..its
    };
    let kept = gateway.with(|core| {
        core.act(caller, Keep::ForSure, |step| {
            told.iter().for_each(|told| step.log_anyway(told.clone()));
            views::keeps(step, click, its)
        })
    });
    match kept {
        Err(error) if known.is_some() => {
            meh_telemetry::report!(error, "couldn't keep what a click did");
            Ok(())
        }
        kept => kept,
    }
}

async fn in_mehs(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInPanel,
    its: Receipt,
) -> Result<Ended> {
    let click = asked.click;
    keeps(&gateway, &caller, click, its)?;
    let uses = UsePanel {
        thread: asked.thread,
        panel: asked.panel,
        action: asked.action,
    };
    let did = match use_panel(gateway.clone(), caller.clone(), uses).await {
        Ok(shown) => Did::Done {
            thread: None,
            says: shown.toast,
            copy: None,
            but: None,
            nothing: false,
        },
        Err(error @ (GatewayError::CutOff(_) | GatewayError::TooSlow(_))) => Did::MayHaveWorked {
            why: error.to_string(),
        },
        Err(GatewayError::Worker(why)) if why.kind == RpcErrorKind::TimedOut => {
            Did::MayHaveWorked { why: why.words }
        }
        Err(GatewayError::Worker(why)) => Did::Refused { why: why.words },
        Err(never_sent) => {
            gateway.with(|core| {
                core.act(&caller, Keep::ForSure, |step| views::forgets(step, click))
            })?;
            return Err(never_sent);
        }
    };
    Ok(did.into())
}

fn is_gone(error: &GatewayError) -> bool {
    matches!(error, GatewayError::Worker(why) if why.kind == RpcErrorKind::Gone)
}

async fn in_an_extensions(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInPanel,
    its: Receipt,
) -> Result<Ended> {
    let ClickInPanel {
        thread,
        panel,
        click,
        from,
        action: about,
        user_activation,
        ..
    } = asked;
    let versions =
        match versions(&gateway, &caller.clone().into(), &panel, Of::Thread(thread)).await {
            Err(error) if is_gone(&error) => return Ok(Did::Changed.into()),
            versions => versions?,
        };
    let may_be = |given: &Given, of| gateway.with(|core| given.may_be_clicked(&core.view(), of));
    let seen = versions.into_iter().find(|(given, _)| given.from == from);
    let Some((given, of)) = seen.filter(|(given, of)| may_be(given, *of)) else {
        return Ok(Did::Changed.into());
    };
    let Action { does, about } = match action(about) {
        Ok(action) => action,
        Err(did) => return Ok(did.into()),
    };
    let said = Arc::<Mutex<Vec<_>>>::default();
    let runs = (gateway.clone(), caller.clone(), given.clone(), said.clone());
    let work = move || async move {
        let clicks = Clicks::InPanel {
            said: runs.3,
            user_activation,
        };
        let runs = Runs::loads(runs.0, Some(runs.1.into()), runs.2, clicks)?;
        let runs = runs.map_err(refused)?;
        let gateway = &runs.host.gateway;
        let begins = |core: &mut Core| {
            views::begins_action(&mut core.view(), (&runs.given.id, thread), now_ms())
        };
        if runs.it.is.scopes.html && !gateway.with(begins) {
            return Ok(Err(TOO_MANY_ACTIONS.to_owned()));
        }
        let About::Thread(its) = &runs.given.about else {
            return Err(refused("only a panel has buttons"));
        };
        let what = (does, about.unwrap_or_default());
        let ran = runs.it.click(its, what, |ask| runs.host.answer(ask)).await;
        runs.left()?;
        Ok(ran)
    };
    let turn = turns(&gateway).for_a_click().await;
    let ran = match in_turn(turn, work).await {
        Err(GatewayError::Worker(why)) => Err(why.words),
        ran => ran?,
    };
    let said = std::mem::take(&mut *said.lock().unwrap());
    let nothing = said.is_empty();
    let done = |thread| Did::Done {
        thread,
        says: None,
        copy: None,
        but: None,
        nothing,
    };
    let did = gateway.with(|core| {
        if !given.may_be_clicked(&core.view(), of) {
            return Ok(Did::Changed);
        }
        if let Err(why) = ran {
            return Ok(Did::Refused { why });
        }
        let keeps = |step: &mut crate::Step, thread| {
            let did = Some(done(thread));
            views::keeps(step, click, Receipt { did, ..its })
        };
        let said = match given.keeps_apart(&core.view()) {
            true => kept_in_the_trial(core, thread, said)?,
            false => said,
        };
        does_whats_clicked(core, &caller, (thread, &panel), said, keeps).map(done)
    });
    match did {
        Err(GatewayError::Worker(why)) => Ok(Did::Refused { why: why.words }.into()),
        did => did.map(Ended::from),
    }
}

fn kept_in_the_trial(core: &mut Core, thread: ThreadId, said: Vec<Say>) -> Result<Vec<Say>> {
    let is_too_much = said.iter().any(|say| match say {
        Say::Keep { keep } | Say::Choose { choice: keep } => !fits(keep),
        Say::Send { .. } | Say::Start { .. } => false,
    });
    if is_too_much {
        return Err(refused(TOO_MUCH));
    }
    let some = |value: Value| (!value.is_null()).then_some(value);
    let mut rest = vec![];
    views::keeps_in_trial(&mut core.view(), thread, |kept| {
        for say in said {
            match say {
                Say::Keep { keep } => kept.note = some(keep),
                Say::Choose { choice } => kept.choice = some(choice),
                Say::Start { title, text, .. } => rest.push(Say::Start {
                    title,
                    text,
                    keep: Value::Null,
                }),
                say @ Say::Send { .. } => rest.push(say),
            }
        }
    });
    Ok(rest)
}

pub async fn click_in_panel(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInPanel,
) -> Result<Clicked> {
    let is_mehs = is_mehs_own(&gateway, &caller.clone().into(), &asked.panel)?;
    let look = LookAtPanel {
        thread: asked.thread,
        panel: asked.panel.clone(),
        at: asked.at.clone(),
        page_hash: asked.page_hash.clone(),
        supports_prompt: asked.supports_prompt,
        supports_copy: asked.supports_copy,
    };
    let (click, its) = (asked.click, receipt_of(&caller, &asked));
    let does = (gateway.clone(), caller.clone(), asked, its.clone());
    let does = move || async move {
        match is_mehs {
            true => in_mehs(does.0, does.1, does.2, does.3).await,
            false => in_an_extensions(does.0, does.1, does.2, does.3).await,
        }
    };
    let did = once(gateway.clone(), caller.clone(), (click, its), does).await?;
    let now = look_at_panel(gateway, caller, look).await;
    Ok(clicked(did, now))
}

fn clicked(did: Did, now: Result<Looked>) -> Clicked {
    let now = now.ok();
    Clicked { did, now }
}

async fn in_its_settings(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInSettings,
    its: Receipt,
) -> Result<Ended> {
    let ClickInSettings {
        extension,
        inside,
        click,
        from,
        action: about,
        ..
    } = asked;
    let id = extension.as_str();
    let seen = gateway.with(|core| {
        let mut view = core.view();
        let given = match Given::now(&view, id, Of::Settings) {
            Err(error) if is_gone(&error) => return Ok(None),
            given => given?,
        };
        if given.from != from {
            return Ok(None);
        }
        let kept = view.index().state.extensions.get(id);
        let mark = kept.map(|kept| kept.mark.clone()).unwrap_or_default();
        account::begins(&mut view, click, extension, &mark);
        Result::Ok(Some((given, mark)))
    });
    let Some((given, mark)) = seen? else {
        return Ok(Did::Changed.into());
    };
    let Action { does, about } = match action(about) {
        Ok(action) => action,
        Err(did) => return Ok(did.into()),
    };
    let About::Account(account) = given.about.clone() else {
        return Err(refused("it has no settings"));
    };
    let whose = (extension, account.sign_in.clone(), mark);
    let clicks = (click, inside, its);
    let clicks = InSettings::new((gateway.clone(), caller.clone()), whose, clicks);
    let clicks = Arc::new(clicks);
    let told = |did: &Did| told(extension, &does, did);
    let runs = (gateway.clone(), caller, given.clone(), clicks.clone());
    let what = does.clone();
    let work = move || async move {
        let runs = Runs::loads(
            runs.0,
            Some(runs.1.into()),
            runs.2,
            Clicks::InSettings(runs.3),
        )?;
        let runs = runs.map_err(refused)?;
        let answers = |ask| runs.host.answer(ask);
        Ok(runs
            .it
            .click_in_settings(&account, what, about, answers)
            .await)
    };
    let turn = turns(&gateway).for_a_click().await;
    let ran = in_turn(turn, work).await;
    let did = clicks.did(&given, ran.unwrap_or_else(|error| Err(error.to_string())));
    let told = clicks.has_posted().then(|| told(&did));
    Ok(Ended { did, told })
}

fn told(extension: ExtensionId, does: &str, did: &Did) -> String {
    let does: String = does.chars().take(LONGEST_NAME).collect();
    let how = match did {
        Did::Done { nothing: true, .. } | Did::Refused { .. } | Did::Changed => "which did nothing",
        Did::Done { but: None, .. } => "which worked",
        Did::Done { .. } => "which worked in part",
        Did::MayHaveWorked { .. } => "which may have worked",
    };
    format!("clicked {does} in the settings of {extension}, {how}")
}

pub async fn click_in_settings(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInSettings,
) -> Result<Clicked> {
    let look = LookAtSettings {
        extension: asked.extension,
        at: asked.at.clone(),
        supports_copy: asked.supports_copy,
    };
    let (click, its) = (asked.click, receipt_of(&caller, &asked));
    let does = (gateway.clone(), caller.clone(), asked, its.clone());
    let does = move || in_its_settings(does.0, does.1, does.2, does.3);
    let did = once(gateway.clone(), caller.clone(), (click, its), does).await?;
    let now = look_at_settings(gateway, caller, look).await;
    Ok(clicked(did, now))
}

async fn in_an_artifact(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInArtifact,
    its: Receipt,
) -> Result<Ended> {
    let ClickInArtifact {
        artifact,
        extension,
        click,
        from,
        action: about,
        user_activation,
        ..
    } = asked;
    let seen = gateway.with(|core| {
        let view = core.view();
        let given = match Given::now(&view, &extension, Of::Artifact(artifact)) {
            Err(error) if is_gone(&error) => return Ok(None),
            given => given?,
        };
        if given.from != from {
            return Ok(None);
        }
        let id = extension.parse().ok();
        let sign_in = id.and_then(|id| view.index().state.resource_sign_in(id));
        Result::Ok(Some((given, sign_in)))
    });
    let Some((given, sign_in)) = seen? else {
        return Ok(Did::Changed.into());
    };
    let Action { does, about } = match action(about) {
        Ok(action) => action,
        Err(did) => return Ok(did.into()),
    };
    let About::Artifact(mut its_artifact) = given.about.clone() else {
        return Err(refused("it has no artifact view"));
    };
    let random: [u8; 32] = rand::random();
    let hex_key: String = random.iter().map(|b| format!("{b:02x}")).collect();
    its_artifact.idempotency_key = Some(hex_key);
    let hosts = its_artifact.hosts.clone();
    let clicks = Arc::new(InArtifact::new(
        (gateway.clone(), caller.clone()),
        (artifact, extension.clone()),
        (hosts, sign_in),
        (click, its, user_activation),
    ));
    let runs = (gateway.clone(), caller, given.clone(), clicks.clone());
    let what = does.clone();
    let work = move || async move {
        let runs = Runs::loads(
            runs.0,
            Some(runs.1.into()),
            runs.2,
            Clicks::InArtifact(runs.3),
        )?;
        let runs = runs.map_err(refused)?;
        let answers = |ask| runs.host.answer(ask);
        Ok(runs
            .it
            .click_in_artifact(&its_artifact, what, about, answers)
            .await)
    };
    let turn = turns(&gateway).for_a_click().await;
    let ran = in_turn(turn, work).await;
    let did = clicks.finalize(&given, ran.unwrap_or_else(|error| Err(error.to_string())))?;
    Ok(Ended::from(did))
}

pub async fn click_in_artifact(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInArtifact,
) -> Result<Clicked> {
    let look = LookAtArtifact {
        artifact: asked.artifact,
        extension: asked.extension.clone(),
        at: asked.at.clone(),
    };
    let (click, its) = (asked.click, receipt_of(&caller, &asked));
    let does = (gateway.clone(), caller.clone(), asked, its.clone());
    let does = move || in_an_artifact(does.0, does.1, does.2, does.3);
    let did = once(gateway.clone(), caller.clone(), (click, its), does).await?;
    let now = look_at_artifact(gateway, caller, look).await;
    Ok(clicked(did, now))
}
