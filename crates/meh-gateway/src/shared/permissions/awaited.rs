use crate::{Result, Step, base::db::Stored};
use meh_link::shared::{State, ToolOwner};
use meh_proto::id::ThreadId;
use rusqlite::{Connection, params};

pub const AWAITED: &str = "CREATE TABLE awaited_sign_ins (
         thread TEXT NOT NULL,
         whose TEXT NOT NULL,
         PRIMARY KEY (thread, whose)
     ) STRICT, WITHOUT ROWID;";

pub const HEARS_OF_IT: &str = "Tell them that. Once it is set up, meh starts you again with its tools \
     and you hear from it, so end your turn if you need them";

pub fn await_sign_in(db: &Connection, thread: ThreadId, whose: ToolOwner) -> Stored<()> {
    let its = "INSERT INTO awaited_sign_ins (thread, whose) VALUES (?1, ?2) ON CONFLICT DO NOTHING";
    db.execute(its, params![thread.to_string(), whose.to_string()])?;
    Ok(())
}

pub fn forget_awaited(db: &Connection, thread: ThreadId, whose: ToolOwner) -> Stored<()> {
    let its = "DELETE FROM awaited_sign_ins WHERE thread = ?1 AND whose = ?2";
    db.execute(its, params![thread.to_string(), whose.to_string()])?;
    Ok(())
}

pub fn forget_all_awaited(db: &Connection, thread: ThreadId) -> Stored<()> {
    let its = "DELETE FROM awaited_sign_ins WHERE thread = ?1";
    db.execute(its, [thread.to_string()])?;
    Ok(())
}

pub fn awaited(db: &Connection) -> Stored<Vec<(ThreadId, ToolOwner)>> {
    let mut query = db.prepare_cached("SELECT thread, whose FROM awaited_sign_ins")?;
    let rows = query.query_map([], |row| {
        let text = |at| Ok::<_, rusqlite::Error>(row.get_ref(at)?.as_str().ok().map(str::to_owned));
        Ok(text(0)?.zip(text(1)?))
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let read = |(thread, whose): (String, String)| thread.parse().ok().zip(whose.parse().ok());
    Ok(rows.into_iter().flatten().filter_map(read).collect())
}

fn is_there(settings: &State, whose: ToolOwner) -> bool {
    match whose {
        ToolOwner::Connector(id) => settings.connectors.contains_key(&id),
        ToolOwner::Extension(id) => settings.has_on(id.as_str()),
    }
}

pub fn forget_awaited_of_removed(step: &mut Step) -> Result<()> {
    for (thread, whose) in awaited(step.tx())? {
        if is_there(&step.index().state, whose) && !is_there(step.settings(), whose) {
            forget_awaited(step.tx(), thread, whose)?;
        }
    }
    Ok(())
}
