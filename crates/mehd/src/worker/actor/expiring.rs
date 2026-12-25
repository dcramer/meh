use super::{
    super::{Result, WorkerError},
    Actor,
};
use crate::{
    habitat::LivesIn,
    store::{Change, inbox::ItemChange},
};
use meh_proto::event::EventKind;
use meh_thread::{AsArchived, AsExpired};

impl Actor {
    pub(super) async fn expire_by_itself(&mut self, seen: AsArchived) -> Result<()> {
        if self.summary.has_expired() {
            return Ok(());
        }
        let (store, thread) = (&self.shared.store, self.thread);
        let is_waited_for =
            self.local.is_wanted_back || store.with(|store| store.has_words_waiting(thread))?;
        if is_waited_for || AsArchived::of(&self.summary) != Some(seen) {
            return Err(WorkerError::ArchivedAgain);
        }
        self.expire(seen.archived_at_ms).await
    }

    pub(super) async fn expire(&mut self, archived_at_ms: u64) -> Result<()> {
        if self.summary.has_expired() {
            return Ok(());
        }
        let is_that_archive =
            self.summary.archived.is_some() && self.summary.archived_at_ms == Some(archived_at_ms);
        if !is_that_archive || self.unpacking.is_some() || self.is_running() {
            return Err(WorkerError::ArchivedAgain);
        }
        let has_no_folder = self.has_no_folder().await;
        self.halt().await;
        self.happened(self.what_it_leaves(None));
        self.write_unsaved()?;
        let mut local = self.next_local();
        local.leave_session();
        local.removed = has_no_folder;
        local.is_wanted_back = false;
        local.forgotten = false;
        self.commit(Change {
            events: vec![EventKind::Expired],
            items: vec![ItemChange::WithdrawWhatsLeft],
            local: Some(local),
            ..Change::default()
        })?;
        self.forget_secrets();
        self.facts.clear();
        Ok(())
    }

    pub(super) async fn delete_by_itself(&mut self, seen: AsExpired) -> Result<()> {
        if AsExpired::of(&self.summary) != Some(seen) {
            return Err(WorkerError::ArchivedAgain);
        }
        let has_only_its_words = match &self.local.lives_in {
            LivesIn::Folder => true,
            LivesIn::Host => self.local.forgotten,
            LivesIn::Sandbox(its) => self.local.forgotten && its.room.is_gone(),
        };
        if !has_only_its_words {
            return Err(WorkerError::HasMoreLeft);
        }
        self.delete().await
    }

    pub(super) async fn has_no_folder(&mut self) -> bool {
        self.local.removed && !(self.local.is_wanted_back && self.has_its_folder().await)
    }

    async fn has_its_folder(&mut self) -> bool {
        let habitat = self.habitat();
        let own = self.local.worktree.branch.clone();
        let is_own = |(_, branch): (String, Option<String>)| branch == Some(own);
        habitat.is_there()
            && habitat
                .checked_out()
                .await
                .is_ok_and(|its| its.is_some_and(is_own))
    }
}
