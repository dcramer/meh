use super::Desk;
use crate::{store::ends_a_turn, words::say, worker::Update};
use meh_link::{
    answer::Failure,
    api::{Report, ask, usage::ThreadUsed},
};
use meh_proto::id::ThreadId;
use std::time::Duration;
use tokio::sync::{
    broadcast::{Receiver, error::RecvError},
    mpsc,
};

const AT_ONCE: usize = 200;
const TRY_AGAIN: Duration = Duration::from_secs(60);

impl Desk {
    pub(super) async fn hand_over_usage(&self, gateway: mpsc::Sender<Report>) {
        let mut updates = self.worker().updates();
        let handing_over = async {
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
        };
        tokio::select! {
            () = handing_over => {}
            () = gateway.closed() => {}
        }
    }

    pub async fn thread_used(&self, thread: ThreadId) -> Result<ThreadUsed, Failure> {
        self.hand_over_after(&mut None).await?;
        self.ask(ask::ThreadUsed { thread }).await
    }

    async fn hand_over_after(&self, had: &mut Option<u64>) -> Result<(), String> {
        let ledger = self.worker().ledger().map_err(say)?;
        loop {
            let turns = match *had {
                None => vec![],
                Some(had) => self.worker().used_after(had, AT_ONCE).map_err(say)?,
            };
            let last = turns.last().map(|turn| turn.number);
            if had.is_some() && last.is_none() {
                return Ok(());
            }
            let ledger = ledger.clone();
            let has = self.ask(ask::TurnsUsed { ledger, turns }).await;
            let has = has.map_err(say)?;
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
            Ok(Update::Event { event, .. }) if ends_a_turn(&event.kind) => return true,
            Err(RecvError::Lagged(_)) => return true,
            Err(RecvError::Closed) => return false,
            Ok(_) => {}
        }
    }
}
