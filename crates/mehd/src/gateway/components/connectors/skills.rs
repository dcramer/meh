#[cfg(test)]
mod tests;

use super::{
    State,
    copies::{self, IsTurned},
    serving, trying, was_removed,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View,
        shared::{access::Caller, sign_ins},
    },
    mcp::{
        Answer,
        skills::{NotWhole, SHEET, Whole},
    },
    packs::{as_shown, as_text, is_a_name},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_link::{
    answer::read,
    api::{
        Lent,
        connector_skills::{
            ConnectorSkill, Difference, FileToReview, GetConnectorSkill, GetConnectorSkillFile,
            ListedSkill, SkillFile, SkillToReview, Standing, TurnConnectorSkill,
        },
        mcp::AskConnector,
        order::{FileOfSkill, What, WholeSkill},
        tools::ConnectorTools,
    },
    place,
    shared::{AgreedSkill, NewerSkill, SkillsFrom, State as Settings, Whose},
};
use meh_proto::id::{ConnectorId, DeviceId};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;

const ANSWERS_WITHIN: Duration = Duration::from_secs(2 * 60);
const COPIED_WITHIN: Duration = Duration::from_secs(30);
const TOOK_TOO_LONG: &str = "its connector took too long to send its files";
pub(super) const NOBODY_ONLINE: &str = "no device that could use it is online";
const ODD_NAME: &str = "it has a name that no agent can use";
const NOT_LISTED: &str = "its connector doesn't have that skill any more";
const CHANGED_SINCE: &str = "it changed just now. Look at it again";
const HAS_NO_SUM: &str = "its files can change at any time, so nobody can say yes to them";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct OfOne {
    all: Vec<ListedSkill>,
    pub has_more: bool,
}

pub(super) type Listed = BTreeMap<Whose, Arc<OfOne>>;

impl From<&ConnectorTools> for OfOne {
    fn from(its: &ConnectorTools) -> Self {
        Self {
            all: its.skills.clone(),
            has_more: its.has_more_skills,
        }
    }
}

pub(super) fn learned_before(view: &mut View) {
    let settings = &view.index().state;
    let all = serving::everyone(settings).filter_map(|whose| {
        let its = super::requests::tools_there(view, whose).ok()?;
        Some((whose, Arc::new(OfOne::from(&its))))
    });
    let all: Listed = all.collect();
    view.mine_mut::<State>().skills = all;
}

enum Now {
    IsTheSame,
    IsNewer(ListedSkill),
    CanChange,
}

pub(super) fn learn(step: &mut Step, whose: Whose, tools: &ConnectorTools) -> Result<()> {
    let is_a_service = serving::of(step.settings(), whose).is_some();
    let agreed = step.settings().agreed_skills_of(whose);
    let on = agreed.filter(|(_, agreed)| agreed.is_on());
    let now = on.filter_map(|(uri, agreed)| {
        let its = tools.skills.iter().find(|its| its.uri == uri)?;
        let now = match &its.sum {
            None if is_a_service => Now::CanChange,
            None => return None,
            Some(sum) if !agreed.covers(Some(sum)) => Now::IsNewer(its.clone()),
            Some(_) if is_a_service && agreed.newer.is_some() => Now::IsTheSame,
            Some(_) => return None,
        };
        Some((uri.to_owned(), now))
    });
    for (uri, now) in now.collect::<Vec<_>>() {
        match now {
            Now::IsTheSame => step.edit(|state| {
                if let Some(its) = one_of(state, whose, &uri) {
                    its.newer = None;
                }
                Ok(())
            })?,
            Now::IsNewer(its) => {
                waits(step, whose, its)?;
            }
            Now::CanChange => goes(step, whose, &uri, "its files can change at any time now")?,
        }
    }
    let listed = Arc::new(OfOne::from(tools));
    step.change(move |state: &mut State| drop(state.skills.insert(whose, listed)));
    Ok(())
}

pub(super) fn are_gone(step: &mut Step, whose: Whose, gone: &BTreeSet<String>) -> Result<()> {
    let agreed = step.settings().agreed_skills.get(&whose);
    let is_agreed = |uri: &&String| agreed.is_some_and(|its| its.contains_key(*uri));
    let gone: Vec<_> = gone.iter().filter(is_agreed).cloned().collect();
    let mut gone = gone.iter();
    gone.try_for_each(|uri| goes(step, whose, uri, "its connector doesn't have it any more"))
}

fn one_of<'a>(state: &'a mut Settings, whose: Whose, uri: &str) -> Option<&'a mut AgreedSkill> {
    state.agreed_skills.get_mut(&whose)?.get_mut(uri)
}

fn called(step: &Step, whose: Whose, uri: &str) -> Result<String> {
    let connector = sign_ins::name(step.settings(), whose)?;
    let agreed = step.settings().agreed_skills.get(&whose);
    let name = agreed.and_then(|its| Some(&its.get(uri)?.name));
    Ok(format!(
        "{} from {connector}",
        name.map_or(uri, |name| name)
    ))
}

fn waits(step: &mut Step, whose: Whose, now: ListedSkill) -> Result<()> {
    let ListedSkill {
        uri,
        about,
        sum,
        files,
        ..
    } = now;
    let agreed = step.settings().agreed_skills.get(&whose);
    let agreed = agreed.and_then(|its| its.get(&uri));
    let (Some(agreed), Some(sum)) = (agreed, sum) else {
        return Ok(());
    };
    let since_ms = match agreed.newer.as_ref().filter(|newer| newer.sum == sum) {
        Some(newer) if (&newer.about, &newer.files) == (&about, &files) => return Ok(()),
        Some(newer) => newer.since_ms,
        None => {
            let its = called(step, whose, &uri)?;
            step.log(format!("found a new version of {its}"));
            step.now_ms()
        }
    };
    let newer = NewerSkill {
        sum,
        about,
        files,
        since_ms,
    };
    step.edit(|state| {
        if let Some(agreed) = one_of(state, whose, &uri) {
            agreed.newer = Some(newer);
        }
        Ok(())
    })
}

fn goes(step: &mut Step, whose: Whose, uri: &str, why: &str) -> Result<()> {
    let its = called(step, whose, uri)?;
    step.log(format!("turned {its} off: {why}"));
    step.edit(|state| {
        if let Some(all) = state.agreed_skills.get_mut(&whose) {
            all.remove(uri);
        }
        state.agreed_skills.retain(|_, its| !its.is_empty());
        Ok(())
    })
}

pub(super) fn turns_off_since(step: &mut Step, whose: Whose, uri: &str, why: &str) -> Result<()> {
    let now_ms = step.now_ms();
    let its = called(step, whose, uri)?;
    step.log(format!("turned {its} off: {why}"));
    step.edit(|state| {
        if let Some(agreed) = one_of(state, whose, uri) {
            (agreed.changed_ms, agreed.newer) = (Some(now_ms), None);
        }
        Ok(())
    })
}

pub(super) fn differs(gateway: &Gateway, worker: DeviceId, asked: &AskConnector) -> Answer {
    gateway.with(|core| {
        let whose = {
            let view = core.view();
            let project = serving::runs_there(&view, worker, asked.thread)?;
            let all = crate::connectors::serving(&view.index().state, project, vec![], None);
            let its = all.into_iter().find(|its| its.leads() == asked.connector);
            its.and_then(|its| its.whose())
                .ok_or_else(|| was_removed().to_string())?
        };
        if serving::of(&core.view().index().state, whose).is_some() {
            trying::looks_later(&mut core.view(), whose);
        }
        Ok(json!({}))
    })
}

pub(super) fn forget(step: &mut Step) {
    let there: BTreeSet<_> = serving::everyone(step.settings())
        .chain(step.unread())
        .collect();
    step.change(move |state: &mut State| {
        state.skills.retain(|whose, _| there.contains(whose));
    });
}

fn newer<'a>(view: &View, whose: Whose, its: &'a AgreedSkill) -> Option<&'a NewerSkill> {
    let newer = its.newer.as_ref().filter(|_| its.is_on())?;
    copies::has_pending(view, whose, &newer.sum).then_some(newer)
}

pub(super) fn shown(view: &View, whose: Whose) -> Vec<ConnectorSkill> {
    let (settings, state) = (&view.index().state, view.mine::<State>());
    let agreed: BTreeMap<_, _> = settings.agreed_skills_of(whose).collect();
    let listed = state.skills.get(&whose).map_or(&[][..], |its| &its.all);
    let names: BTreeSet<_> = listed.iter().map(|its| &*its.uri).collect();
    let there = listed.iter().map(|its| {
        let agreed = agreed.get(&*its.uri).copied();
        let as_agreed = agreed.filter(|its| its.newer.is_some());
        let newer = agreed.and_then(|agreed| newer(view, whose, agreed));
        ConnectorSkill {
            uri: its.uri.clone(),
            name: agreed.map_or(&its.name, |its| &its.name).clone(),
            about: as_agreed.map_or(&its.about, |its| &its.about).clone(),
            standing: standing(agreed, its.sum.is_some()),
            newer_ms: newer.map(|its| its.since_ms),
            sum: newer.map_or_else(|| its.sum.clone(), |its| Some(its.sum.clone())),
        }
    });
    let gone = agreed.iter().filter(|(uri, _)| !names.contains(*uri));
    let gone = gone.map(|(uri, its)| {
        let newer = newer(view, whose, its);
        ConnectorSkill {
            uri: (*uri).to_owned(),
            name: its.name.clone(),
            about: its.about.clone(),
            standing: standing(Some(its), true),
            newer_ms: newer.map(|its| its.since_ms),
            sum: newer.map(|its| its.sum.clone()),
        }
    });
    let mut all: Vec<_> = there.chain(gone).collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

fn standing(agreed: Option<&AgreedSkill>, is_fixed: bool) -> Standing {
    match agreed.map(|its| its.changed_ms) {
        Some(Some(since_ms)) => Standing::Changed { since_ms },
        Some(None) => Standing::On,
        None if is_fixed => Standing::Off,
        None => Standing::CantBeUsed,
    }
}

fn listed(settings: &Settings, state: &State, whose: Whose, uri: &str) -> Result<ListedSkill> {
    let agreed = settings.agreed_skills.get(&whose);
    let agreed = agreed.and_then(|its| its.get(uri));
    let waiting = agreed.and_then(|its| {
        let newer = its.newer.clone().filter(|_| its.is_on())?;
        Some(ListedSkill {
            uri: uri.to_owned(),
            name: its.name.clone(),
            about: newer.about,
            sum: Some(newer.sum),
            files: newer.files,
        })
    });
    let listed = state.skills.get(&whose);
    let listed = listed.and_then(|its| its.all.iter().find(|its| its.uri == uri));
    waiting
        .or_else(|| listed.cloned())
        .ok_or_else(|| GatewayError::Worker(NOT_LISTED.into()))
}

fn to_review(view: &View, whose: Whose, uri: &str) -> Result<ListedSkill> {
    let (settings, state) = (&view.index().state, view.mine::<State>());
    let agreed = settings.agreed_skills.get(&whose);
    let agreed = agreed
        .and_then(|its| its.get(uri))
        .filter(|its| its.is_on());
    let Some(agreed) =
        agreed.filter(|its| its.newer.is_some() && newer(view, whose, its).is_none())
    else {
        return listed(settings, state, whose, uri);
    };
    Ok(ListedSkill {
        uri: uri.to_owned(),
        name: agreed.name.clone(),
        about: agreed.about.clone(),
        sum: agreed.sums.first().cloned(),
        files: agreed.files.clone(),
    })
}

async fn catches_up(gateway: &Gateway, whose: Whose, uri: &str) {
    if !gateway.with(|core| is_behind(&core.view(), whose, uri)) {
        return;
    }
    let looks = gateway.with(|core| trying::now_for_itself(&mut core.view(), whose));
    let _ = timeout(ANSWERS_WITHIN, looks.ends()).await;
}

fn is_behind(view: &View, whose: Whose, uri: &str) -> bool {
    let settings = &view.index().state;
    let mut agreed = settings.agreed_skills_of(whose);
    let is_new = |agreed: &AgreedSkill| !agreed.is_on() || agreed.newer.is_some();
    let agreed = agreed.find(|(its, agreed)| *its == uri && is_new(agreed));
    let is_still_the_old_one = |(_, agreed): (_, &AgreedSkill)| {
        let its = listed(settings, view.mine(), whose, uri);
        its.is_ok_and(|its| agreed.covers(its.sum.as_deref()))
    };
    agreed.is_some_and(is_still_the_old_one)
}

pub(super) async fn get_connector_skill(
    gateway: Gateway,
    caller: Caller,
    asked: GetConnectorSkill,
) -> Result<SkillToReview> {
    let GetConnectorSkill {
        connector: whose,
        uri,
    } = asked;
    catches_up(&gateway, whose, &uri).await;
    let its = gateway.with(|core| to_review(&core.view(), whose, &uri))?;
    let sum = its
        .sum
        .clone()
        .ok_or_else(|| GatewayError::Worker(HAS_NO_SUM.into()))?;
    let sheet = file(&gateway, &caller, whose, (&uri, &sum, SHEET)).await?;
    gateway.with(|core| {
        let view = core.view();
        let now = to_review(&view, whose, &uri)?;
        if now.sum.as_ref() != Some(&sum) {
            return Err(GatewayError::Worker(CHANGED_SINCE.into()));
        }
        let agreed = view.index().state.agreed_skills.get(&whose);
        let agreed = agreed.and_then(|its| its.get(&uri));
        Ok(SkillToReview {
            files: files(&now, agreed),
            name: now.name,
            about: now.about,
            sum,
            sheet,
        })
    })
}

pub(super) async fn get_connector_skill_file(
    gateway: Gateway,
    caller: Caller,
    asked: GetConnectorSkillFile,
) -> Result<SkillFile> {
    let GetConnectorSkillFile {
        connector,
        uri,
        sum,
        path,
    } = asked;
    let text = file(&gateway, &caller, connector, (&uri, &sum, &path)).await?;
    Ok(SkillFile { text })
}

async fn file(
    gateway: &Gateway,
    caller: &Caller,
    whose: Whose,
    (uri, sum, path): (&str, &str, &str),
) -> Result<String> {
    let is_a_service =
        gateway.with(|core| serving::of(&core.view().index().state, whose).is_some());
    let copy = copies::read_for_review(gateway, whose, (uri, sum)).await?;
    if let Some((whole, hidden)) = copy {
        let said = |why: String| GatewayError::Worker(why.into());
        let text = as_text(whole.file(path).map_err(said)?.to_vec()).map_err(said)?;
        return Ok(as_shown(&hidden.out_of(&text)));
    }
    let text = match (is_a_service, whose) {
        (false, Whose::Connector(connector)) => {
            let asks = |lent| {
                FileOfSkill {
                    connector,
                    uri: uri.to_owned(),
                    sum: sum.to_owned(),
                    path: path.to_owned(),
                    lent,
                }
                .into()
            };
            let reads = |said| Ok(read::<FileOfSkill>(said)?);
            on_a_device(gateway, Some(caller), connector, asks, reads).await?
        }
        _ => serving::file_of_a_skill(gateway, whose, uri, sum, path).await?,
    };
    Ok(as_shown(&text))
}

fn files(now: &ListedSkill, agreed: Option<&AgreedSkill>) -> Vec<FileToReview> {
    let before = agreed.map(|its| &its.files);
    let since = |path: &String, sum: &String| match before.map(|its| its.get(path)) {
        None => Difference::Nothing,
        Some(None) => Difference::New,
        Some(Some(was)) if was == sum => Difference::Nothing,
        Some(Some(_)) => Difference::Changed,
    };
    let there = now.files.iter().map(|(path, sum)| FileToReview {
        path: path.clone(),
        since_last_time: since(path, sum),
    });
    let gone = before.into_iter().flatten();
    let gone = gone.filter(|(path, _)| !now.files.contains_key(*path));
    let gone = gone.map(|(path, _)| FileToReview {
        path: path.clone(),
        since_last_time: Difference::Gone,
    });
    there.chain(gone).collect()
}

pub(super) fn that_have_it(view: &View, connector: ConnectorId) -> Vec<DeviceId> {
    let looked = place::looked_at_its_tools(view.index(), connector);
    let looked = looked.into_iter().map(|(worker, _)| worker);
    let needs_a_secret = trying::lent(view, connector).is_ok_and(|lent| !lent.0.is_empty());
    let may_have_it = trying::who_can(view, connector, needs_a_secret);
    looked
        .filter(|worker| may_have_it.contains(worker))
        .collect()
}

async fn on_a_device<T>(
    gateway: &Gateway,
    caller: Option<&Caller>,
    connector: ConnectorId,
    asks: impl Fn(Lent) -> What,
    reads: impl Fn(Value) -> Result<T>,
) -> Result<T> {
    let workers = gateway.with(|core| that_have_it(&core.view(), connector));
    let mut why_not = GatewayError::Worker(NOBODY_ONLINE.into());
    for worker in workers {
        let lent = gateway.with(|core| {
            let view = core.view();
            let still_has_it = that_have_it(&view, connector).contains(&worker);
            still_has_it.then(|| trying::lent(&view, connector))
        });
        let Some(lent) = lent.transpose()? else {
            continue;
        };
        let said = gateway.ask_device(caller, worker, None, asks(lent), ANSWERS_WITHIN);
        match said.await.and_then(&reads) {
            Ok(its) => return Ok(its),
            Err(error) => why_not = error,
        }
    }
    Err(why_not)
}

pub(super) fn can_send(view: &View, whose: Whose) -> bool {
    let is_a_service = serving::of(&view.index().state, whose).is_some();
    let on_a_device = |id| !that_have_it(view, id).is_empty();
    is_a_service || whose.connector().is_some_and(on_a_device)
}

pub(super) async fn whole(
    gateway: &Gateway,
    whose: Whose,
    uri: &str,
    sum: &str,
) -> std::result::Result<Whole, NotWhole> {
    let is_a_service =
        gateway.with(|core| serving::of(&core.view().index().state, whose).is_some());
    let (false, Whose::Connector(connector)) = (is_a_service, whose) else {
        return serving::whole_skill(gateway, whose, uri, sum).await;
    };
    let asks = |lent| {
        let (uri, sum) = (uri.to_owned(), sum.to_owned());
        WholeSkill {
            connector,
            uri,
            sum,
            lent,
        }
        .into()
    };
    let reads = |said| {
        let isnt_it = |why: String| GatewayError::Worker(why.into());
        let written = STANDARD.decode(read::<WholeSkill>(said)?);
        let written = written.map_err(|error| isnt_it(error.to_string()))?;
        Whole::read(&written, sum).map_err(|error| isnt_it(error.to_string()))
    };
    let whole = on_a_device(gateway, None, connector, asks, reads).await;
    whole.map_err(|why| NotWhole::Because(why.to_string().into()))
}

pub(super) async fn turn_connector_skill(
    gateway: Gateway,
    caller: Caller,
    asked: TurnConnectorSkill,
) -> Result<()> {
    let TurnConnectorSkill {
        connector: whose,
        uri,
        agreed_to,
    } = asked;
    let Some(sum) = agreed_to else {
        let turns_off = |step: &mut Step| turns_off(step, whose, &uri);
        return gateway.with(|core| core.act(&caller, Keep::ForSure, turns_off));
    };
    let turned = IsTurned::begins(&gateway, whose, &uri, &sum);
    let gets_it = async {
        catches_up(&gateway, whose, &uri).await;
        gateway.with(|core| {
            let view = core.view();
            let listed = listed(&view.index().state, view.mine(), whose, &uri)?;
            is_that_one(&listed, &sum)
        })?;
        turned.has_its_copy().await
    };
    let has_it = timeout(COPIED_WITHIN, gets_it).await;
    has_it.map_err(|_| GatewayError::Worker(TOOK_TOO_LONG.into()))??;
    gateway.with(|core| {
        turned.still_is(&core.view())?;
        core.act(&caller, Keep::ForSure, |step| {
            turns_on(step, whose, uri, sum, &turned)
        })
    })
}

fn is_that_one(listed: &ListedSkill, sum: &str) -> Result<()> {
    match listed.sum.as_deref() == Some(sum) {
        true => Ok(()),
        false => Err(GatewayError::Worker(CHANGED_SINCE.into())),
    }
}

fn turns_on(
    step: &mut Step,
    whose: Whose,
    uri: String,
    sum: String,
    turned: &IsTurned,
) -> Result<()> {
    let connector = sign_ins::name(step.settings(), whose)?;
    let its = listed(step.settings(), step.mine(), whose, &uri)?;
    is_that_one(&its, &sum)?;
    if !is_a_name(&its.name) {
        return Err(GatewayError::Worker(ODD_NAME.into()));
    }
    turned.is_agreed_to(step)?;
    let has_versions = serving::of(step.settings(), whose).is_none();
    step.log(format!("turned {} from {connector} on", its.name));
    step.edit(|state| {
        let all = state.agreed_skills.entry(whose).or_default();
        let before = all.remove(&uri);
        let name = before.as_ref().map_or(its.name, |its| its.name.clone());
        all.retain(|_, other| other.name != name);
        let mut sums = before.map(|its| its.sums).unwrap_or_default();
        if !has_versions {
            sums.clear();
        }
        sums.insert(sum);
        let agreed = AgreedSkill {
            name,
            about: its.about,
            sums,
            files: its.files,
            changed_ms: None,
            newer: None,
        };
        all.insert(uri, agreed);
        Ok(())
    })
}

fn turns_off(step: &mut Step, whose: Whose, uri: &str) -> Result<()> {
    copies::is_turned_off(step, whose, uri);
    let connector = sign_ins::name(step.settings(), whose)?;
    let from = SkillsFrom::Connector(whose);
    let is_wanted = {
        let mut wanted = step.settings().wanted_skills();
        wanted.any(|(its, which, _)| (its, which) == (&from, uri))
    };
    let agreed = step.settings().agreed_skills.get(&whose);
    let agreed = agreed.and_then(|its| its.get(uri));
    if agreed.is_none() && !is_wanted {
        return Ok(());
    }
    let listed = step.mine::<State>().skills.get(&whose);
    let listed = listed.and_then(|its| its.all.iter().find(|its| its.uri == uri));
    let name = agreed.map(|its| &its.name).or(listed.map(|its| &its.name));
    let name = name.map_or_else(|| uri.to_owned(), String::clone);
    step.log(format!("turned {name} from {connector} off"));
    step.edit(|state| {
        state.leaves_skill_off(&from, uri);
        if let Some(its) = state.agreed_skills.get_mut(&whose) {
            its.remove(uri);
        }
        state.agreed_skills.retain(|_, its| !its.is_empty());
        Ok(())
    })
}

pub(super) fn with_some(view: &View) -> BTreeSet<Whose> {
    let listed = view.mine::<State>().skills.iter();
    let have_some = listed.filter(|(_, its)| !its.all.is_empty() || its.has_more);
    let agreed = view.index().state.agreed_skills.keys();
    have_some
        .map(|(whose, _)| whose)
        .chain(agreed)
        .copied()
        .collect()
}

pub(super) fn is_there(settings: &Settings, whose: Whose) -> Result<()> {
    let is_there = match whose {
        Whose::Connector(id) => settings.connectors.contains_key(&id),
        Whose::Extension(_) => serving::of(settings, whose).is_some(),
    };
    is_there.then_some(()).ok_or_else(was_removed)
}
