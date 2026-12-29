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
        let knows_spaces = asked.knows_spaces;
        let threads = &mut all.threads;
        threads.retain(|its| its.target.is_shown_if(knows_spaces));
        legacy_chats::reply_as_known(asked.knows_chats, threads);
        Ok(all)
    })
}
