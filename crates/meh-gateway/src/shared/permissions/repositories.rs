use super::{AnyAction, Approval, Look, of_thread, one, why_cant_ask};
use crate::{
    GatewayError, Keep, Result, Step, StoreError, View, While,
    base::db::Stored,
    shared::{
        error,
        github::{KnownRepository, Visit, Visited},
    },
};
use meh_link::{rpc::RpcError, shared::SignInUse};
use meh_proto::{id::ThreadId, thread::ThreadTarget};
use rusqlite::{Connection, OptionalExtension as _, params};

pub const LOOKS: &str = "CREATE TABLE repository_looks (
         id INTEGER PRIMARY KEY,
         thread TEXT NOT NULL,
         repository TEXT NOT NULL,
         at_ms INTEGER NOT NULL,
         counts_for_thread INTEGER NOT NULL
     ) STRICT;
     CREATE INDEX repository_looks_by_thread ON repository_looks (thread);";

const HOUR_MS: u64 = 60 * 60 * 1000;
const MOST_IN_AN_HOUR: u32 = 20;
const MOST_FOR_A_THREAD: u32 = 5;
const MOST_LOOKS_FOR_A_THREAD: u32 = 10;
const TOO_MANY_LOOKS_FOR_A_THREAD: &str = "this thread looked at repositories 10 times already. Go on with what you know. You can look again once the person writes to you";
const TOO_MANY_FOR_A_THREAD: &str = "this thread looked for 5 repositories already. Tell the person which one you need. You can look for more once they write to you";
const TOO_MANY_IN_AN_HOUR: &str =
    "agents looked for 20 repositories in the last hour, and that's the limit. Try again later";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AskedBy {
    pub thread: ThreadId,
    pub target: ThreadTarget,
}

pub fn asked_by<A>(step: &Step, approval: &Approval<A>) -> Result<Option<AskedBy>> {
    let Some(id) = approval.request() else {
        return Ok(None);
    };
    let Some(thread) = one(step.tx(), id)?.map(|its| its.thread()) else {
        return Ok(None);
    };
    let listed = step.index().threads.get(&thread);
    let target = listed.map(|its| its.target);
    let target = target.filter(|its| its.space().is_none());
    Ok(target.map(|target| AskedBy { thread, target }))
}

pub fn asked_ms<A>(step: &Step, approval: &Approval<A>) -> Result<Option<u64>> {
    let request = approval.request().map(|id| one(step.tx(), id));
    Ok(request.transpose()?.flatten().map(|its| its.asked_ms()))
}

pub trait NamesRepository {
    fn repository(&self) -> &str;
}

pub fn has_looked(db: &Connection, thread: ThreadId) -> Stored<bool> {
    let its = "SELECT EXISTS (SELECT 1 FROM repository_looks
         WHERE thread = ?1 AND counts_for_thread = 1)";
    Ok(db.query_row(its, [thread.to_string()], |row| row.get(0))?)
}

pub fn may_look_again(step: &Step, thread: ThreadId) -> Result<()> {
    let again = "UPDATE repository_looks SET counts_for_thread = 0
                 WHERE thread = ?1 AND counts_for_thread = 1";
    let done = step.tx().execute(again, [thread.to_string()]);
    done.map_err(StoreError::from)?;
    Ok(())
}

fn may_look(step: &Step, thread: ThreadId, repository: &str) -> Result<()> {
    let (tx, now_ms) = (step.tx(), step.now_ms());
    let since_ms = now_ms.saturating_sub(HOUR_MS) as i64;
    let counted = || {
        let old = "DELETE FROM repository_looks WHERE at_ms <= ?1 AND
                   (counts_for_thread = 0 OR thread NOT IN (SELECT id FROM threads))";
        tx.execute(old, [since_ms])?;
        let in_an_hour = "SELECT count(*) FROM repository_looks WHERE at_ms > ?1";
        let in_an_hour: u32 = tx.query_row(in_an_hour, [since_ms], |row| row.get(0))?;
        let of_thread = "SELECT count(DISTINCT repository) FROM repository_looks
                         WHERE thread = ?1 AND counts_for_thread = 1 AND repository != ?2";
        let thread = thread.to_string();
        let others = tx.query_row(of_thread, [&*thread, repository], |row| row.get(0));
        let others: u32 = others.optional()?.unwrap_or_default();
        if others >= MOST_FOR_A_THREAD {
            return Ok(Some(TOO_MANY_FOR_A_THREAD));
        }
        let looks = "SELECT count(*) FROM repository_looks
                     WHERE thread = ?1 AND counts_for_thread = 1";
        let looks: u32 = tx.query_row(looks, [&*thread], |row| row.get(0))?;
        if looks >= MOST_LOOKS_FOR_A_THREAD {
            return Ok(Some(TOO_MANY_LOOKS_FOR_A_THREAD));
        }
        if in_an_hour >= MOST_IN_AN_HOUR {
            return Ok(Some(TOO_MANY_IN_AN_HOUR));
        }
        Ok::<_, rusqlite::Error>(None)
    };
    match counted().map_err(StoreError::from)? {
        Some(why) => Err(RpcError::from(why).into()),
        None => Ok(()),
    }
}

fn count(step: &Step, thread: ThreadId, repository: &str) -> Result<()> {
    may_look(step, thread, repository)?;
    let counts = "INSERT INTO repository_looks (thread, repository, at_ms, counts_for_thread)
                  VALUES (?1, ?2, ?3, 1)";
    let look = params![thread.to_string(), repository, step.now_ms() as i64];
    let counted = step.tx().execute(counts, look);
    counted.map_err(StoreError::from)?;
    Ok(())
}

impl Look {
    pub fn view<T>(&self, reads: impl FnOnce(&View) -> T) -> T {
        let Self { gateway } = self;
        gateway.with(|core| reads(&core.view()))
    }

    pub fn may_ask(&self, by: ThreadId, action: &AnyAction) -> Result<()> {
        let all = self.view(|view| view.read(|db| of_thread(db, by)))?;
        match why_cant_ask(&all, action) {
            Some(why) => Err(RpcError::from(why).into()),
            None => Ok(()),
        }
    }

    pub async fn read_public_repository<T>(
        &self,
        by: ThreadId,
        (repository, asks_next): (&str, &AnyAction),
        reads: impl AsyncFnOnce(Visited) -> error::Result<T>,
    ) -> Result<Option<T>> {
        let Self { gateway } = self;
        let checks = |then: fn(&Step, ThreadId, &str) -> Result<()>| {
            gateway.with(|core| {
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    let all = of_thread(step.tx(), by)?;
                    if let Some(why) = why_cant_ask(&all, asks_next) {
                        return Err(RpcError::from(why).into());
                    }
                    then(step, by, repository)
                })?;
                Ok::<_, GatewayError>(core.view().github().clone())
            })
        };
        let github = checks(may_look)?;
        let turn = github.waits_for_turn(SignInUse::Never).await?;
        checks(count)?;
        Ok(match github.visit(turn, repository, reads).await? {
            Visit::Read(read) => Some(read),
            Visit::IsntSeen | Visit::Moved(_) | Visit::MayBeAnother => None,
        })
    }

    pub async fn read_repository_with_sign_in<A: NamesRepository, T>(
        &self,
        approval: &Approval<A>,
        before: KnownRepository,
        reads: impl AsyncFnOnce(Visited) -> error::Result<T>,
    ) -> Result<Visit<T>> {
        let Self { gateway } = self;
        let github = gateway.with(|core| core.view().github().clone());
        let repository = approval.action().repository();
        let turn = github.waits_for_turn(SignInUse::ForThisName).await?;
        let turn = turn.with_known(before);
        Ok(github.visit(turn, repository, reads).await?)
    }
}
