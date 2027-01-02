use super::book::{Book, Listener, Membership, Subscription};
use crate::base::{
    Tx,
    db::{Stored, id, json, parse, those_read},
};
use meh_link::shared::ToolOwner;
use meh_proto::id::{AutomationId, EventSubscriptionId, ThreadId};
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

pub const AUTOMATION_TABLES: &str = "\
CREATE TABLE event_automations (
    automation TEXT PRIMARY KEY,
    subscription TEXT NOT NULL,
    membership TEXT NOT NULL
) STRICT, WITHOUT ROWID;";

pub const THREAD_SUBSCRIPTIONS: &str = "\
CREATE TABLE event_subscriptions_by_thread (
    id TEXT PRIMARY KEY,
    owner TEXT NOT NULL,
    thread TEXT NOT NULL,
    name TEXT NOT NULL,
    arguments TEXT NOT NULL,
    progress TEXT NOT NULL,
    UNIQUE (owner, thread, name, arguments)
) STRICT, WITHOUT ROWID;
INSERT INTO event_subscriptions_by_thread
    SELECT id, owner, '', name, arguments, progress FROM event_subscriptions;
DROP TABLE event_subscriptions;
ALTER TABLE event_subscriptions_by_thread RENAME TO event_subscriptions;";

type SubscriptionRow = (String, String, String, String, String, String);

fn read_subscription(
    (key, owner, thread, name, arguments, progress): SubscriptionRow,
) -> Stored<(EventSubscriptionId, Subscription)> {
    let subscription = Subscription {
        owner: id::<ToolOwner>(&owner)?,
        thread: match thread.as_str() {
            "" => None,
            its => Some(id(its)?),
        },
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

fn read_automation(
    (automation, subscription, membership): (String, String, String),
) -> Stored<(AutomationId, (EventSubscriptionId, Membership))> {
    let joined = (id(&subscription)?, parse(&membership)?);
    Ok((id(&automation)?, joined))
}

pub fn load(tx: &Tx) -> Stored<Book> {
    let all = "SELECT id, owner, thread, name, arguments, progress FROM event_subscriptions";
    let subscriptions: BTreeMap<_, _> =
        those_read(tx, "event_subscriptions", all, [], read_subscription)?;
    let all = "SELECT subscription, thread, listener FROM event_listeners";
    let mut listeners: BTreeMap<_, _> = those_read(tx, "event_listeners", all, [], read_listener)?;
    listeners.retain(|(subscription, _), _| subscriptions.contains_key(subscription));
    let all = "SELECT automation, subscription, membership FROM event_automations";
    let mut automations: BTreeMap<_, _> =
        those_read(tx, "event_automations", all, [], read_automation)?;
    automations.retain(|_, (subscription, _)| subscriptions.contains_key(subscription));
    Ok(Book {
        subscriptions,
        listeners,
        automations,
    })
}

fn save_subscription(tx: &Tx, id: EventSubscriptionId, its: &Subscription) -> Stored<()> {
    let save = "INSERT OR REPLACE INTO event_subscriptions
                (id, owner, thread, name, arguments, progress) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
    let arguments = its.arguments.to_string();
    let (id, owner) = (id.to_string(), its.owner.to_string());
    let thread = its.thread.map(|its| its.to_string()).unwrap_or_default();
    let row = params![id, owner, thread, its.name, arguments, json(&its.progress)];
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
    for automation in before.automations.keys() {
        if !now.automations.contains_key(automation) {
            let delete = "DELETE FROM event_automations WHERE automation = ?1";
            tx.execute(delete, [automation.to_string()])?;
        }
    }
    for (automation, its) in &now.automations {
        if before.automations.get(automation) != Some(its) {
            let (subscription, membership) = its;
            let save = "INSERT OR REPLACE INTO event_automations
                        (automation, subscription, membership) VALUES (?1, ?2, ?3)";
            let row = [
                automation.to_string(),
                subscription.to_string(),
                json(membership),
            ];
            tx.execute(save, row)?;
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
