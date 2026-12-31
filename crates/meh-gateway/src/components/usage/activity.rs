use super::{Book, Parents, capped, count, id, latest_parents};
use crate::base::db::{self, Stored as Kept};
use meh_link::api::{
    activity::{Activity, Amounts, Details, GetActivity, MOST_PARTS, Part, PartCounts},
    ancestors,
    usage::{Did, Made, TurnUsed},
};
use meh_proto::id::{DeviceId, ProfileId, ThreadId};
use rusqlite::{Connection, OptionalExtension, Row, ToSql, params, types::ValueRef};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Display,
    str::FromStr,
};

const LONGEST_TURN_MS: u64 = 24 * 60 * 60 * 1000;

pub const FACTS: &str = "ALTER TABLE used ADD COLUMN work_ms INTEGER;
     ALTER TABLE used ADD COLUMN pull_request INTEGER;
     ALTER TABLE used ADD COLUMN messages INTEGER;
     ALTER TABLE used ADD COLUMN steps INTEGER;
     ALTER TABLE used ADD COLUMN failed INTEGER;
     ALTER TABLE used ADD COLUMN compacted INTEGER;
     ALTER TABLE used ADD COLUMN asked INTEGER;
     ALTER TABLE used ADD COLUMN commits INTEGER;
     ALTER TABLE used ADD COLUMN added INTEGER;
     ALTER TABLE used ADD COLUMN removed INTEGER;
     UPDATE used SET work_ms = min(86400000, max(0, ended_ms - began_ms - (
         SELECT CAST(coalesce(sum(CASE rest.type WHEN 'object' THEN
             min(86400000, max(0,
                 coalesce(rest.value ->> '$.to_ms', ended_ms) - (rest.value ->> '$.from_ms')))
         END), 0) AS INTEGER) FROM json_each(iif(json_valid(rests), rests, '[]')) AS rest)))
     WHERE model = (SELECT its.model FROM used AS its
         WHERE its.thread = used.thread AND its.seq = used.seq
         ORDER BY its.input + its.output + its.cache_read + its.cache_write DESC, its.model
         LIMIT 1);
     UPDATE used_from SET had = 0;";

pub const BLOCKED: &str = "ALTER TABLE used ADD COLUMN was_blocked INTEGER;
     UPDATE used_from SET had = 0;";

const ASKED_FOR: &str = "ended_ms >= ?1 AND ended_ms < ?2
     AND (?3 IS NULL OR project = ?3) AND (?4 IS NULL OR profile IN (SELECT value FROM json_each(?4)))
     AND (?5 IS NULL OR coalesce(nullif(model, ''), chose) = ?5)
     AND (?6 IS NULL OR source IN (SELECT id FROM used_from WHERE worker = ?6))
     AND (?7 IS NULL OR chat = ?7)";

const AMOUNTS: &str = "coalesce(sum(work_ms), 0),
     coalesce(sum(input + output + cache_read + cache_write), 0),
     coalesce(sum(messages), 0), coalesce(sum(commits), 0)";

#[derive(Default)]
pub(super) struct Facts {
    did: Option<Did>,
    made: Option<Made>,
    pull_request: Option<u64>,
}

pub(super) fn facts_of(db: &Connection, turn: &TurnUsed) -> rusqlite::Result<Facts> {
    let mut query = db.prepare_cached(
        "SELECT pull_request, messages, steps, failed, compacted, asked, commits, added, removed,
             was_blocked
         FROM used WHERE thread = ?1 AND seq = ?2 AND ended_ms = ?3 AND work_ms IS NOT NULL",
    )?;
    let its = params![
        turn.thread.to_string(),
        capped(turn.seq),
        capped(turn.ended_ms)
    ];
    let had = query.query_row(its, |row| {
        let number = |at| {
            let number: rusqlite::Result<Option<i64>> = row.get(at);
            number.map(|it| it.map(i64::cast_unsigned))
        };
        let or_none = |at| number(at).map(Option::unwrap_or_default);
        let did = Did {
            messages: or_none(1)?,
            steps: or_none(2)?,
            failed: or_none(3)?,
            compacted: or_none(4)?,
            asked: or_none(5)?,
            was_blocked: row.get(9)?,
        };
        let made = Made {
            commits: or_none(6)?,
            added: or_none(7)?,
            removed: or_none(8)?,
        };
        Ok(Facts {
            did: number(2)?.map(|_| did),
            made: number(6)?.map(|_| made),
            pull_request: number(0)?,
        })
    });
    let had = had.optional()?.unwrap_or_default();
    let was_blocked = had.did.and_then(|did| did.was_blocked);
    let did = turn.did.map(|did| Did {
        was_blocked: did.was_blocked.or(was_blocked),
        ..did
    });
    Ok(Facts {
        did: did.or(had.did),
        made: turn.made.or(had.made),
        pull_request: turn.pull_request.or(had.pull_request),
    })
}

fn work_ms(turn: &TurnUsed) -> u64 {
    let rested = turn.rests.iter().map(|rest| {
        let to_ms = rest.to_ms.unwrap_or(turn.ended_ms);
        to_ms.saturating_sub(rest.from_ms)
    });
    let rested = rested.fold(0, u64::saturating_add);
    let lasted = turn.ended_ms.saturating_sub(turn.began_ms);
    lasted.saturating_sub(rested).min(LONGEST_TURN_MS)
}

pub(super) fn keep(db: &Connection, turn: &TurnUsed, facts: &Facts) -> rusqlite::Result<()> {
    let (did, made) = (facts.did, facts.made);
    let was_blocked = did.and_then(|did| did.was_blocked);
    let did = |of: fn(Did) -> u64| did.map(|did| capped(of(did)));
    let made = |of: fn(Made) -> u64| made.map(|made| capped(of(made)));
    db.prepare_cached(
        "UPDATE used SET work_ms = ?3, pull_request = ?4, messages = ?5, steps = ?6, failed = ?7,
             compacted = ?8, asked = ?9, commits = ?10, added = ?11, removed = ?12,
             was_blocked = ?13
         WHERE thread = ?1 AND seq = ?2 AND model = (SELECT model FROM used
             WHERE thread = ?1 AND seq = ?2
             ORDER BY input + output + cache_read + cache_write DESC, model LIMIT 1)",
    )?
    .execute(params![
        turn.thread.to_string(),
        capped(turn.seq),
        capped(work_ms(turn)),
        facts.pull_request.map(capped),
        did(|it| it.messages),
        did(|it| it.steps),
        did(|it| it.failed),
        did(|it| it.compacted),
        did(|it| it.asked),
        made(|it| it.commits),
        made(|it| it.added),
        made(|it| it.removed),
        was_blocked,
    ])?;
    Ok(())
}

fn amounts(row: &Row, at: usize) -> rusqlite::Result<Amounts> {
    Ok(Amounts {
        work_ms: count(row, at)?,
        tokens: count(row, at + 1)?,
        messages: count(row, at + 2)?,
        commits: count(row, at + 3)?,
        threads: 0,
    })
}

struct Only([Option<String>; 5]);

pub struct Knows {
    pub parents: Parents,
    pub same_key: HashMap<ProfileId, BTreeSet<ProfileId>>,
}

impl Knows {
    fn with_the_same_key(&self, id: ProfileId) -> BTreeSet<ProfileId> {
        let same = self.same_key.get(&id).cloned();
        same.unwrap_or_else(|| BTreeSet::from([id]))
    }

    fn one_of_its_key(&self, id: ProfileId) -> ProfileId {
        let same = self.same_key.get(&id).and_then(BTreeSet::first);
        same.copied().unwrap_or(id)
    }
}

impl Only {
    fn of(asked: &GetActivity, knows: &Knows) -> Self {
        let profiles = asked.profile.map(|id| knows.with_the_same_key(id));
        Self([
            asked.project.map(|id| id.to_string()),
            profiles.map(|all| db::json(&all)),
            asked.model.clone(),
            asked.device.map(|id| id.to_string()),
            asked.chat.map(|id| id.to_string()),
        ])
    }

    fn between<'a>(&'a self, from: &'a i64, to: &'a i64) -> [&'a dyn ToSql; 7] {
        let [project, profile, model, device, chat] = &self.0;
        [from, to, project, profile, model, device, chat]
    }
}

struct Sums<Id>(HashMap<Id, (Amounts, HashSet<ThreadId>)>);

impl<Id: Clone + Eq + std::hash::Hash + Ord> Sums<Id> {
    fn new() -> Self {
        Self(HashMap::new())
    }

    fn add(&mut self, id: Id, thread: ThreadId, more: &Amounts) {
        let (sum, threads) = self.0.entry(id).or_default();
        sum.work_ms += more.work_ms;
        sum.tokens += more.tokens;
        sum.messages += more.messages;
        sum.commits += more.commits;
        if threads.insert(thread) {
            sum.threads += 1;
        }
    }

    fn most(self) -> Vec<Part<Id>> {
        let all: Vec<_> = self.0.into_iter().map(|(id, (sum, _))| (id, sum)).collect();
        let by: [fn(&Amounts) -> u64; 5] = [
            |it| it.work_ms,
            |it| it.tokens,
            |it| it.messages,
            |it| it.threads,
            |it| it.commits,
        ];
        let mut kept = BTreeMap::new();
        for of in by {
            let mut some: Vec<_> = all.iter().filter(|(_, sum)| of(sum) > 0).collect();
            some.sort_by(|(a, one), (b, other)| of(other).cmp(&of(one)).then(a.cmp(b)));
            kept.extend(some.into_iter().take(MOST_PARTS).cloned());
        }
        let part = |(id, amounts)| Part {
            id,
            name: None,
            amounts,
        };
        kept.into_iter().map(part).collect()
    }
}

fn known<T>(ids: &mut HashMap<String, Option<T>>, text: String) -> Option<T>
where
    T: Copy + Display + FromStr,
{
    let read = |text: &String| db::unless_unread("used", db::id(text)).ok().flatten();
    *ids.entry(text).or_insert_with_key(read)
}

impl Book {
    pub fn activity(&self, asked: &GetActivity, knows: &Knows) -> Kept<Activity> {
        self.adds_up.with(|db| {
            let db = db.transaction()?;
            let only = Only::of(asked, knows);
            let starts: Vec<_> = asked.since.starts().iter().copied().map(capped).collect();
            let chart_end = asked.until_ms.map(capped).unwrap_or(i64::MAX);
            let ends = starts.iter().skip(1).copied().chain([chart_end]);
            let mut found = Activity {
                has_bounds: true,
                starts: asked.since.starts().to_vec(),
                ..Activity::default()
            };
            let mut query = db.prepare_cached(&format!(
                "SELECT {AMOUNTS}, count(DISTINCT thread) FROM used WHERE {ASKED_FOR}"
            ))?;
            for (from, to) in starts.iter().zip(ends) {
                let its = query.query_row(&only.between(from, &to)[..], |row| {
                    Ok(Amounts {
                        threads: count(row, 4)?,
                        ..amounts(row, 0)?
                    })
                })?;
                found.periods.push(its);
            }
            let whole_from = asked
                .focus_from_ms
                .map(capped)
                .unwrap_or(starts[0])
                .max(starts[0]);
            let whole_to = asked
                .focus_until_ms
                .map(capped)
                .unwrap_or(chart_end)
                .min(chart_end);
            let whole = only.between(&whole_from, &whole_to);
            found.details = details(&db, &whole)?;
            parts(&db, &whole, knows, &mut found)?;
            Ok(found)
        })
    }
}

fn details(db: &Connection, whole: &[&dyn ToSql; 7]) -> Kept<Details> {
    let mut query = db.prepare_cached(&format!(
        "SELECT coalesce(sum(input), 0), coalesce(sum(output), 0), coalesce(sum(cache_read), 0),
             coalesce(sum(cache_write), 0), count(work_ms), coalesce(max(work_ms), 0),
             coalesce(sum(steps), 0), coalesce(sum(failed), 0), coalesce(sum(compacted), 0),
             coalesce(sum(asked), 0), coalesce(sum(added), 0), coalesce(sum(removed), 0),
             count(steps), count(commits), sum(cost_micros),
             coalesce(sum(was_blocked), 0), count(was_blocked),
             coalesce(sum(CASE WHEN cost_micros IS NOT NULL
                 THEN input + output + cache_read + cache_write ELSE 0 END), 0)
         FROM used WHERE {ASKED_FOR}"
    ))?;
    Ok(query.query_row(&whole[..], |row| {
        Ok(Details {
            input: count(row, 0)?,
            output: count(row, 1)?,
            cache_read: count(row, 2)?,
            cache_write: count(row, 3)?,
            turns: count(row, 4)?,
            longest_ms: count(row, 5)?,
            steps: count(row, 6)?,
            failed: count(row, 7)?,
            compacted: count(row, 8)?,
            asked: count(row, 9)?,
            added: count(row, 10)?,
            removed: count(row, 11)?,
            turns_counted: count(row, 12)?,
            turns_with_commits_counted: count(row, 13)?,
            cost_micros: row.get::<_, Option<i64>>(14)?.map(i64::cast_unsigned),
            turns_blocked: count(row, 15)?,
            turns_with_blocks_counted: count(row, 16)?,
            priced_tokens: count(row, 17)?,
            subthreads: 0,
        })
    })?)
}

fn parts(
    db: &Connection,
    whole: &[&dyn ToSql; 7],
    knows: &Knows,
    found: &mut Activity,
) -> Kept<()> {
    let devices = devices(db)?;
    let mut query = db.prepare_cached(&format!(
        "SELECT thread, project, profile, coalesce(nullif(model, ''), chose), source,
             {AMOUNTS}, chat
         FROM used WHERE {ASKED_FOR} GROUP BY 1, 2, 3, 4, 5, chat"
    ))?;
    let mut rows = query.query(&whole[..])?;
    let (mut threads, mut projects, mut chats, mut profiles) = (
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
        HashMap::new(),
    );
    let (mut by_project, mut by_profile, mut by_model) = (Sums::new(), Sums::new(), Sums::new());
    let (mut by_device, mut by_chat) = (Sums::new(), Sums::new());
    let mut projects_and_chats = Sums::new();
    let parents = latest_parents(db, &knows.parents)?;
    let mut each = vec![];
    while let Some(row) = rows.next()? {
        let Some(thread) = known::<ThreadId>(&mut threads, db::text(row, 0)?) else {
            continue;
        };
        let its = amounts(row, 5)?;
        let is_in_a_project = !matches!(row.get_ref(1)?, ValueRef::Null);
        if is_in_a_project && let Some(id) = known(&mut projects, db::text(row, 1)?) {
            by_project.add(id, thread, &its);
        }
        let is_in_a_chat = !matches!(row.get_ref(9)?, ValueRef::Null);
        if is_in_a_chat && let Some(id) = known(&mut chats, db::text(row, 9)?) {
            by_chat.add(id, thread, &its);
        }
        if is_in_a_project || is_in_a_chat {
            projects_and_chats.add((), thread, &its);
        }
        if let Some(id) = known(&mut profiles, db::text(row, 2)?) {
            by_profile.add(knows.one_of_its_key(id), thread, &its);
        }
        by_model.add(db::text(row, 3)?, thread, &its);
        if let Some(id) = devices.get(&row.get::<_, i64>(4)?) {
            by_device.add(*id, thread, &its);
        }
        each.push((thread, its));
    }
    let root = |thread: ThreadId| {
        let above = ancestors(thread, |id| parents.get(&id).copied());
        above.last().unwrap_or(thread)
    };
    let mut by_thread = Sums::new();
    let mut all = Sums::new();
    for (thread, its) in &each {
        by_thread.add(root(*thread), *thread, its);
        all.add((), *thread, its);
    }
    let subthreads: HashSet<_> = each.iter().map(|(id, _)| id).collect();
    let subthreads = subthreads.iter().filter(|id| parents.contains_key(id));
    found.details.subthreads = subthreads.count() as u64;
    found.part_counts = PartCounts {
        projects: by_project.0.len() as u64,
        profiles: by_profile.0.len() as u64,
        models: by_model.0.len() as u64,
        devices: by_device.0.len() as u64,
        threads: by_thread.0.len() as u64,
        chats: by_chat.0.len() as u64,
    };
    found.all = all.0.remove(&()).map(|(sum, _)| sum).unwrap_or_default();
    found.projects_and_chats_total = Some(
        projects_and_chats
            .0
            .remove(&())
            .map(|(sum, _)| sum)
            .unwrap_or_default(),
    );
    found.projects = by_project.most();
    found.chats = by_chat.most();
    found.profiles = by_profile.most();
    found.models = by_model.most();
    found.devices = by_device.most();
    found.threads = by_thread.most();
    Ok(())
}

fn devices(db: &Connection) -> Kept<HashMap<i64, DeviceId>> {
    let mut query = db.prepare_cached("SELECT id, worker FROM used_from")?;
    let mut rows = query.query([])?;
    let mut found = HashMap::new();
    while let Some(row) = rows.next()? {
        let device = db::unless_unread("used_from", id(row, 1))?;
        let source: i64 = row.get(0)?;
        found.extend(device.map(|device| (source, device)));
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
