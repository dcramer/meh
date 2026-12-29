use crate::rpc::Peer;
use meh_harness::elicitation::cancel_result;
use serde_json::Value;
use tokio::sync::{mpsc, watch};

pub(super) struct Prompts {
    incoming: mpsc::Sender<Prompt>,
    pending: Vec<(Value, watch::Sender<bool>)>,
}

pub(super) struct Prompt {
    pub message: Value,
    pub peer: Option<Peer>,
    pub cancelled: watch::Receiver<bool>,
}

impl Drop for Prompt {
    fn drop(&mut self) {
        if let Some(peer) = self.peer.take()
            && !*self.cancelled.borrow()
        {
            let _ = peer.respond(self.message["id"].take(), cancel_result());
        }
    }
}

impl Prompts {
    pub fn channel() -> (Self, mpsc::Receiver<Prompt>) {
        let (incoming, receiver) = mpsc::channel(16);
        (
            Self {
                incoming,
                pending: vec![],
            },
            receiver,
        )
    }

    pub fn send(&mut self, message: Value, peer: Option<Peer>) -> Result<(), &'static str> {
        self.pending.retain(|(_, cancel)| !cancel.is_closed());
        let (cancel, cancelled) = watch::channel(false);
        self.pending.push((message["id"].clone(), cancel));
        self.incoming
            .try_send(Prompt {
                message,
                peer,
                cancelled,
            })
            .map_err(|_| "it asked too many questions at once")
    }

    pub fn cancel(&mut self, id: &Value) {
        if let Some((_, cancel)) = self.pending.iter().find(|(pending, _)| pending == id) {
            cancel.send_replace(true);
        }
    }
}
