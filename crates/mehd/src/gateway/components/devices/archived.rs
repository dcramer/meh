use super::measured::sizes_on;
use crate::gateway::{Gateway, Result, shared::access::Caller};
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
        Ok(archived(view.index(), &sizes, &asked))
    })
}
