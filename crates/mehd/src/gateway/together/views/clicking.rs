use super::{
    given::{About, Given, Of},
    host::Clicks,
    in_settings::InSettings,
    looking::{Runs, in_turn, is_mehs_own, look_at_panel, look_at_settings, turns, versions},
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result,
        components::views::{self, Receipt},
        shared::{access::Caller, account::refused},
        together::threads::{does_whats_clicked, use_panel},
    },
    now_ms,
};
use meh_extensions::Call;
use meh_link::api::{
    threads::UsePanel,
    views::{
        ClickInPanel, ClickInSettings, Clicked, Did, LookAtPanel, LookAtSettings, Looked, mark_of,
    },
};
use meh_proto::id::ClickId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    future::Future,
    sync::{Arc, Mutex},
};
use tracing::Instrument as _;

const NOBODY_KNOWS: &str = "meh stopped before it knew whether that worked";

#[derive(Deserialize)]
struct Action {
    does: String,
    #[serde(default)]
    about: Option<Value>,
}

fn action(its: Value) -> std::result::Result<Action, Did> {
    serde_json::from_value(its).map_err(|_| Did::Refused {
        why: "that button does nothing".to_owned(),
    })
}

fn receipt_of(caller: &Caller, asked: &impl Serialize) -> Receipt {
    Receipt {
        by: caller.device(),
        on: mark_of(asked),
        at_ms: now_ms(),
        did: None,
    }
}

async fn once<F>(
    gateway: Gateway,
    (click, its): (ClickId, Receipt),
    does: impl FnOnce() -> F + Send + 'static,
) -> Result<Did>
where
    F: Future<Output = Result<Did>> + Send + 'static,
{
    let works = async move {
        let alone = gateway.with(|core| {
            let mut view = core.view();
            view.mine_mut::<views::State>().clicking.of(click)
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
            None => does().await,
        }
    };
    let works = tokio::spawn(works.in_current_span()).await;
    works.map_err(|error| refused(error.to_string()))?
}

fn keeps(gateway: &Gateway, caller: &Caller, click: ClickId, its: Receipt) -> Result<()> {
    gateway.with(|core| core.act(caller, Keep::ForSure, |step| views::keeps(step, click, its)))
}

fn is_over(gateway: &Gateway, caller: &Caller, (click, its): (ClickId, Receipt), did: &Did) {
    let did = Some(did.clone());
    let kept = keeps(gateway, caller, click, Receipt { did, ..its });
    if let Err(error) = kept {
        meh_telemetry::report!(error, "couldn't keep what a click did");
    }
}

async fn in_mehs(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInPanel,
    its: Receipt,
) -> Result<Did> {
    let click = asked.click;
    keeps(&gateway, &caller, click, its.clone())?;
    let uses = UsePanel {
        thread: asked.thread,
        panel: asked.panel,
        action: asked.action,
    };
    let did = match use_panel(gateway.clone(), caller.clone(), uses).await {
        Ok(shown) => Did::Done {
            thread: None,
            says: shown.toast,
            but: None,
        },
        Err(error @ (GatewayError::CutOff(_) | GatewayError::TooSlow(_))) => Did::MayHaveWorked {
            why: error.to_string(),
        },
        Err(error) => Did::Refused {
            why: error.to_string(),
        },
    };
    is_over(&gateway, &caller, (click, its), &did);
    Ok(did)
}

async fn in_an_extensions(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInPanel,
    its: Receipt,
) -> Result<Did> {
    let ClickInPanel {
        thread,
        panel,
        click,
        from,
        action: about,
        at,
    } = asked;
    let versions = versions(&gateway, &caller, &panel, Of::Thread(thread)).await?;
    let seen = versions.into_iter().find(|(given, _)| given.from == from);
    let Some((given, of)) = seen else {
        return Ok(Did::Changed);
    };
    let Action { does, about } = match action(about) {
        Ok(action) => action,
        Err(did) => return Ok(did),
    };
    let said = Arc::<Mutex<Vec<_>>>::default();
    let runs = (gateway.clone(), caller.clone(), given.clone(), said.clone());
    let work = move || async move {
        let runs = Runs::loads(runs.0, runs.1, runs.2, Clicks::InPanel(runs.3))?;
        let runs = runs.map_err(refused)?;
        let About::Thread(its) = &runs.given.about else {
            return Err(refused("only a panel has buttons"));
        };
        let call = Call::Act {
            does,
            about: about.unwrap_or_default(),
            at: at.unwrap_or_default(),
        };
        let ran = runs.it.panel(its, &call, |ask| runs.host.answer(ask)).await;
        runs.left()?;
        Ok(ran.map(drop))
    };
    let turn = turns(&gateway).for_a_click().await;
    if let Err(why) = in_turn(turn, work).await? {
        return Ok(Did::Refused { why });
    }
    let said = std::mem::take(&mut *said.lock().unwrap());
    let done = |thread| Did::Done {
        thread,
        says: None,
        but: None,
    };
    let did = gateway.with(|core| {
        if !given.is_still(&core.view(), of) {
            return Ok(None);
        }
        let keeps = |step: &mut crate::gateway::Step, thread| {
            let did = Some(done(thread));
            views::keeps(step, click, Receipt { did, ..its })
        };
        does_whats_clicked(core, &caller, (thread, &panel), said, keeps).map(Some)
    });
    match did {
        Ok(Some(started)) => Ok(done(started)),
        Ok(None) => Ok(Did::Changed),
        Err(GatewayError::Worker(why)) => Ok(Did::Refused { why: why.words }),
        Err(error) => Err(error),
    }
}

pub async fn click_in_panel(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInPanel,
) -> Result<Clicked> {
    let is_mehs = is_mehs_own(&gateway, &caller, &asked.panel)?;
    let look = LookAtPanel {
        thread: asked.thread,
        panel: asked.panel.clone(),
        at: asked.at.clone(),
    };
    let (click, its) = (asked.click, receipt_of(&caller, &asked));
    let does = (gateway.clone(), caller.clone(), asked, its.clone());
    let does = move || async move {
        match is_mehs {
            true => in_mehs(does.0, does.1, does.2, does.3).await,
            false => in_an_extensions(does.0, does.1, does.2, does.3).await,
        }
    };
    let did = once(gateway.clone(), (click, its), does).await?;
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
) -> Result<Did> {
    let ClickInSettings {
        extension,
        inside,
        click,
        from,
        action: about,
        ..
    } = asked;
    let given = gateway.with(|core| Given::now(&core.view(), extension.as_str(), Of::Settings))?;
    if given.from != from {
        return Ok(Did::Changed);
    }
    let Action { does, about } = match action(about) {
        Ok(action) => action,
        Err(did) => return Ok(did),
    };
    let About::Account(account) = given.about.clone() else {
        return Err(refused("it has no settings"));
    };
    let mark = gateway.with(|core| {
        let view = core.view();
        let kept = view.index().state.extensions.get(extension.as_str());
        kept.map(|kept| kept.mark.clone()).unwrap_or_default()
    });
    let whose = (extension, account.sign_in.clone(), mark);
    let clicks = (click, inside, its.clone());
    let clicks = InSettings::new((gateway.clone(), caller.clone()), whose, clicks);
    let clicks = Arc::new(clicks);
    let runs = (gateway.clone(), caller.clone(), given, clicks.clone());
    let work = move || async move {
        let runs = Runs::loads(runs.0, runs.1, runs.2, Clicks::InSettings(runs.3))?;
        let runs = runs.map_err(refused)?;
        let answers = |ask| runs.host.answer(ask);
        Ok(runs
            .it
            .click_in_settings(&account, does, about, answers)
            .await)
    };
    let turn = turns(&gateway).for_a_click().await;
    let ran = in_turn(turn, work).await;
    let did = clicks.did(ran.unwrap_or_else(|error| Err(error.to_string())));
    is_over(&gateway, &caller, (click, its), &did);
    Ok(did)
}

pub async fn click_in_settings(
    gateway: Gateway,
    caller: Caller,
    asked: ClickInSettings,
) -> Result<Clicked> {
    let look = LookAtSettings {
        extension: asked.extension,
        at: asked.at.clone(),
    };
    let (click, its) = (asked.click, receipt_of(&caller, &asked));
    let does = (gateway.clone(), caller.clone(), asked, its.clone());
    let does = move || in_its_settings(does.0, does.1, does.2, does.3);
    let did = once(gateway.clone(), (click, its), does).await?;
    let now = look_at_settings(gateway, caller, look).await;
    Ok(clicked(did, now))
}
