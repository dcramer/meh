use super::metrics::sizes_on;
use crate::{
    Gateway, Result,
    shared::{access::Caller, legacy_chats},
};
use meh_link::{
    api::threads::{ArchivedThreads, ListArchived, PutAwayAs},
    archived::archived,
};
use std::collections::BTreeMap;

pub async fn list_archived(
    gateway: Gateway,
    _: Caller,
    asked: ListArchived,
) -> Result<ArchivedThreads> {
    gateway.with(|core| {
        let view = core.view();
        let sizes = match asked.which {
            PutAwayAs::Archived => sizes_on(&view, asked.device)?,
            PutAwayAs::Expired => BTreeMap::new(),
        };
        let mut all = archived(view.index(), &sizes, &asked);
        legacy_chats::reply_as_known(asked.knows_chats, &mut all.threads);
        Ok(all)
    })
}
