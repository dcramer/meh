use super::{Desk, folders::are_only};
use crate::{log_error, processes, worker::Update};
use meh_proto::event::EventKind;
use std::time::Duration;
use tokio::{sync::broadcast::error::RecvError, time::sleep};

const EVERY: Duration = Duration::from_secs(60);
const TOGETHER: Duration = Duration::from_secs(2);

fn may_leave_or_end_something(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::TurnFinished { .. }
            | EventKind::Background { .. }
            | EventKind::Note { .. }
            | EventKind::Archived { .. }
    )
}

impl Desk {
    pub async fn follow_what_is_left(self) {
        let mut updates = self.worker().updates();
        loop {
            self.look_for_whats_left().await;
            let something_changes = async {
                loop {
                    match updates.recv().await {
                        Ok(Update::Event { event, .. })
                            if may_leave_or_end_something(&event.kind) =>
                        {
                            return;
                        }
                        Ok(_) | Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => std::future::pending().await,
                    }
                }
            };
            tokio::select! {
                () = something_changes => sleep(TOGETHER).await,
                () = sleep(EVERY) => {}
            }
        }
    }

    pub async fn look_for_whats_left(&self) {
        let runners = self.runtime().runners();
        let looks = meh_telemetry::blocking(move || processes::left_running(&runners));
        let Some(mut left) = log_error("couldn't look for what threads left running", looks.await)
        else {
            return;
        };
        left.retain(|thread, _| {
            let its = self.worker().summary(*thread);
            its.is_ok_and(|its| its.archived.is_none())
        });
        self.set_folders(|folders| are_only(folders, left, |there| &mut there.left));
    }
}
