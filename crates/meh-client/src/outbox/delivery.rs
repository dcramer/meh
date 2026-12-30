use super::{Owed, To};
use crate::{link::Link, thread_commands::ToThread};
use meh_link::{
    api::{
        ErrorCode, NotSent,
        spaces::SendToSpace,
        threads::{
            ArchiveThread, DeleteThread, DeleteThreadKeepingArtifacts, EditMessage, RemoveMessage,
            SendMessage,
        },
    },
    client::ClientError,
};
use meh_proto::{
    content::Block,
    event::ReplyTo,
    id::{EditId, MessageId, ThreadId},
};
use std::sync::Arc;

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Arrived {
        not_reworded: Option<(ToThread, String)>,
    },
    NotSent(NotSent),
    Told {
        owed: Owed,
        refused: Option<(ToThread, String)>,
    },
    Unsure,
}

#[derive(Debug)]
pub struct Errand {
    pub id: MessageId,
    pub(super) to: To,
    pub(super) content: Arc<Vec<Block>>,
    pub(super) reply_to: Option<ReplyTo>,
    pub(super) has_waited: bool,
    pub(super) is_reworded: bool,
    pub(super) reworded_by: Option<EditId>,
    pub(super) owed: Option<Owed>,
}

fn is_about_the_message(code: ErrorCode) -> bool {
    !matches!(
        code,
        ErrorCode::SignedOut
            | ErrorCode::NotPaired
            | ErrorCode::Suspended
            | ErrorCode::NoThread
            | ErrorCode::UnknownRequest
            | ErrorCode::Moved
            | ErrorCode::TooOld
    )
}

pub(super) fn why_not(error: &ClientError) -> Option<NotSent> {
    let ClientError::Refused { code, .. } = error else {
        return None;
    };
    Some(match code {
        ErrorCode::Archived => NotSent::Archived,
        ErrorCode::Asked => NotSent::Asked,
        ErrorCode::MovedOn => NotSent::MovedOn,
        code if code.is_certain() && is_about_the_message(*code) => {
            NotSent::Refused(error.to_string())
        }
        _ => return None,
    })
}

impl From<ClientError> for Outcome {
    fn from(error: ClientError) -> Self {
        why_not(&error).map_or(Self::Unsure, Self::NotSent)
    }
}

impl Errand {
    fn thread(&self) -> ThreadId {
        match &self.to {
            To::Thread { thread, .. }
            | To::Space { thread, .. }
            | To::ArtifactMessage { thread, .. } => *thread,
            To::NewThread(start) => start.id,
        }
    }

    pub async fn run(self, link: Link) -> Outcome {
        if let Some((owed, command)) = self.what_is_owed() {
            let told = tell(&link, command).await;
            return told.map_or(Outcome::Unsure, |refused| Outcome::Told { owed, refused });
        }
        if let Err(error) = self.send(&link).await {
            return error.into();
        }
        let told = match self.is_reworded {
            true => tell(&link, self.rewording()).await,
            false => Some(None),
        };
        told.map_or(Outcome::Unsure, |not_reworded| Outcome::Arrived {
            not_reworded,
        })
    }

    pub(super) fn what_is_owed(&self) -> Option<(Owed, ToThread)> {
        let (owed, thread, message) = (self.owed?, self.thread(), self.id);
        let told = match owed {
            Owed::Remove => RemoveMessage { thread, message }.into(),
            Owed::Archive => ArchiveThread { thread }.into(),
            Owed::Delete => DeleteThread { thread }.into(),
            Owed::DeleteKeepingArtifacts => DeleteThreadKeepingArtifacts { thread }.into(),
        };
        Some((owed, told))
    }

    fn rewording(&self) -> ToThread {
        let edit = EditMessage {
            thread: self.thread(),
            message: self.id,
            content: (*self.content).clone(),
            edit: self.reworded_by,
        };
        edit.into()
    }

    pub(super) fn seen(&self) -> Option<u64> {
        match self.to {
            To::Thread { seen, .. } | To::Space { seen, .. } | To::ArtifactMessage { seen, .. } => {
                self.has_waited.then_some(seen)
            }
            To::NewThread(_) => None,
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the outbox shows the message while it's sent"
    )]
    async fn send(&self, link: &Link) -> Result<(), ClientError> {
        match &self.to {
            To::Thread { thread, .. } => {
                let message = SendMessage {
                    thread: *thread,
                    id: self.id,
                    content: (*self.content).clone(),
                    seen: self.seen(),
                    reply_to: self.reply_to.clone(),
                };
                link.set(message).await
            }
            To::Space {
                space,
                profile,
                choice,
                ..
            } => {
                let message = SendToSpace {
                    space: *space,
                    id: self.id,
                    content: (*self.content).clone(),
                    profile: *profile,
                    choice: choice.clone(),
                    seen: self.seen(),
                    reply_to: self.reply_to.clone(),
                };
                link.set(message).await.map(drop)
            }
            To::NewThread(start) => {
                let mut start = start.clone();
                (start.content, start.message) = ((*self.content).clone(), Some(self.id));
                start.may_wait = true;
                link.set(*start).await
            }
            To::ArtifactMessage {
                artifact, thread, ..
            } => {
                let text = self
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        meh_proto::content::Block::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let message = meh_link::api::living_artifacts::SendArtifactMessage {
                    artifact: *artifact,
                    thread: *thread,
                    id: self.id,
                    text,
                    seen: self.seen(),
                };
                link.set(message).await
            }
        }
    }
}

async fn tell(link: &Link, told: ToThread) -> Option<Option<(ToThread, String)>> {
    match told.clone().send(link).await {
        Ok(()) => Some(None),
        Err(error) => why_not(&error).map(|_| Some((told, error.to_string()))),
    }
}
