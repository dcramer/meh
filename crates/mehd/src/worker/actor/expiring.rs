use super::{
    super::{Result, WorkerError},
    Actor,
};
use crate::store::{Change, inbox::ItemChange};
use meh_proto::event::EventKind;

impl Actor {
    pub(super) async fn expire(&mut self, archived_at_ms: u64) -> Result<()> {
        if self.summary.has_expired() {
            return Ok(());
        }
        let is_that_archive =
            self.summary.archived.is_some() && self.summary.archived_at_ms == Some(archived_at_ms);
        if !is_that_archive || self.unpacking.is_some() || self.is_running() {
            return Err(WorkerError::ArchivedAgain);
        }
        let came_back = self.local.is_wanted_back && self.has_its_folder().await;
        self.halt().await;
        self.happened(self.what_it_leaves(None));
        self.write_unsaved()?;
        let mut local = self.next_local();
        local.leave_session();
        local.removed &= !came_back;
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
