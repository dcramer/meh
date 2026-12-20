use super::{NotSent, Owed, To};
use crate::link::Link;
use meh_link::{
    api::{ErrorCode, ThreadCommand},
    client::ClientError,
};
use meh_proto::{
    content::Block,
    id::{MessageId, ThreadId},
};

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Arrived {
        not_reworded: Option<(ThreadCommand, String)>,
    },
    NotSent(NotSent),
    Told {
        owed: Owed,
        refused: Option<(ThreadCommand, String)>,
    },
    Unsure,
}

#[derive(Debug)]
pub struct Errand {
    pub id: MessageId,
    pub(super) to: To,
    pub(super) content: Vec<Block>,
    pub(super) has_waited: bool,
    pub(super) is_reworded: bool,
    pub(super) owed: Option<Owed>,
}

fn is_about_the_message(code: ErrorCode) -> bool {
    !matches!(
        code,
        ErrorCode::SignedOut
            | ErrorCode::NotPaired
            | ErrorCode::BadSignature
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
            To::Thread { thread, .. } => *thread,
            To::NewThread(start) => start.id,
        }
    }

    pub async fn run(self, link: Link) -> Outcome {
        if let Some((owed, command)) = self.what_is_owed() {
            let told = tell(&link, self.thread(), command).await;
            return told.map_or(Outcome::Unsure, |refused| Outcome::Told { owed, refused });
        }
        if let Err(error) = self.send(&link).await {
            return error.into();
        }
        let told = match self.is_reworded {
            true => tell(&link, self.thread(), self.rewording()).await,
            false => Some(None),
        };
        told.map_or(Outcome::Unsure, |not_reworded| Outcome::Arrived {
            not_reworded,
        })
    }

    pub(super) fn what_is_owed(&self) -> Option<(Owed, ThreadCommand)> {
        let owed = self.owed?;
        let command = match owed {
            Owed::Remove => ThreadCommand::Remove { message: self.id },
            Owed::WordsOfAnOlderApp => self.rewording(),
            Owed::Archive => ThreadCommand::Archive {
                drop_folders: vec![],
            },
            Owed::Delete => ThreadCommand::Delete,
        };
        Some((owed, command))
    }

    fn rewording(&self) -> ThreadCommand {
        ThreadCommand::Edit {
            message: self.id,
            content: self.content.clone(),
        }
    }

    pub(super) fn seen(&self) -> Option<u64> {
        match self.to {
            To::Thread { seen, .. } => self.has_waited.then_some(seen),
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
                let command = ThreadCommand::Send {
                    id: Some(self.id),
                    content: self.content.clone(),
                    from: None,
                    seen: self.seen(),
                };
                link.tell_thread(*thread, command).await.map(drop)
            }
            To::NewThread(start) => {
                let mut start = start.clone();
                (start.content, start.message) = (self.content.clone(), Some(self.id));
                link.start_thread(*start).await.map(drop)
            }
        }
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "what it changes was shown when the person changed it"
)]
async fn tell(
    link: &Link,
    thread: ThreadId,
    command: ThreadCommand,
) -> Option<Option<(ThreadCommand, String)>> {
    match link.tell_thread(thread, command.clone()).await {
        Ok(_) => Some(None),
        Err(error) => why_not(&error).map(|_| Some((command, error.to_string()))),
    }
}
