use super::{State, serving, skills, state::show_each};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        base::work::{Did, Every, Failed, Job, Next},
        shared::{
            access::Caller,
            coming::{Coming, NOBODY_FINISHES, is_coming},
            mismatches, sign_ins,
        },
    },
    mcp::{
        Hidden,
        skills::{NotWhole, Whole},
    },
    now_ms,
    packs::{Saved, is_a_sum},
};
use meh_link::{
    api::{
        mismatches::Mismatch,
        work::{Key, Kind},
    },
    icons::sum_of,
    shared::{AgreedSkill, AgreedSkills, SkillsFrom, Whose},
};
use meh_proto::id::DeviceId;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use tokio::task::JoinSet;
use tracing::Instrument;

const MOST_KEPT: u64 = 1024 * 1024 * 1024;
const LONGEST_FETCH: Duration = Duration::from_secs(3 * 60);
const LONGEST_TIDY: Duration = Duration::from_secs(60);
const DAILY: Duration = Duration::from_secs(24 * 60 * 60);
const NO_ROOM: &str =
    "the gateway already keeps 1 GB of skills from connectors. Turn one off first";
const GONE: &str = "this device doesn't use that skill any more";
const ANOTHER: &str = "its connector sent another skill";
const ITS_OFF: &str = "somebody just changed it";

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Copies {
    folder: PathBuf,
    there: BTreeMap<String, u64>,
    turning: BTreeMap<(Whose, String), Turning>,
    senders: BTreeMap<Key, BTreeSet<DeviceId>>,
}

#[derive(Clone, Debug, PartialEq)]
struct Turning {
    id: u64,
    sum: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Lacks {
    whose: Whose,
    uri: String,
    sum: String,
    kept_as: String,
}

impl Lacks {
    fn agreed(whose: Whose, uri: &str, sum: &str) -> Self {
        Self {
            whose,
            uri: uri.to_owned(),
            sum: sum.to_owned(),
            kept_as: agreed_as(whose, sum),
        }
    }

    fn pending(view: &View, whose: Whose, uri: &str, sum: &str) -> Self {
        Self {
            kept_as: pending_as(view, whose, sum),
            ..Self::agreed(whose, uri, sum)
        }
    }

    fn key(&self) -> Key {
        Key::new(Kind::ConnectorSkills, self.kept_as.clone())
    }

    fn is_agreed(&self) -> bool {
        self.kept_as == agreed_as(self.whose, &self.sum)
    }
}

pub(super) fn agreed_as(whose: Whose, sum: &str) -> String {
    sum_of(format!("{whose}/{sum}").as_bytes())
}

pub(super) fn pending_as(view: &View, whose: Whose, sum: &str) -> String {
    let settings = &view.index().state;
    let connector = whose
        .connector()
        .and_then(|id| settings.connectors.get(&id));
    let service = || serving::of(settings, whose).map(|its| its.key());
    let leads_to = connector.map(|its| its.server.mark()).or_else(service);
    let sign_in = sign_ins::of(view, whose);
    let is_signed_in = sign_in.is_some();
    let since_ms = sign_in.and_then(|its| its.since_ms);
    let came_from = (whose.to_string(), sum, leads_to, is_signed_in, since_ms);
    sum_of(&serde_json::to_vec(&came_from).unwrap_or_default())
}

fn tidying() -> Key {
    Key::new(Kind::ConnectorSkills, "")
}

impl Copies {
    pub(super) fn load(home: &Path) -> io::Result<Self> {
        let folder = home.join("skills/connectors");
        let mut there = BTreeMap::new();
        for file in list(&folder)? {
            match is_coming(&file.name) {
                true => fs::remove_file(folder.join(&file.name))?,
                false => drop(there.insert(file.name, file.size)),
            }
        }
        Ok(Self {
            folder,
            there,
            ..Self::default()
        })
    }

    fn has(&self, kept_as: &str) -> bool {
        self.there.contains_key(kept_as)
    }

    fn size_of(&self, wanted: &BTreeSet<String>) -> u64 {
        let all = self.there.iter().filter(|(sum, _)| wanted.contains(*sum));
        all.map(|(_, size)| size).sum()
    }

    fn has_unwanted(&self, view: &View) -> bool {
        let wanted = in_use(view);
        self.there.keys().any(|sum| !wanted.contains(sum))
    }
}

struct Listed {
    name: String,
    size: u64,
    age: Duration,
}

fn list(folder: &Path) -> io::Result<Vec<Listed>> {
    let files = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        files => files?,
    };
    let mut all = vec![];
    for file in files {
        let file = file?;
        let name = file.file_name().into_string().unwrap_or_default();
        if !is_a_sum(&name) && !is_coming(&name) {
            continue;
        }
        let about = file.metadata()?;
        all.push(Listed {
            name,
            size: about.len(),
            age: about.modified()?.elapsed().unwrap_or_default(),
        });
    }
    Ok(all)
}

fn all_agreed(all: &AgreedSkills) -> impl Iterator<Item = (Whose, &str, &AgreedSkill)> {
    let all = all.iter().flat_map(|(whose, its)| {
        let its = its.iter();
        its.map(|(uri, its)| (*whose, uri.as_str(), its))
    });
    all.filter(|(_, _, its)| its.is_on())
}

fn wanted(view: &View) -> Vec<Lacks> {
    let mut all = vec![];
    for (whose, uri, its) in all_agreed(&view.index().state.agreed_skills) {
        let sums = its.sums.iter();
        all.extend(sums.map(|sum| Lacks::agreed(whose, uri, sum)));
        let newer = its.newer.iter();
        all.extend(newer.map(|newer| Lacks::pending(view, whose, uri, &newer.sum)));
    }
    let turning = view.mine::<State>().copies.turning.iter();
    all.extend(turning.map(|((whose, uri), its)| Lacks::pending(view, *whose, uri, &its.sum)));
    all
}

fn in_use(view: &View) -> BTreeSet<String> {
    let aside = all_agreed(&view.index().state.skills_set_aside);
    let aside = aside.flat_map(|(whose, _, its)| {
        let sums = its.sums.iter();
        sums.map(move |sum| agreed_as(whose, sum))
    });
    let wanted = wanted(view).into_iter().map(|its| its.kept_as);
    wanted.chain(aside).collect()
}

fn lacking(view: &View) -> Vec<Lacks> {
    let copies = &view.mine::<State>().copies;
    let mut all = wanted(view);
    all.retain(|its| !copies.has(&its.kept_as));
    let can_be_had: BTreeSet<_> = all.iter().map(|its| its.whose).collect();
    let can_be_had: BTreeSet<_> = can_be_had
        .into_iter()
        .filter(|whose| serving::gives_skills(view, *whose) && skills::can_send(view, *whose))
        .collect();
    all.retain(|its| can_be_had.contains(&its.whose));
    all
}

pub(super) fn follow(view: &mut View) {
    let lacking = lacking(view);
    let has_unwanted = view.mine::<State>().copies.has_unwanted(view);
    let senders = lacking.iter().filter_map(|its| {
        let its_senders = skills::that_have_it(view, its.whose.connector()?);
        Some((its.key(), its_senders.into_iter().collect()))
    });
    let senders: BTreeMap<_, BTreeSet<_>> = senders.collect();
    let known = &mut view.mine_mut::<State>().copies.senders;
    let before = std::mem::replace(known, senders.clone());
    let has_another = senders.iter().filter(|(key, now)| {
        let was = before.get(*key);
        was.is_some_and(|was| !now.is_subset(was))
    });
    let has_another: Vec<_> = has_another.map(|(key, _)| key.clone()).collect();
    let mut keys: BTreeSet<_> = lacking.iter().map(Lacks::key).collect();
    keys.extend(has_unwanted.then(tidying));
    let every = |time| Every {
        open: Some(time),
        closed: Some(time),
    };
    view.work(|work| {
        work.keep_only(Kind::ConnectorSkills, &keys);
        for its in &lacking {
            let job = Job {
                key: its.key(),
                every: every(DAILY),
                last_ms: None,
                limit: LONGEST_FETCH,
                is_shown: false,
            };
            work.want(job, fetches);
        }
        has_another.iter().for_each(|key| work.again(key));
        if has_unwanted {
            let job = Job {
                key: tidying(),
                every: every(NOBODY_FINISHES),
                last_ms: Some(now_ms()),
                limit: LONGEST_TIDY,
                is_shown: false,
            };
            work.want(job, fetches);
        }
    });
}

async fn fetches(gateway: Gateway, which: String) -> Did {
    if which.is_empty() {
        return tidies(&gateway).await;
    }
    let its = gateway.with(|core| {
        let all = lacking(&core.view()).into_iter();
        all.into_iter().find(|its| its.kept_as == which)
    });
    let Some(its) = its else {
        return Ok(Next::Never);
    };
    gateway.with(|core| has_room(&core.view(), &its, 0))?;
    let fetched = match skills::whole(&gateway, its.whose, &its.uri, &its.sum).await {
        Ok(whole) if whole.is_at(&its.uri) => keeps(&gateway, &its, whole).await,
        Ok(_) => Err(NotWhole::IsBroken(ANOTHER.into())),
        Err(why) => Err(why),
    };
    match fetched {
        Ok(()) => {
            gateway.with(|core| show_each(&mut core.view()));
            Ok(Next::Never)
        }
        Err(NotWhole::Because(why)) => Err(GatewayError::Worker(why.message.into()).into()),
        Err(NotWhole::IsBroken(why)) => Err(Failed {
            why: GatewayError::Worker(why.into()).into(),
            next: Some(Next::Usual),
        }),
        Err(NotWhole::IsAnother(why)) => {
            gateway.with(|core| {
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    isnt_to_be_had(step, &its, &why)
                })
            })?;
            Err(Failed {
                why: GatewayError::Worker(why.into()).into(),
                next: Some(Next::Usual),
            })
        }
    }
}

fn isnt_to_be_had(step: &mut Step, its: &Lacks, why: &str) -> Result<()> {
    let Lacks {
        whose, uri, sum, ..
    } = its;
    let agreed = step.settings().agreed_skills.get(whose);
    let agreed = agreed.and_then(|all| all.get(uri));
    let is_on = agreed.is_some_and(|agreed| agreed.is_on() && agreed.covers(Some(sum)));
    if its.is_agreed() && is_on {
        return skills::turns_off_since(step, *whose, uri, why);
    }
    Ok(())
}

fn has_room(view: &View, its: &Lacks, size: u64) -> Result<()> {
    let others = wanted(view).into_iter().map(|its| its.kept_as);
    let others = others.filter(|other| *other != its.kept_as).collect();
    let kept = view.mine::<State>().copies.size_of(&others);
    match its.is_agreed() || kept + size <= MOST_KEPT {
        true => Ok(()),
        false => Err(GatewayError::Worker(NO_ROOM.into())),
    }
}

async fn keeps(gateway: &Gateway, its: &Lacks, whole: Whole) -> std::result::Result<(), NotWhole> {
    let folder = gateway.with(|core| core.view().mine::<State>().copies.folder.clone());
    let written = meh_telemetry::blocking(move || {
        let written = whole.written()?;
        let coming = Coming::to(&folder)?;
        fs::write(coming.path(), &written)?;
        io::Result::Ok((coming, written.len() as u64))
    });
    let because = |why: String| NotWhole::Because(why.into());
    let unsaved = |error| because(format!("the gateway couldn't keep it: {error}"));
    let written = written.await.map_err(|error| because(error.to_string()))?;
    let (coming, size) = written.map_err(unsaved)?;
    gateway.with(|core| {
        let mut view = core.view();
        has_room(&view, its, size).map_err(|why| because(why.to_string()))?;
        coming.stays_as(&its.kept_as).map_err(unsaved)?;
        let copies = &mut view.mine_mut::<State>().copies;
        copies.there.insert(its.kept_as.clone(), size);
        Ok(())
    })
}

async fn tidies(gateway: &Gateway) -> Did {
    let folder = gateway.with(|core| core.view().mine::<State>().copies.folder.clone());
    let listing = folder.clone();
    let listed = meh_telemetry::blocking(move || list(&listing).unwrap_or_default());
    let mut listed = listed.await.unwrap_or_default();
    listed.retain(|file| file.age >= NOBODY_FINISHES);
    let unwanted: Vec<_> = gateway.with(|core| {
        let mut view = core.view();
        let wanted = in_use(&view);
        listed.retain(|file| !wanted.contains(&file.name));
        let there = &mut view.mine_mut::<State>().copies.there;
        for file in &listed {
            there.remove(&file.name);
        }
        listed.iter().map(|file| folder.join(&file.name)).collect()
    });
    let deletes = meh_telemetry::blocking(move || {
        let still_old = |file: &&PathBuf| {
            let changed = fs::metadata(file).and_then(|about| about.modified());
            let age = changed.ok().and_then(|changed| changed.elapsed().ok());
            age.is_some_and(|age| age >= NOBODY_FINISHES)
        };
        let old = unwanted.iter().filter(still_old);
        old.for_each(|file| drop(fs::remove_file(file)));
    });
    let _ = deletes.await;
    Ok(Next::Usual)
}

pub(super) async fn read_for_review(
    gateway: &Gateway,
    whose: Whose,
    (uri, sum): (&str, &str),
) -> Result<Option<(Whole, Hidden)>> {
    let is_in = |view: &View| {
        let kept_as = shown_from(view, whose, uri, sum)?;
        Some((kept_as, pending_as(view, whose, sum)))
    };
    let Some(before) = gateway.with(|core| is_in(&core.view())) else {
        return Ok(None);
    };
    let Some((whole, _)) = written(gateway, whose, (&before.0, sum)).await else {
        return Ok(None);
    };
    gateway.with(|core| {
        let view = core.view();
        match is_in(&view) == Some(before) {
            true => Ok(Some((whole, serving::hidden(&view, whose)))),
            false => Err(GatewayError::Worker(ITS_OFF.into())),
        }
    })
}

pub(super) async fn written(
    gateway: &Gateway,
    whose: Whose,
    (kept_as, sum): (&str, &str),
) -> Option<(Whole, Vec<u8>)> {
    let place = gateway.with(|core| {
        let view = core.view();
        let copies = &view.mine::<State>().copies;
        copies.has(kept_as).then(|| copies.folder.join(kept_as))
    })?;
    let name = sum.to_owned();
    let read = meh_telemetry::blocking(move || {
        let saved = Saved::at(&place, |written| {
            Whole::read(written, &name).map(|whole| (whole, written.to_vec()))
        });
        if matches!(saved, Saved::AsItWas(_)) {
            let _ = fs::File::open(&place).and_then(|file| file.set_modified(SystemTime::now()));
        }
        saved
    });
    let read = match read.await.unwrap_or(Saved::Lacks) {
        Saved::AsItWas(read) => Some(read),
        Saved::Differs => {
            isnt_what_was_agreed_to(gateway, whose, (kept_as, sum));
            None
        }
        Saved::Lacks => None,
    };
    if read.is_none() {
        gateway.with(|core| {
            let mut view = core.view();
            let copies = &mut view.mine_mut::<State>().copies;
            copies.there.remove(kept_as);
            follow(&mut view);
        });
    }
    read
}

fn isnt_what_was_agreed_to(gateway: &Gateway, whose: Whose, (kept_as, sum): (&str, &str)) {
    if kept_as != agreed_as(whose, sum) {
        return;
    }
    let name = gateway.with(|core| {
        let view = core.view();
        let agreed = view.index().state.agreed_skills.get(&whose);
        let mut agreed = agreed.into_iter().flat_map(|its| its.values());
        let its = agreed.find(|its| its.sums.contains(sum));
        its.map(|its| its.name.clone())
    });
    if name.is_some() {
        let from = SkillsFrom::Connector(whose);
        mismatches::found(gateway, Mismatch::Copy { from, name });
    }
}

async fn bring(gateway: &Gateway, its: &Lacks) -> Result<()> {
    let coming = gateway.with(|core| {
        let mut view = core.view();
        follow(&mut view);
        let has_it = view.mine::<State>().copies.has(&its.kept_as);
        match lacking(&view).contains(its) {
            false if has_it => Ok(None),
            false if !skills::can_send(&view, its.whose) => {
                Err(GatewayError::Worker(skills::NOBODY_ONLINE.into()))
            }
            true => Ok(Some(view.work(|work| work.now(&its.key(), now_ms())))),
            false => Err(GatewayError::Worker(GONE.into())),
        }
    })?;
    match coming {
        Some(coming) => Ok(coming.ends().await?),
        None => Ok(()),
    }
}

fn shown_from(view: &View, whose: Whose, uri: &str, sum: &str) -> Option<String> {
    let agreed = view.index().state.agreed_skills.get(&whose)?.get(uri)?;
    let is_usable = agreed.is_on() && serving::gives_skills(view, whose);
    match agreed.covers(Some(sum)) {
        _ if !is_usable => None,
        true => Some(agreed_as(whose, sum)),
        false if agreed.waits_for(Some(sum)) => Some(pending_as(view, whose, sum)),
        false => None,
    }
}

pub(super) fn has_pending(view: &View, whose: Whose, sum: &str) -> bool {
    let copies = &view.mine::<State>().copies;
    copies.has(&pending_as(view, whose, sum))
}

pub(super) struct IsTurned {
    gateway: Gateway,
    of: (Whose, String),
    id: u64,
    its: Lacks,
}

impl IsTurned {
    pub(super) fn begins(gateway: &Gateway, whose: Whose, uri: &str, sum: &str) -> Self {
        let (of, id) = ((whose, uri.to_owned()), rand::random());
        let its = gateway.with(|core| {
            let mut view = core.view();
            let turning = Turning {
                id,
                sum: sum.to_owned(),
            };
            let copies = &mut view.mine_mut::<State>().copies;
            copies.turning.insert(of.clone(), turning);
            Lacks::pending(&view, whose, uri, sum)
        });
        Self {
            gateway: gateway.clone(),
            of,
            id,
            its,
        }
    }

    pub(super) async fn has_its_copy(&self) -> Result<()> {
        let Lacks {
            whose,
            kept_as,
            sum,
            ..
        } = &self.its;
        bring(&self.gateway, &self.its).await?;
        if written(&self.gateway, *whose, (kept_as, sum))
            .await
            .is_none()
        {
            bring(&self.gateway, &self.its).await?;
        }
        Ok(())
    }

    pub(super) fn still_is(&self, view: &View) -> Result<()> {
        let Lacks {
            whose,
            sum,
            kept_as,
            ..
        } = &self.its;
        let copies = &view.mine::<State>().copies;
        let turning = copies.turning.get(&self.of);
        let is_this_one = turning.is_some_and(|its| its.id == self.id) && copies.has(kept_as);
        let is_as_it_was = *kept_as == pending_as(view, *whose, sum);
        match is_this_one && is_as_it_was && serving::gives_skills(view, *whose) {
            true => Ok(()),
            false => Err(GatewayError::Worker(ITS_OFF.into())),
        }
    }

    pub(super) fn is_agreed_to(&self, step: &mut Step) -> Result<()> {
        let agreed = agreed_as(self.its.whose, &self.its.sum);
        let pending = self.its.kept_as.clone();
        let folder = &step.mine::<State>().copies.folder;
        let moved = fs::rename(folder.join(&pending), folder.join(&agreed));
        moved.map_err(|error| {
            GatewayError::Worker(format!("the gateway couldn't keep it: {error}").into())
        })?;
        step.change(move |state: &mut State| {
            let there = &mut state.copies.there;
            let size = there.remove(&pending).unwrap_or_default();
            there.insert(agreed, size);
        });
        Ok(())
    }
}

impl Drop for IsTurned {
    fn drop(&mut self) {
        self.gateway.with(|core| {
            let mut view = core.view();
            let turning = &mut view.mine_mut::<State>().copies.turning;
            if turning.get(&self.of).is_some_and(|its| its.id == self.id) {
                turning.remove(&self.of);
            }
            follow(&mut view);
        });
    }
}

pub(super) fn is_turned_off(step: &mut Step, whose: Whose, uri: &str) {
    let of = (whose, uri.to_owned());
    step.change(move |state: &mut State| drop(state.copies.turning.remove(&of)));
}

pub async fn skill_for(gateway: &Gateway, caller: &Caller, sum: &str) -> Result<Option<Vec<u8>>> {
    let may_have = || {
        gateway.with(|core| {
            let view = core.view();
            let copies = &view.mine::<State>().copies;
            let all = serving::with_that_skill(&view, caller.device(), sum).into_iter();
            let all = all.map(|(whose, uri)| Lacks::agreed(whose, &uri, sum));
            let mut all: Vec<_> = all.collect();
            all.sort_by_key(|its| !copies.has(&its.kept_as));
            all
        })
    };
    let all = may_have();
    if all.is_empty() {
        return Ok(None);
    }
    let is_still_its = |its: &Lacks| may_have().contains(its);
    for its in &all {
        let there = written(gateway, its.whose, (&its.kept_as, sum)).await;
        if let Some((_, written)) = there.filter(|_| is_still_its(its)) {
            return Ok(Some(written));
        }
    }
    let mut coming = JoinSet::new();
    for its in all {
        let (gateway, sum) = (gateway.clone(), sum.to_owned());
        let comes = async move {
            bring(&gateway, &its).await?;
            let there = written(&gateway, its.whose, (&its.kept_as, &sum)).await;
            let gone = || GatewayError::Worker(GONE.into());
            there.map(|(_, written)| (its, written)).ok_or_else(gone)
        };
        coming.spawn(comes.in_current_span());
    }
    let mut why_not = GatewayError::Worker(GONE.into());
    while let Some(came) = coming.join_next().await {
        match came {
            Ok(Ok((its, written))) if is_still_its(&its) => return Ok(Some(written)),
            Ok(Err(why)) => why_not = why,
            _ => {}
        }
    }
    Err(why_not)
}
