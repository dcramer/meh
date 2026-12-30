use crate::{Result, Step, base::db::Stored};
use meh_link::{
    api::{
        News,
        permissions::{AwaitedAuth, AwaitedSignIn},
    },
    shared::{State, ToolOwner},
};
use meh_proto::id::{PermissionId, ThreadId};
use rusqlite::{Connection, params};
use std::collections::BTreeSet;

pub const AWAITED: &str = "CREATE TABLE awaited_sign_ins (
         thread TEXT NOT NULL,
         whose TEXT NOT NULL,
         PRIMARY KEY (thread, whose)
     ) STRICT, WITHOUT ROWID;";

pub const AWAITED_DETAILS: &str = "ALTER TABLE awaited_sign_ins ADD COLUMN permission TEXT;
     ALTER TABLE awaited_sign_ins ADD COLUMN needs TEXT NOT NULL DEFAULT 'sign_in';";

pub const HEARS_OF_IT: &str = "Tell them that. Once it is set up, meh starts you again with its tools \
     and you hear from it, so end your turn if you need them";

fn needs_text(needs: AwaitedAuth) -> &'static str {
    match needs {
        AwaitedAuth::SignIn => "sign_in",
        AwaitedAuth::Key => "key",
        AwaitedAuth::Unknown => "unknown",
    }
}

fn read_needs(text: Option<&str>) -> AwaitedAuth {
    match text {
        Some("sign_in") => AwaitedAuth::SignIn,
        Some("key") => AwaitedAuth::Key,
        _ => AwaitedAuth::Unknown,
    }
}

fn read_entry(
    whose: Option<String>,
    permission: Option<String>,
    needs: Option<String>,
) -> Option<AwaitedSignIn> {
    let whose = whose?.parse().ok()?;
    let permission = permission.and_then(|text| text.parse::<PermissionId>().ok());
    let needs = read_needs(needs.as_deref());
    Some(AwaitedSignIn {
        whose,
        permission,
        needs,
    })
}

pub fn awaited_of_thread(db: &Connection, thread: ThreadId) -> Stored<Vec<AwaitedSignIn>> {
    let mut query = db.prepare_cached(
        "SELECT whose, permission, needs FROM awaited_sign_ins WHERE thread = ?1 ORDER BY whose",
    )?;
    let rows = query.query_map([thread.to_string()], |row| {
        let text = |at| Ok::<_, rusqlite::Error>(row.get_ref(at)?.as_str().ok().map(str::to_owned));
        Ok((text(0)?, text(1)?, text(2)?))
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(whose, permission, needs)| read_entry(whose, permission, needs))
        .collect())
}

fn show_for_thread(step: &mut Step, thread: ThreadId) -> Result<()> {
    let awaited = awaited_of_thread(step.tx(), thread)?;
    step.show(News::AwaitedSignIns { thread, awaited });
    Ok(())
}

pub fn await_sign_in(step: &mut Step, thread: ThreadId, entry: AwaitedSignIn) -> Result<()> {
    let is_live = step
        .index()
        .threads
        .get(&thread)
        .is_some_and(|its| its.summary.archived.is_none());
    if !is_live {
        return Ok(());
    }
    let its = "INSERT INTO awaited_sign_ins (thread, whose, permission, needs)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (thread, whose) DO UPDATE SET
             permission = COALESCE(excluded.permission, awaited_sign_ins.permission),
             needs = excluded.needs";
    step.tx()
        .execute(
            its,
            params![
                thread.to_string(),
                entry.whose.to_string(),
                entry.permission.map(|id| id.to_string()),
                needs_text(entry.needs),
            ],
        )
        .map_err(crate::StoreError::from)?;
    show_for_thread(step, thread)
}

pub fn forget_awaited(step: &mut Step, thread: ThreadId, whose: ToolOwner) -> Result<()> {
    let its = "DELETE FROM awaited_sign_ins WHERE thread = ?1 AND whose = ?2";
    let changed = step
        .tx()
        .execute(its, params![thread.to_string(), whose.to_string()])
        .map_err(crate::StoreError::from)?;
    if changed > 0 || step.index().awaited_sign_ins.contains_key(&thread) {
        show_for_thread(step, thread)?;
    }
    Ok(())
}

pub fn forget_all_awaited(step: &mut Step, thread: ThreadId) -> Result<()> {
    let its = "DELETE FROM awaited_sign_ins WHERE thread = ?1";
    let changed = step
        .tx()
        .execute(its, [thread.to_string()])
        .map_err(crate::StoreError::from)?;
    if changed > 0 || step.index().awaited_sign_ins.contains_key(&thread) {
        step.show(News::AwaitedSignIns {
            thread,
            awaited: vec![],
        });
    }
    Ok(())
}

pub fn awaited(db: &Connection) -> Stored<Vec<(ThreadId, AwaitedSignIn)>> {
    let mut query = db.prepare_cached(
        "SELECT thread, whose, permission, needs FROM awaited_sign_ins ORDER BY thread, whose",
    )?;
    let rows = query.query_map([], |row| {
        let text = |at| Ok::<_, rusqlite::Error>(row.get_ref(at)?.as_str().ok().map(str::to_owned));
        Ok((text(0)?, text(1)?, text(2)?, text(3)?))
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let read = |(thread, whose, permission, needs): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    )| {
        let thread = thread?.parse().ok()?;
        let entry = read_entry(whose, permission, needs)?;
        Some((thread, entry))
    };
    Ok(rows.into_iter().filter_map(read).collect())
}

fn is_there(settings: &State, whose: ToolOwner) -> bool {
    match whose {
        ToolOwner::Connector(id) => settings.connectors.contains_key(&id),
        ToolOwner::Extension(id) => settings.has_on(id.as_str()),
    }
}

pub fn forget_awaited_of_removed(step: &mut Step) -> Result<()> {
    let mut changed = BTreeSet::new();
    for (thread, entry) in awaited(step.tx())? {
        if is_there(&step.index().state, entry.whose) && !is_there(step.settings(), entry.whose) {
            step.tx()
                .execute(
                    "DELETE FROM awaited_sign_ins WHERE thread = ?1 AND whose = ?2",
                    params![thread.to_string(), entry.whose.to_string()],
                )
                .map_err(crate::StoreError::from)?;
            changed.insert(thread);
        }
    }
    for thread in changed {
        show_for_thread(step, thread)?;
    }
    Ok(())
}
