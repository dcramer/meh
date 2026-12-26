use super::db::{Stored, id, json, parse, text};
use rusqlite::{Connection, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IfUnread {
    Goes,
    Stays,
}

macro_rules! kinds {
    ($($kind:ident $name:literal $if_unread:ident,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum KeptKind {
            $($kind,)+
        }

        impl KeptKind {
            #[cfg(test)]
            pub const ALL: &[Self] = &[$(Self::$kind,)+];

            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$kind => $name,)+
                }
            }

            pub const fn if_unread(self) -> IfUnread {
                match self {
                    $(Self::$kind => IfUnread::$if_unread,)+
                }
            }
        }
    };
}

kinds! {
    BroughtBy "brought_by" Stays,
    Build "build" Goes,
    Changed "changed" Goes,
    Click "click" Goes,
    ConnectorKey "connector_key" Stays,
    ExtensionCatalog "extension_catalog" Goes,
    FlaggedThrough "flagged_through" Goes,
    FoundAgent "found_agent" Goes,
    Handed "handed" Goes,
    HeldAnswer "held_answer" Goes,
    Icon "icon" Goes,
    LastHere "last_here" Goes,
    LeftoverAgents "leftover agents" Goes,
    MadeOn "made_on" Stays,
    Notifications "notifications" Goes,
    PanelsOpened "panels_opened" Goes,
    Placed "placed" Goes,
    ProviderModels "provider_models" Goes,
    PullRequest "pr" Goes,
    PushRegistration "push_registration" Goes,
    Raised "raised" Goes,
    Ran "ran" Goes,
    ReadUpto "read_upto" Goes,
    Receipt "receipt" Goes,
    ReceiptKey "receipt-key" Goes,
    Replaced "replaced" Stays,
    SignedOut "signed_out_connector" Goes,
    SignedOutAccount "signed_out_account" Goes,
    SkillSource "skill source" Goes,
    SkillsBrought "skills brought" Goes,
    Starting "starting" Goes,
    StillOpen "still_open_connector" Goes,
    StillOpenAccount "still_open_account" Goes,
    WaitingCommand "waiting_command" Goes,
    Wanted "wanted" Goes,
    Todos "wanted_sign_ins" Goes,
}

fn rows(db: &Connection, kind: KeptKind) -> Stored<Vec<(String, String)>> {
    let mut query = db.prepare("SELECT id, held FROM kept WHERE kind = ?1")?;
    let rows = query.query_map([kind.name()], |row| Ok((text(row, 0)?, text(row, 1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn kept<K: FromStr + Ord, V: DeserializeOwned>(
    db: &Connection,
    kind: KeptKind,
) -> Stored<BTreeMap<K, V>> {
    let mut found = BTreeMap::new();
    for (key, held) in rows(db, kind)? {
        match (id(&key), parse(&held), kind.if_unread()) {
            (Ok(key), Ok(held), _) => drop(found.insert(key, held)),
            (.., IfUnread::Stays) => {
                tracing::warn!(kind = kind.name(), "left something kept that can't be read");
            }
            (.., IfUnread::Goes) => {
                let kind_name = kind.name();
                tracing::warn!(
                    kind = kind_name,
                    "dropped something kept that can't be read"
                );
                if let Err(error) = keep(db, kind, &key, None::<&()>) {
                    meh_telemetry::report!(error, "couldn't drop something that can't be read");
                }
            }
        }
    }
    Ok(found)
}

pub fn kept_for<K: FromStr>(db: &Connection, kind: KeptKind) -> Stored<Vec<K>> {
    let ids = rows(db, kind)?.into_iter();
    Ok(ids.filter_map(|(key, _)| id(&key).ok()).collect())
}

pub fn keep(
    db: &Connection,
    kind: KeptKind,
    id: &impl ToString,
    held: Option<&impl Serialize>,
) -> Stored<()> {
    let id = id.to_string();
    match held {
        Some(held) => db.execute(
            "INSERT INTO kept (kind, id, held) VALUES (?1, ?2, ?3)
             ON CONFLICT (kind, id) DO UPDATE SET held = excluded.held",
            params![kind.name(), id, json(held)],
        ),
        None => db.execute(
            "DELETE FROM kept WHERE kind = ?1 AND id = ?2",
            [kind.name(), &id],
        ),
    }?;
    Ok(())
}
