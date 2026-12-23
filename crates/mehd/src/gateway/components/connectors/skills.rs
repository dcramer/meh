#[cfg(test)]
mod tests;

use super::{State, serving, trying, was_removed};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        shared::{access::Caller, sign_ins},
    },
    mcp::{Answer, skills::SHEET},
    packs::as_shown,
};
use meh_link::{
    answer::read,
    api::{
        connector_skills::{
            ConnectorSkill, Difference, FileToReview, GetConnectorSkill, GetConnectorSkillFile,
            ListedSkill, SkillFile, SkillToReview, Standing, TurnConnectorSkill,
        },
        mcp::AskConnector,
        order::FileOfSkill,
        tools::ConnectorTools,
    },
    place, seen,
    shared::{AgreedSkill, SkillsFrom, State as Settings, Whose},
};
use meh_proto::id::{ConnectorId, DeviceId};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;

const ANSWERS_WITHIN: Duration = Duration::from_secs(2 * 60);
const TOOK_TOO_LONG: &str = "its connector took too long to send its files";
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

pub(super) fn learn(step: &mut Step, whose: Whose, tools: &ConnectorTools) -> Result<()> {
    let is_new = |uri: &str, agreed: &AgreedSkill| {
        let its = tools.skills.iter().find(|its| its.uri == uri);
        agreed.is_on() && its.is_some_and(|its| !agreed.covers(its.sum.as_deref()))
    };
    let agreed = step.settings().agreed_skills_of(whose);
    let changed = agreed.filter(|(uri, agreed)| is_new(uri, agreed));
    let changed: Vec<_> = changed.map(|(uri, _)| uri.to_owned()).collect();
    for uri in changed {
        turns_off_since(step, whose, &uri, "it changed")?;
    }
    let listed = Arc::new(OfOne::from(tools));
    step.change(move |state: &mut State| drop(state.skills.insert(whose, listed)));
    Ok(())
}

fn turns_off_since(step: &mut Step, whose: Whose, uri: &str, why: &str) -> Result<()> {
    let now_ms = step.now_ms();
    let connector = sign_ins::name(step.settings(), whose)?;
    let agreed = step.settings().agreed_skills.get(&whose);
    let Some(agreed) = agreed.and_then(|its| its.get(uri)) else {
        return Ok(());
    };
    step.log(format!(
        "turned {} from {connector} off: {why}",
        agreed.name
    ));
    step.edit(|state| {
        let its = state.agreed_skills.entry(whose).or_default().get_mut(uri);
        if let Some(agreed) = its {
            agreed.changed_ms = Some(now_ms);
        }
        Ok(())
    })
}

#[derive(Deserialize)]
struct Differs {
    uri: String,
    sums: BTreeSet<String>,
    why: String,
}

pub(super) fn differs(
    gateway: &Gateway,
    worker: DeviceId,
    asked: &AskConnector,
    params: Value,
) -> Answer {
    let its: Differs = serde_json::from_value(params).map_err(|error| error.to_string())?;
    gateway.with(|core| {
        let whose = {
            let view = core.view();
            let project = serving::runs_there(&view, worker, asked.thread)?;
            let all = crate::connectors::serving(&view.index().state, project, vec![], None);
            let its = all.into_iter().find(|its| its.leads() == asked.connector);
            its.and_then(|its| its.whose())
                .ok_or_else(|| was_removed().to_string())?
        };
        let is_what_it_had = |state: &Settings| {
            let mut all = state.agreed_skills_of(whose);
            all.any(|(uri, agreed)| uri == its.uri && agreed.is_on() && agreed.sums == its.sums)
        };
        if is_what_it_had(&core.view().index().state) {
            let why = seen::on_one_line(&its.why);
            let turned = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                turns_off_since(step, whose, &its.uri, &why)
            });
            turned.map_err(|error| error.to_string())?;
        }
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
    step.change(move |state: &mut State| state.skills.retain(|whose, _| there.contains(whose)));
}

pub(super) fn shown(settings: &Settings, listed: &Listed, whose: Whose) -> Vec<ConnectorSkill> {
    let agreed: BTreeMap<_, _> = settings.agreed_skills_of(whose).collect();
    let listed = listed.get(&whose).map_or(&[][..], |its| &its.all);
    let names: BTreeSet<_> = listed.iter().map(|its| &*its.uri).collect();
    let there = listed.iter().map(|its| {
        let agreed = agreed.get(&*its.uri);
        ConnectorSkill {
            uri: its.uri.clone(),
            name: agreed.map_or(&its.name, |its| &its.name).clone(),
            about: its.about.clone(),
            standing: standing(agreed.copied(), its.sum.is_some()),
            sum: its.sum.clone(),
        }
    });
    let gone = agreed.iter().filter(|(uri, _)| !names.contains(*uri));
    let gone = gone.map(|(uri, its)| ConnectorSkill {
        uri: (*uri).to_owned(),
        name: its.name.clone(),
        about: its.about.clone(),
        standing: standing(Some(its), true),
        sum: None,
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

fn listed(view: &View, whose: Whose, uri: &str) -> Result<ListedSkill> {
    let its = view.mine::<State>().skills.get(&whose);
    let its = its.and_then(|its| its.all.iter().find(|its| its.uri == uri));
    its.cloned()
        .ok_or_else(|| GatewayError::Worker(NOT_LISTED.into()))
}

async fn catches_up(gateway: &Gateway, caller: &Caller, whose: Whose, uri: &str) -> Result<()> {
    let is_behind = || gateway.with(|core| is_behind(&core.view(), whose, uri));
    if !is_behind() {
        return Ok(());
    }
    let looks = async {
        if gateway.with(|core| serving::of(&core.view().index().state, whose).is_some()) {
            serving::look_again(gateway, whose).await?;
        }
        if !is_behind() {
            return Ok(());
        }
        let its = gateway.with(|core| listed(&core.view(), whose, uri))?;
        let sum = its.sum.unwrap_or_default();
        for path in its.files.keys() {
            file(gateway, caller, whose, (uri, &sum, path)).await?;
        }
        Ok(())
    };
    let took_too_long = |_| Err(GatewayError::Worker(TOOK_TOO_LONG.into()));
    timeout(ANSWERS_WITHIN, looks)
        .await
        .unwrap_or_else(took_too_long)
}

fn is_behind(view: &View, whose: Whose, uri: &str) -> bool {
    let settings = &view.index().state;
    let mut agreed = settings.agreed_skills_of(whose);
    let agreed = agreed.find(|(its, agreed)| *its == uri && !agreed.is_on());
    let is_still_the_old_one = |(_, agreed): (_, &AgreedSkill)| {
        listed(view, whose, uri).is_ok_and(|its| agreed.covers(its.sum.as_deref()))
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
    catches_up(&gateway, &caller, whose, &uri).await?;
    let its = gateway.with(|core| listed(&core.view(), whose, &uri))?;
    let sum = its
        .sum
        .clone()
        .ok_or_else(|| GatewayError::Worker(HAS_NO_SUM.into()))?;
    let sheet = file(&gateway, &caller, whose, (&uri, &sum, SHEET)).await?;
    gateway.with(|core| {
        let view = core.view();
        let now = listed(&view, whose, &uri)?;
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
    let text = match (is_a_service, whose) {
        (false, Whose::Connector(id)) => on_a_device(gateway, caller, id, (uri, sum, path)).await?,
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

async fn on_a_device(
    gateway: &Gateway,
    caller: &Caller,
    connector: ConnectorId,
    (uri, sum, path): (&str, &str, &str),
) -> Result<String> {
    let (worker, lent) = gateway.with(|core| {
        let view = core.view();
        let looked = place::looked_at_its_tools(view.index(), connector);
        let mut looked = looked.into_iter().map(|(worker, _)| worker);
        let online = view.linked();
        let worker = looked.find(|worker| online.contains(worker));
        let nobody = "no device that could use it is online";
        let worker = worker.ok_or_else(|| GatewayError::Worker(nobody.into()))?;
        Result::Ok((worker, trying::lent(&view, connector)?))
    })?;
    let what = FileOfSkill {
        connector,
        uri: uri.to_owned(),
        sum: sum.to_owned(),
        path: path.to_owned(),
        lent,
    };
    let said = gateway.ask_device(caller, worker, None, what.into(), ANSWERS_WITHIN);
    Ok(read::<FileOfSkill>(said.await?)?)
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
    if agreed_to.is_some() {
        catches_up(&gateway, &caller, whose, &uri).await?;
    }
    gateway.with(|core| {
        core.act(&caller, Keep::ForSure, |step| match agreed_to {
            Some(sum) => turns_on(step, whose, uri, sum),
            None => turns_off(step, whose, &uri),
        })
    })
}

fn turns_on(step: &mut Step, whose: Whose, uri: String, sum: String) -> Result<()> {
    let connector = sign_ins::name(step.settings(), whose)?;
    let listed = step.mine::<State>().skills.get(&whose);
    let its = listed.and_then(|its| its.all.iter().find(|its| its.uri == uri));
    let its = its.ok_or_else(|| GatewayError::Worker(NOT_LISTED.into()))?;
    if its.sum.as_ref() != Some(&sum) {
        return Err(GatewayError::Worker(CHANGED_SINCE.into()));
    }
    let its = its.clone();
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
        };
        all.insert(uri, agreed);
        Ok(())
    })
}

fn turns_off(step: &mut Step, whose: Whose, uri: &str) -> Result<()> {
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
