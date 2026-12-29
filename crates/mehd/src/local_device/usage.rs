use super::{LocalDevice, TRY_AGAIN};
use crate::{store::ends_a_turn, worker::Update};
use meh_daemon_common::formatting::error_string;
use meh_link::api::worker_rpc;
use tokio::sync::broadcast::{Receiver, error::RecvError};

const AT_ONCE: usize = 200;

impl LocalDevice {
    pub(super) async fn hand_over_usage(&self) {
        let mut updates = self.worker().updates();
        let mut had = None;
        loop {
            match self.hand_over_after(&mut had).await {
                Ok(()) if !a_turn_ends(&mut updates).await => return,
                Ok(()) => {}
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't hand over usage");
                    tokio::time::sleep(TRY_AGAIN).await;
                }
            }
        }
    }

    async fn hand_over_after(&self, had: &mut Option<u64>) -> Result<(), String> {
        let ledger = self.worker().ledger().map_err(error_string)?;
        loop {
            let turns = match *had {
                None => vec![],
                Some(had) => self
                    .worker()
                    .used_after(had, AT_ONCE)
                    .map_err(error_string)?,
            };
            let last = turns.last().map(|turn| turn.number);
            if had.is_some() && last.is_none() {
                return Ok(());
            }
            let ledger = ledger.clone();
            let has = self.ask(worker_rpc::TurnsUsed { ledger, turns }).await;
            let has = has.map_err(error_string)?;
            if let Some(last) = last.filter(|last| has < *last) {
                return Err(format!("the gateway has {has} of {last} turns"));
            }
            *had = Some(has);
        }
    }
}

async fn a_turn_ends(updates: &mut Receiver<Update>) -> bool {
    loop {
        match updates.recv().await {
            Ok(Update::CommitsCounted) => return true,
            Ok(Update::Event { event, .. }) if ends_a_turn(&event.kind) => return true,
            Err(RecvError::Lagged(_)) => return true,
            Err(RecvError::Closed) => return false,
            Ok(_) => {}
        }
    }
}
