use super::book::{Book, Listener, Subscription};
use crate::base::{
    Tx,
    db::{Stored, id, json, parse, those_read},
};
use meh_link::shared::ToolOwner;
use meh_proto::id::{EventSubscriptionId, ThreadId};
use rusqlite::params;
use std::collections::BTreeMap;

pub const TABLES: &str = "\
CREATE TABLE event_subscriptions (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    name TEXT NOT NULL,
    arguments TEXT NOT NULL,
    progress TEXT NOT NULL,
    UNIQUE (owner, name, arguments)
) STRICT, WITHOUT ROWID;
CREATE TABLE event_listeners (
    subscription TEXT NOT NULL,
    thread TEXT NOT NULL,
    listener TEXT NOT NULL,
    PRIMARY KEY (subscription, thread)
) STRICT, WITHOUT ROWID;
CREATE INDEX event_listeners_by_thread ON event_listeners (thread);";

type SubscriptionRow = (String, String, String, String, String);

fn read_subscription(
    (key, owner, name, arguments, progress): SubscriptionRow,
) -> Stored<(EventSubscriptionId, Subscription)> {
    let subscription = Subscription {
        owner: id::<ToolOwner>(&owner)?,
        name,
        arguments: parse(&arguments)?,
        progress: parse(&progress)?,
    };
    Ok((id(&key)?, subscription))
}

fn read_listener(
    (subscription, thread, listener): (String, String, String),
) -> Stored<((EventSubscriptionId, ThreadId), Listener)> {
    Ok(((id(&subscription)?, id(&thread)?), parse(&listener)?))
}

pub fn load(tx: &Tx) -> Stored<Book> {
    let all = "SELECT id, owner, name, arguments, progress FROM event_subscriptions";
    let subscriptions: BTreeMap<_, _> =
        those_read(tx, "event_subscriptions", all, [], read_subscription)?;
    let all = "SELECT subscription, thread, listener FROM event_listeners";
    let mut listeners: BTreeMap<_, _> = those_read(tx, "event_listeners", all, [], read_listener)?;
    listeners.retain(|(subscription, _), _| subscriptions.contains_key(subscription));
    Ok(Book {
        subscriptions,
        listeners,
    })
}

fn save_subscription(tx: &Tx, id: EventSubscriptionId, its: &Subscription) -> Stored<()> {
    let save = "INSERT OR REPLACE INTO event_subscriptions
                (id, owner, name, arguments, progress) VALUES (?1, ?2, ?3, ?4, ?5)";
    let arguments = its.arguments.to_string();
    let (id, owner) = (id.to_string(), its.owner.to_string());
    let row = params![id, owner, its.name, arguments, json(&its.progress)];
    tx.execute(save, row)?;
    Ok(())
}

pub fn save(tx: &Tx, before: &Book, now: &Book) -> Stored<()> {
    for (subscription, thread) in before.listeners.keys() {
        if !now.listeners.contains_key(&(*subscription, *thread)) {
            let delete = "DELETE FROM event_listeners WHERE subscription = ?1 AND thread = ?2";
            tx.execute(delete, [subscription.to_string(), thread.to_string()])?;
        }
    }
    for id in before.subscriptions.keys() {
        if !now.subscriptions.contains_key(id) {
            let delete = "DELETE FROM event_subscriptions WHERE id = ?1";
            tx.execute(delete, [id.to_string()])?;
        }
    }
    for (id, its) in &now.subscriptions {
        if before.subscriptions.get(id) != Some(its) {
            save_subscription(tx, *id, its)?;
        }
    }
    for (key @ (subscription, thread), its) in &now.listeners {
        if before.listeners.get(key) != Some(its) {
            let save = "INSERT OR REPLACE INTO event_listeners
                        (subscription, thread, listener) VALUES (?1, ?2, ?3)";
            let row = [subscription.to_string(), thread.to_string(), json(its)];
            tx.execute(save, row)?;
        }
    }
    Ok(())
}
