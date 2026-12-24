use super::{
    super::{LONGEST_LOOK, Look, NO_ANSWER, State, asking},
    followed,
    held::{Answer, LookedFor, Pulls},
    is_waited_for, prs_of,
    telling::{shows, tells},
};
use crate::{
    gateway::{
        Gateway, Keep, View, While,
        base::{
            kept::{KeptKind, keep},
            work::{Did, Every, Job, Next},
        },
        shared::{
            github::{GitHub, Pace, refused},
            trouble::{Result, Trouble},
        },
    },
    log_error, now_ms,
};
use meh_link::api::{
    Index,
    work::{Key, Kind},
};
use meh_proto::{
    event::PullRequest,
    known::Known,
    pr::{PrDetail, PrId},
    thread::Summary,
};
use meh_thread::has_to_be_looked_for;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

const SOON: Duration = Duration::from_secs(60);
const SLOW: Duration = Duration::from_secs(5 * 60);
const SLOWEST: Duration = Duration::from_secs(15 * 60);
const QUIET_FOR_LOOKS: u32 = 10;
const TOGETHER: Duration = Duration::from_secs(30);
const AT_ONCE: Duration = Duration::from_secs(30);
const PUT_AWAY: Duration = Duration::from_secs(60 * 60);
const FORGOTTEN_AFTER: Duration = Duration::from_secs(60);
const EVERY: Every = Every {
    open: Some(SOON),
    closed: Some(SLOW),
};

type HowOften = BTreeMap<PrId, Duration>;

pub fn key() -> Key {
    Key::new(Kind::PullRequests, "")
}

fn every(
    summary: &Summary,
    pr: &PullRequest,
    quiet: Duration,
    is_seen: bool,
    pace: Pace,
) -> Option<Duration> {
    if pace == Pace::Stopped {
        return None;
    }
    if summary.archived.is_some() {
        return Some(PUT_AWAY);
    }
    let is_soon = pace == Pace::Usual && (is_seen || is_waited_for(summary, pr));
    let (least, most) = if is_soon {
        (SOON, SLOW)
    } else {
        (SLOW, SLOWEST)
    };
    Some((quiet / QUIET_FOR_LOOKS).clamp(least, most))
}

pub fn between(pace: Pace) -> Duration {
    match pace {
        Pace::Usual => AT_ONCE,
        Pace::Slow | Pace::Stopped => SLOW,
    }
}

pub fn was_quiet(before_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(before_ms) > SOON.as_millis() as u64
}

fn listed<'a>(view: &'a View) -> Vec<&'a Summary> {
    let threads = view.index().threads.iter();
    let threads = threads.filter(|(thread, _)| view.is_listed(**thread));
    threads.map(|(_, its)| &its.summary).collect()
}

fn how_often(
    threads: &[&Summary],
    pulls: &Pulls,
    is_seen: bool,
    pace: Pace,
    now_ms: u64,
) -> HowOften {
    let mut all = HowOften::new();
    let all_followed = threads.iter().flat_map(|summary| {
        let its = followed(summary);
        its.map(move |(id, pr)| (*summary, id, pr))
    });
    for (summary, id, pr) in all_followed {
        let since_ms = summary.last_active_ms.max(pulls.changed_ms(&id));
        let quiet = Duration::from_millis(now_ms.saturating_sub(since_ms));
        let Some(every) = every(summary, pr, quiet, is_seen, pace) else {
            continue;
        };
        let is_soon = pace == Pace::Usual && pulls.soon.contains(&id);
        let every = if is_soon { AT_ONCE } else { every };
        let soonest = all.entry(id).or_insert(every);
        *soonest = every.min(*soonest);
    }
    all
}

fn theirs(threads: &[&Summary]) -> BTreeSet<PrId> {
    let used = |summary: &&Summary| {
        let leading = summary.pr.as_ref().and_then(PullRequest::id);
        let open: Vec<_> = followed(summary).map(|(id, _)| id).collect();
        open.into_iter().chain(leading)
    };
    threads.iter().flat_map(used).collect()
}

fn looked_for(index: &Index, ids: &[PrId]) -> BTreeMap<PrId, LookedFor> {
    let mut all = BTreeMap::<_, LookedFor>::new();
    for (thread, listed) in &index.threads {
        for (id, pr) in prs_of(&listed.summary).filter(|(id, _)| ids.contains(id)) {
            if let Some(waits) = has_to_be_looked_for(&listed.summary, pr) {
                all.entry(id).or_default().insert(*thread, waits);
            }
        }
    }
    all
}

impl Pulls {
    fn due_ms(&self, id: &PrId, every: Duration, now_ms: u64) -> u64 {
        let looked = self.looked.get(id).filter(|looked| **looked <= now_ms);
        looked.map_or(0, |looked| looked + every.as_millis() as u64)
    }

    fn next_ms(&self, how_often: &HowOften, now_ms: u64) -> Option<u64> {
        let all = how_often.iter();
        all.map(|(id, every)| self.due_ms(id, *every, now_ms)).min()
    }

    fn due(&self, how_often: &HowOften, now_ms: u64) -> Vec<PrId> {
        if self.next_ms(how_often, now_ms).is_none_or(|at| at > now_ms) {
            return vec![];
        }
        let together_until = now_ms + TOGETHER.as_millis() as u64;
        let soon = how_often
            .iter()
            .filter(|(id, every)| self.due_ms(id, **every, now_ms) <= together_until);
        soon.map(|(id, _)| id.clone()).collect()
    }

    fn unused(&self, used: &BTreeSet<PrId>, now_ms: u64) -> Vec<(PrId, u64)> {
        let until = |as_of_ms: u64| as_of_ms.min(now_ms) + FORGOTTEN_AFTER.as_millis() as u64;
        self.ages()
            .filter(|(id, _)| !used.contains(id))
            .map(|(id, as_of_ms)| (id.clone(), until(as_of_ms)))
            .collect()
    }
}

pub fn once_allowed(github: &GitHub, next: impl Fn(Pace) -> Option<u64>) -> Option<u64> {
    let usual = next(Pace::Usual)?;
    let once_its_over = usual.max(github.paced_until_ms().unwrap_or_default());
    Some(match github.pace() {
        Pace::Usual => usual,
        Pace::Slow => next(Pace::Slow).map_or(once_its_over, |at| at.min(once_its_over)),
        Pace::Stopped => once_its_over,
    })
}

pub fn plan(view: &mut View) {
    if view.work(|work| work.joins(&key())).is_some() {
        return;
    }
    if !view.github().is_signed_in() {
        let pulls = &mut view.mine_mut::<State>().pulls;
        pulls.looked.clear();
        pulls.soon.clear();
        view.work(|work| work.stop(&key()));
        return;
    }
    let now = now_ms();
    let is_seen = view.devices().has_an_app_open();
    let pulls = &view.mine::<State>().pulls;
    let threads = listed(view);
    let next = |pace| pulls.next_ms(&how_often(&threads, pulls, is_seen, pace, now), now);
    let looks = once_allowed(view.github(), next);
    let forgets = pulls.unused(&theirs(&threads), now);
    let forgets = forgets.into_iter().map(|(_, at)| at);
    match looks.into_iter().chain(forgets).min() {
        Some(at) => view.work(|work| {
            let job = Job {
                key: key(),
                every: EVERY,
                last_ms: None,
                limit: LONGEST_LOOK,
                is_shown: false,
            };
            work.want(job, looks_at_whats_due);
            work.at(&key(), at, now);
        }),
        None => view.work(|work| work.stop(&key())),
    }
}

async fn looks_at_whats_due(gateway: Gateway, _: String) -> Did {
    forgets_the_unused(&gateway);
    let due = gateway.with(|core| {
        let mut view = core.view();
        let is_seen = view.devices().has_an_app_open();
        let (now, pace) = (now_ms(), view.github().pace());
        let pulls = &view.mine::<State>().pulls;
        let how_often = how_often(&listed(&view), pulls, is_seen, pace, now);
        let pulls = &mut view.mine_mut::<State>().pulls;
        pulls.looked.retain(|id, _| how_often.contains_key(id));
        pulls.soon.retain(|id| how_often.contains_key(id));
        let due = pulls.due(&how_often, now);
        pulls.looks_at = due.iter().cloned().collect();
        due
    });
    if !due.is_empty() {
        look(&gateway, &due).await;
    }
    Ok(Next::Usual)
}

fn forgets_the_unused(gateway: &Gateway) {
    gateway.with(|core| {
        let view = core.view();
        let now = now_ms();
        let used = theirs(&listed(&view));
        let unused = view.mine::<State>().pulls.unused(&used, now).into_iter();
        let gone = unused.filter(|(_, at)| *at <= now).map(|(id, _)| id);
        let gone: Vec<_> = gone.collect();
        if gone.is_empty() {
            return;
        }
        let forgotten = core.save(While::ItsTheGateway, Keep::Soon, |step| {
            for id in &gone {
                keep(step.tx(), KeptKind::PullRequest, id, None::<&()>)?;
            }
            Ok(())
        });
        log_error("couldn't forget a pull request", forgotten);
        let mut view = core.view();
        view.mine_mut::<State>().pulls.forget(&gone);
        for id in gone {
            shows(&mut view, id, None);
        }
    });
}

pub async fn looks_at_one(gateway: Gateway, id: PrId) -> Result<()> {
    let mut troubles = look(&gateway, std::slice::from_ref(&id)).await;
    let is_known = gateway.with(|core| {
        let view = core.view();
        view.mine::<State>().pulls.known(&id).is_some()
    });
    match troubles.remove(&id).filter(|_| !is_known) {
        Some(trouble) => Err(trouble),
        None => Ok(()),
    }
}

pub async fn only_reads(gateway: &Gateway, id: &PrId) -> crate::gateway::Result<Known<PrDetail>> {
    let github = gateway.with(|core| core.view().github().clone());
    let as_of_ms = now_ms();
    let mut read = asking::read(&github, std::slice::from_ref(id)).await?;
    let is = read.remove(id).unwrap_or(Err(refused(NO_ANSWER)))?;
    Ok(Known {
        is,
        as_of_ms,
        trouble: None,
    })
}

async fn look(gateway: &Gateway, ids: &[PrId]) -> BTreeMap<PrId, Trouble> {
    let (github, look, looked_for) = gateway.with(|core| {
        let mut view = core.view();
        let now = now_ms();
        let looked_for = looked_for(view.index(), ids);
        let pulls = &mut view.mine_mut::<State>().pulls;
        pulls.looked.extend(ids.iter().map(|id| (id.clone(), now)));
        pulls.soon.retain(|id| !ids.contains(id));
        let look = Look::begins(&mut view, now);
        (view.github().clone(), look, looked_for)
    });
    let mut troubles = BTreeMap::new();
    let peeked = of_each(ids, asking::peek(&github, ids).await);
    let answers = said(peeked, &mut troubles, |_, mark| Some(Answer::Peeked(mark)));
    let takes = |answers, troubles: &mut _| takes(gateway, &look, &looked_for, answers, troubles);
    let mut marks = takes(answers, &mut troubles);
    if !marks.is_empty() {
        let ids: Vec<_> = marks.keys().cloned().collect();
        let read = of_each(&ids, asking::read(&github, &ids).await);
        let answers = said(read, &mut troubles, |id, pr| {
            Some(Answer::Read(Box::new(pr), marks.remove(id)?))
        });
        takes(answers, &mut troubles);
    }
    troubles
}

fn of_each<T>(ids: &[PrId], said: Result<asking::Each<T>>) -> asking::Each<T> {
    said.unwrap_or_else(|trouble| {
        let each = ids.iter().map(|id| (id.clone(), Err(trouble.clone())));
        each.collect()
    })
}

fn said<T>(
    each: asking::Each<T>,
    troubles: &mut BTreeMap<PrId, Trouble>,
    mut is: impl FnMut(&PrId, T) -> Option<Answer>,
) -> BTreeMap<PrId, Answer> {
    let mut answers = BTreeMap::new();
    for (id, said) in each {
        let answer = match said {
            Ok(said) => is(&id, said),
            Err(trouble) => {
                troubles.insert(id.clone(), trouble.clone());
                Some(Answer::Failed(trouble))
            }
        };
        answers.extend(answer.map(|answer| (id, answer)));
    }
    answers
}

fn takes(
    gateway: &Gateway,
    look: &Look,
    looked_for: &BTreeMap<PrId, LookedFor>,
    answers: BTreeMap<PrId, Answer>,
    troubles: &mut BTreeMap<PrId, Trouble>,
) -> BTreeMap<PrId, String> {
    gateway.with(|core| {
        let mut view = core.view();
        if !look.counts(&view) {
            let why = view.github().why_not();
            troubles.extend(answers.into_keys().map(|id| (id, why.clone())));
            return BTreeMap::new();
        }
        let took = view
            .mine_mut::<State>()
            .pulls
            .takes(look, looked_for, answers);
        if !took.news.is_empty() {
            let saved = core.save(While::ItsTheGateway, Keep::Soon, |step| {
                for (id, held) in &took.news {
                    keep(step.tx(), KeptKind::PullRequest, id, Some(held))?;
                }
                Ok(())
            });
            log_error("couldn't save a pull request", saved);
        }
        let mut view = core.view();
        for (id, held) in took.news {
            shows(&mut view, id, Some(&held));
        }
        tells(&mut view, &took.to_tell);
        took.to_read
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::summary;
    use meh_link::api::Listed;
    use meh_proto::{
        event::{Archived, Awaited, Checks, PrState, PrStatus, PullRequest, Wait},
        id::{DeviceId, ProfileId, ProjectId, ThreadId},
    };
    use serde_json::json;

    fn id(number: u64) -> PrId {
        PrId::new("acme/api", number).unwrap()
    }

    fn with(number: u64, state: PrState) -> Summary {
        let mut summary = summary(ProfileId::made_at(1));
        summary.pr = Some(PullRequest {
            node: String::new(),
            title: String::new(),
            number,
            url: format!("https://github.com/acme/api/pull/{number}"),
            state,
            checks: Checks::None,
            changes_requested: false,
            status: PrStatus::of(state, Checks::None, false),
        });
        summary
    }

    fn all_of(index: &Index) -> Vec<&Summary> {
        let threads = index.threads.values();
        threads.map(|listed| &listed.summary).collect()
    }

    fn waits(mut summary: Summary, what: Awaited) -> Summary {
        let wait = json!({"id": meh_proto::id::WaitId::made_at(1), "for": what, "text": "", "until_ms": 0});
        let wait: Wait = serde_json::from_value(wait).unwrap();
        summary.waits = vec![wait];
        summary
    }

    #[test]
    fn how_often_depends_on_who_waits_and_what_github_allows() {
        let open = with(1, PrState::Open);
        let mut archived = open.clone();
        archived.archived = Some(Archived::ByHand);
        let waited_for = waits(open.clone(), Awaited::Checks { pr: None });
        let paces = [Pace::Usual, Pace::Slow, Pace::Stopped];
        let of = |summary: &Summary| {
            let quiet = Duration::ZERO;
            let its = followed(summary).next();
            let of = |is_seen| {
                paces.map(|pace| {
                    let (_, pr) = its.as_ref()?;
                    every(summary, pr, quiet, is_seen, pace)
                })
            };
            [true, false].map(of).concat()
        };
        let (soon, slow) = (Some(SOON), Some(SLOW));
        assert_eq!(of(&open), [soon, slow, None, slow, slow, None]);
        assert_eq!(of(&waited_for), [soon, slow, None, soon, slow, None]);
        let put_away = Some(PUT_AWAY);
        assert_eq!(
            of(&archived),
            [put_away, put_away, None, put_away, put_away, None]
        );
        for over in [PrState::Merged, PrState::Closed] {
            assert_eq!(of(&with(1, over)), [None; 6]);
            let waited_for = waits(with(1, over), Awaited::Checks { pr: None });
            assert_eq!(of(&waited_for), [soon, slow, None, soon, slow, None]);
        }
    }

    #[test]
    fn the_longer_nothing_happens_the_less_its_looked_at() {
        const MINUTE: u64 = 60;
        let open = with(1, PrState::Open);
        let after = |minutes: u64, is_seen| {
            let quiet = Duration::from_secs(minutes * MINUTE);
            let pr = open.pr.as_ref().unwrap();
            let every = every(&open, pr, quiet, is_seen, Pace::Usual).unwrap();
            every.as_secs() / MINUTE
        };
        assert_eq!(
            [0, 10, 30, 50, 999].map(|at| after(at, true)),
            [1, 1, 3, 5, 5]
        );
        assert_eq!(
            [0, 50, 100, 150, 999].map(|at| after(at, false)),
            [5, 5, 10, 15, 15]
        );
    }

    #[test]
    fn a_thread_at_work_makes_its_pull_request_due_soon() {
        let now = 1_000_000_000;
        let at = |last_active_ms| {
            let mut summary = with(1, PrState::Open);
            summary.last_active_ms = last_active_ms;
            let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
            let mut index = Index::default();
            index.threads.insert(ThreadId::made_at(1), listed);
            how_often(&all_of(&index), &Pulls::default(), true, Pace::Usual, now)
        };
        assert_eq!(at(1), [(id(1), SLOW)].into());
        assert_eq!(at(now - 1), [(id(1), SOON)].into());
    }

    #[test]
    fn a_new_wait_is_looked_for_at_once_unless_github_is_asked_too_much() {
        let summary = waits(with(1, PrState::Open), Awaited::Checks { pr: None });
        let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
        let mut index = Index::default();
        index.threads.insert(ThreadId::made_at(1), listed);
        let mut pulls = Pulls::default();
        pulls.soon.insert(id(1));
        let at = |pace| how_often(&all_of(&index), &pulls, false, pace, 1);
        assert_eq!(at(Pace::Usual), [(id(1), AT_ONCE)].into());
        assert_eq!(at(Pace::Slow), [(id(1), SLOW)].into());
        assert_eq!(at(Pace::Stopped), HowOften::new());
    }

    #[test]
    fn several_threads_of_one_are_looked_at_as_the_soonest_needs() {
        let mut index = Index::default();
        let all = [
            waits(with(1, PrState::Open), Awaited::Review { pr: None }),
            with(1, PrState::Open),
            with(2, PrState::Draft),
            with(3, PrState::Merged),
        ];
        for (at, summary) in (1..).zip(all) {
            let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
            index.threads.insert(ThreadId::made_at(at), listed);
        }
        let all = how_often(&all_of(&index), &Pulls::default(), false, Pace::Usual, 1);
        assert_eq!(all, [(id(1), SOON), (id(2), SLOW)].into());
        assert_eq!(theirs(&all_of(&index)), [1, 2, 3].map(id).into());
    }

    #[test]
    fn each_open_one_of_a_thread_is_looked_at_and_only_the_one_waited_for_soon() {
        let mut summary = with(1, PrState::Open);
        let others = [
            (2, PrState::Open),
            (3, PrState::Merged),
            (4, PrState::Draft),
        ];
        let others = others.map(|(number, state)| with(number, state).pr.unwrap());
        let all = summary.pr.take().into_iter().chain(others);
        summary.has_pull_requests(all.collect());
        let summary = waits(summary, Awaited::Checks { pr: Some(id(2)) });
        let listed = Listed::new(DeviceId::made_at(1), ProjectId::made_at(1), summary);
        let mut index = Index::default();
        index.threads.insert(ThreadId::made_at(1), listed);
        let all = how_often(&all_of(&index), &Pulls::default(), false, Pace::Usual, 1);
        assert_eq!(all, [(id(1), SLOW), (id(2), SOON), (id(4), SLOW)].into());
        assert_eq!(theirs(&all_of(&index)), [1, 2, 4].map(id).into());
    }

    #[test]
    fn those_due_soon_are_asked_about_together() {
        let wanted = [
            (id(1), SOON),
            (id(2), SOON),
            (id(3), PUT_AWAY),
            (id(4), SOON),
        ];
        let wanted = wanted.into();
        let looked = [
            (id(1), 1_000),
            (id(2), 31_000),
            (id(3), 1_000),
            (id(4), 31_001),
        ];
        let looked = looked.into();
        let mut pulls = Pulls::default();
        pulls.looked = looked;
        assert_eq!(pulls.next_ms(&wanted, 40_000), Some(61_000));
        assert_eq!(pulls.due(&wanted, 60_999), []);
        assert_eq!(pulls.due(&wanted, 61_000), [id(1), id(2)]);
        assert_eq!(pulls.next_ms(&HowOften::new(), 61_000), None);
        pulls.looked.clear();
        assert_eq!(pulls.due(&wanted, 61_000), [1, 2, 3, 4].map(id));
    }

    #[test]
    fn a_clock_that_goes_back_doesnt_stop_it() {
        let wanted = [(id(1), SOON)].into();
        let mut pulls = Pulls::default();
        pulls.looked.insert(id(1), 9_000_000);
        assert_eq!(pulls.due(&wanted, 1_000), [id(1)]);
    }
}
