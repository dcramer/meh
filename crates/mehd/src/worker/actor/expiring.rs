use super::{
    super::{Result, WorkerError},
    Actor,
};
use crate::store::{Change, Renewal, inbox::ItemChange};
use meh_proto::event::EventKind;

impl Actor {
    pub(super) async fn expire(&mut self, archived_at_ms: u64) -> Result<()> {
        let is_that_archive = self.summary.archived_at_ms == Some(archived_at_ms);
        if !is_that_archive || self.unpacking.is_some() {
            return Err(WorkerError::ArchivedAgain);
        }
        let has_no_folder = self.has_no_folder().await;
        self.halt().await;
        self.happened(self.clear_background_work(None));
        self.write_unsaved()?;
        let mut local = self.next_local();
        local.leave_session();
        local.removed = has_no_folder;
        local.is_wanted_back = false;
        local.forgotten = false;
        local.renewal = Renewal::default();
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

    pub(super) async fn has_no_folder(&mut self) -> bool {
        self.local.removed && !(self.local.is_wanted_back && self.has_its_folder().await)
    }

    async fn has_its_folder(&mut self) -> bool {
        let habitat = self.habitat();
        habitat.exists()
            && habitat
                .checkout_matches_expectations()
                .await
                .is_ok_and(|matches| matches)
    }
}
